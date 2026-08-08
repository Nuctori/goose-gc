# GOOSE 代码级对抗性审计 #2 — GC 算法与工程细节（P0+P1 实现）

- 审计对象：`D:/goose` 源码实现（src/nest.rs、src/scan.rs、src/scope.rs、src/gc.rs、src/handle.rs、src/header.rs、src/c_api.rs、src/ffi.rs），非 PDR 文档
- 审计方法：逐函数对抗推导 + 独立探针程序实证（/tmp/audit-scratch，未改动仓库任何文件）+ 全量测试/Miri 复核
- 验证基线：`cargo check --lib` ✅；`cargo test` 26/26 ✅（25 测试 + 1 doc-test，README 表述一致）；`cargo +nightly miri test` 26/26 ✅（仅整数转指针 cast warning，属该设计固有）
- 结论速览：**1 Critical / 3 High / 2 Medium / 5 Low**，另列「通过」项

---

## 1. Critical

| ID | 发现 | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| CR-A | **payload 对齐破坏保守扫描：16 对齐过滤 vs 40B Header → align ≤ 8 的 Rust 类型引用对扫描不可见 → 活对象被提前回收（UAF）**。`Header::SIZE = 40`（实测 size_of 确认），但 `alloc_block` 的 `header_off` 公式沿用 32B header 设计（nest.rs L160-161：`Header::SIZE.is_multiple_of(t_align)` 时 header_off=0；注释仍写 `[pad][Header(32)]`）。对 t_align ≤ 8（u64/i32/String/Vec/Box/裸指针/绝大多数 struct）：header_off = 0 → payload = obj + 40，而 obj 仅 16 对齐 → **payload ≡ 8 (mod 16)**。`scan.rs` `candidate_is_ref` 第一道过滤 `word & 0xF != 0 → false`（L54）把指向这些 payload 的字一律拒掉 → mark 永远发现不了指向 align≤8 对象的字段边 → 仅靠字段引用的对象不被标记 → sweep 回收。**实测（探针 1/2）**：Node{val:i32,next:Option<*mut Node>}（align 8）两对象 payload 均为 `mod16=8`；经 `gn_root_register` 钉住 A（A.next=B 裸指针）后 `nest.collect()`，`live_count 2→1`——B 被回收而 A 仍持有其地址。纯 Rust 路径当前被借用检查掩盖（collect 需 &mut self，scope 存活时不可调用，Root 只存在于 scope 内），故 26 测试全绿；但混合 FFI（C 侧 root_register/import pin + Rust 分配对象）与任何未来 pin 路径直接命中。**注意：C API 恒传 align=16（c_api.rs L207 `alloc_raw(size, 16, …)`），C payload 16 对齐、扫描正常——同一公式下 C 路径幸免，反证 Rust 路径是回归**。 | ① C 侧 `gn_root_register`/`gn_import` 钉住一个引用其他 Rust 对象（align≤8）的 Rust 对象 → `gn_nest_collect` → 子对象被 sweep，父对象字段悬垂；下次读取父字段 → 读已释放内存（地址可能已被新对象复用 → 类型混淆）。② README 宣称的「字段裸指针零侵入 + G6 环整体可达」语义在 Rust+C 混合场景失效。 | `header_off` 改为按 `align' = max(16, t_align)` 计算：`header_off = (align' - (Header::SIZE % align')) % align'`（t_align=8 → 8；payload=obj+48 ≡ 0 mod 16 ✓ 且 mod 8 ✓；t_align≥16 结果不变）。同步修正 nest.rs 注释 `[pad][Header(32)]` → 40。补测试：pin 一个对象、字段引用另一 align-8 对象、collect 后两者均存活（该测试在当前代码下必失败）。 |
| | | | |

---

## 2. High

| ID | 发现 | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| HI-A | **`with()`/`get()` 闭包内再入任意 Nest API → RefCell「already borrowed」运行期 panic**。`Nest::with`（nest.rs L283-299）持 `inner.borrow_mut()` 跨 `f(&gc)` 调用；闭包内调用 `nest.with/get/live_count/enter/alloc` 等任何 `&self` 方法都会再次 `borrow_mut()`/`borrow()` → panic。**实测（探针 3）**：`nest.with(&h1, |_| nest.with(&h2, |_| {}))` → `RefCell already borrowed`（nest.rs:271）。此外 `f` panic 时 `inner.pins.remove` 不执行 → **pin 泄漏**（对象永生）。语义上 `with` 的「临时 pin 防闭包内 sweep」设计（pins.insert）与实现矛盾：闭包内根本无法触发 collect（&mut 被借检查拦截），反而所有再入都 panic。 | 用 Handle 组合访问两个对象（双链/图遍历经 Handle 路径）、`with` 闭包内嵌套 `nest_scope!`、闭包内查询 `live_count` → 运行期崩溃（不是编译期）。 | `with` 改为三段式：`{ borrow_mut; 校验; pins.insert }` → 释放 borrow → `f(&gc)` → `{ borrow_mut; pins.remove }`；或 pins 计数用 Cell 独立结构。f panic 用 guard 结构保证 unpin。 |
| HI-B | **`Nest::alloc` 直接调用（绕过 scope guard）→ Root 永不注销 → 对象永久保留 → 堆容量耗尽 panic**。`register()`（nest.rs L219-231）无条件 `roots.insert(id)`，注销只发生在 `ScopeGuard::drop` → `unregister_roots`（只移除 guard 自己跟踪的 id）。`GC` 无 Drop 实现 → Root 生命周期与 GC 生命周期脱钩：`let g = nest.alloc(x); drop(g);` 后 id 永远留在 roots → collect 永不回收该对象。`Nest::alloc` 是 pub API，scope 内误用 `nest.alloc`（而非 `scope.alloc`）同样不受 guard 跟踪。 | 任何绕过 `nest_scope!`/`ScopeGuard::alloc` 的分配 → 对象永生；8MB 堆反复直接 alloc → 提前 `堆容量耗尽` panic。 | 给 `GC` 实现 `Drop`（注销自身 root id，需 id 归 GC 独占、non-Copy 已保证）；或 `Nest::alloc` 改为仅在 scope 上下文可用并在无 guard 时 panic/debug_assert。文档明确「Root 注销 = guard drop 或 GC drop」。 |
| HI-C | **C 侧 pin 无引用计数：`gn_root_unregister` 可注销掉 import 的临时 pin → import scope 指针悬垂 → UAF**。`pins` 是 `HashSet<u64>`；`gn_import`（c_api.rs L236-249）pin id 记入 `scope.pins` 待 scope_exit unpin；`gn_root_register` 对同一 id 再 pin 是无操作；`gn_root_unregister(id)` 直接 remove → **import 的 pin 被提前抹掉** → 该 scope 持有指针期间 `gn_nest_collect` → 对象被 sweep → scope 内继续用指针 → UAF。 | C 侧常规组合：import 一个对象后顺手 root_register（长期引用），稍后 root_unregister（以为只影响自己的登记）→ 同对象在 import scope 活跃期内被回收。 | pin 改引用计数（`HashMap<u64, usize>`，import/register +1，unpin/unregister -1）或按来源双集合。文档禁止对已 import 对象 root_register。 |
| | | | |

---

## 3. Medium

| ID | 发现 | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| ME-A | **free-list 切分/合并对齐损耗累积 → 碎片化 → 提前容量耗尽**。① 切分剩余块 `rem_start = (obj+total+15) & !15`（nest.rs L185）：`obj+total` 非 16 倍数时丢 0-15B 可分配空间（主块与剩余块都未记账）。② sweep 产生的 free 块 size = total = header_off+40+payload，**非 16 倍数**（如 payload 16 → 56）→ 相邻两个被释放块之间必有 0-15B 死隙 → `merge_free_list` 的 `last.addr+last.size == blk.addr` 合并条件几乎永远失败（8B 空隙常见）→ 死隙永久化。③ 切分产生 < 48B 的剩余块（最小可分配 total = 8+40+0 = 48）永远无法被 first-fit 命中，永久滞留 free_list。平均每对象 ~4-8B 不可回收损失，8MB 堆小对象高频 churn 下损失可达 5-15%。不构成内存安全错误，但直接压缩有效容量。 | 大量小对象（如 16B payload）反复 alloc/collect 的长期会话 → 堆实际容量缩水 → `GOOSE: 堆容量耗尽` panic（用户无法预期）。 | 分配时把 total 上取整到 16 的倍数（块大小统一 16 对齐，相邻 freed 块可无缝合并）；切分剩余块起点按 16 对齐并记录起点前的死隙为可合并 padding；<48B 残块直接并入相邻块。 |
| ME-B | **测试缺口：核心扫描路径（root/pin + 字段边 → 传递保留）零覆盖；`cycle_survives_collect` 测试名与断言相反**。basic.rs `cycle_survives_collect` 注释宣称「G6：循环引用在 collect 后整体存活」，实际断言 `with(&h, …).is_none()`（回收）——因为 Handle 是弱引用且无 root。没有任何测试覆盖「一个对象被 pin/root_register、字段引用另一对象、collect 后两者都应存活」——这正是保守扫描存在的意义，也正因此 CR-A 未被发现（p1.rs `cycle_then_reuse` 的 a/b 都是 scope root，靠 id 保活，字段边从未被依赖）。 | 审计盲区：扫描器全部逻辑（候选三重验证、边发现）在测试中从未被要求产生「保留」效果。 | 补 G6 真测试：`gn_root_register` 钉住 A（align-8 类型，字段指向 B）→ `gn_nest_collect` → 断言 live_count == 2 且 A.next 仍指向 B。该测试在当前代码下必失败（即 CR-A 回归测试）。修正 `cycle_survives_collect` 命名/注释。 |
| | | | |

---

## 4. Low

| ID | 发现 | 影响/触发 | 建议 |
| --- | --- | --- | --- |
| LO-A | **注释与实现不符**：nest.rs L157 写 `[pad][Header(32)][payload]`，实际 Header 40B（magic 8 + drop_fn 16 + size 4 + mark 1 + pad 3 + gen 8）。header_off 公式按 32B 设计推导，正是 CR-A 根因线索；易误导后续维护。 | 维护性。 | 注释改 40，并注明「payload 恒 16 对齐是扫描器前置条件」。 |
| LO-B | **`Handle::raw()`（handle.rs L26-29）把 generation 截断到 32 位且不含 nest_id**：`(gen << 32) | (addr & 0xFFFF_FFFF)`。gen 为 u64，地址复用 ≥ 2³² 次后 raw token 碰撞；多巢同 addr+gen 也碰撞。 | C 侧若用 raw() 作跨进程/持久化 token → ABA。 | 标注「诊断用途，禁止持久化」；或改 128 位格式。 |
| LO-C | **`heap_usage()`（nest.rs）返回 bump 高水位，free-list 复用后不下降**，与实际存活占用脱节。 | 诊断误导（容量监控误报）。 | 改为存活块总和或同时输出 free 总量。 |
| LO-D | **`alloc_with` 闭包 panic → 块泄漏**：alloc_block 已切块、`f(slot)` panic 时对象未注册 → 该块既不在 objects 也不在 free_list → 永久空洞（bump 高水位不降）。 | panic 路径，低概率。 | `catch_unwind` 回滚：把块推回 free_list。 |
| LO-E | **`with()` 闭包 panic → pin 泄漏**（对象永生），与 HI-A 同源。 | panic 路径。 | 随 HI-A 修复（guard 结构保证 unpin）。 |
| | | | |

---

## 5. 通过（经独立推导/实证确认正确）

1. **generation 语义与 free-list gen 沿袭**：sweep 时 `hdr.generation.wrapping_add(1)`（scan.rs L88）+ FreeBlock.gen 携带 + 切分剩余块沿袭父 gen——逐案推导安全：gen 只在**同一地址**的复用校验中有意义，主块/剩余块地址不同则 gen 相同无冲突；合并取 `max`（scan.rs L137）保证新对象 gen 严格高于该地址任何历史 Handle 的 gen（free 时已 +1）；u64 回绕需 2⁶⁴ 次复用，工程不可达（旧文档 H-4 的 u32 回绕已消除）。测试 `free_list_reuse_invalidates_old_handle` 实证。
2. **mark 迭代栈 + 置位先行防环**：`hdr.mark = 1` 在压入子 id 前设置，重复压栈由 pop 时 `mark != 0` 跳过（scan.rs L24-27）；显式工作栈避免递归深图栈溢出（旧 M-1 闭环）。
3. **scan_end clamp**：`(payload + round_up8(size)).min(heap_end)`（scan.rs L35），末对象最多越界 7B 也被夹到堆末端，8B 字读取不越界（旧 M-2 闭环）。
4. **候选三重验证（除 CR-A 的对齐过滤顺序）**：堆区间 + 存活表命中（rebuild 后只含存活对象）+ magic——方向安全（多保留不崩溃）。
5. **sweep retain 保序 + 索引重建**：`Vec::retain` 保序（旧 L-6 闭环）；sweep 后 `rebuild_index` 使 addr_index 只含存活对象（旧 H-5 闭环：死地址查表失败，import 校验不再命中已回收内存）。
6. **destroy_all 逆序 + destroy 幂等**：逆分配序 drop（scan.rs L103-121）；`destroyed` 标志 + Drop 兜底（CR-1 闭环），测试 `destroy_is_idempotent`/`drop_guard_fallback` 实证。
7. **scope 嵌套与 Root 记账**：`enter(&self)` 共享借用支持嵌套；guard drop 批量注销自身 ids，id 单调不复用 → 集合语义正确；`nested_scopes`/`scopes_root_accounting` 实证。
8. **`with()` 的 nest_id 校验**（nest.rs L288）+ generation + magic + 存活表 → 跨巢 Handle 误用被拒（旧 H-3 闭环）；with 期间临时 pin（在 HI-A 的 panic/再入问题之外，单层访问正确）。
9. **bump/free-list 的 obj 16 对齐**：`align = t_align.max(16)` 两路径一致；header_off 公式对 t_align ≥ 16 正确（payload ≡ 0 mod 16 且 ≡ 0 mod t_align；Header align 8，obj+header_off 恒 8 对齐，ptr::write 合法）。
10. **C API 恒 align=16**：C payload 16 对齐 → C 侧扫描/Handle 校验全部正常（CR-A 只影响 Rust 分配路径）。
11. **零填充 C1 + drop_fn 类型化 + HR-4 abort 硬化**：全块零填充使 padding 确定；drop_fn panic → catch_unwind + abort 防半清 double-drop。
12. **sweep 与 destroy 的 drop 顺序一致**（均逆分配序，旧 M-5 闭环）；`doomed` 先收集后 drop，头部读取与 retain 无交错。
13. **测试/Miri 现状**：`cargo test` 26/26、`cargo +nightly miri test` 26/26（README「24/24」为过时计数，现为 25 测试 + 1 doc-test）。

---

## 6. 验证记录

| 命令 | 结果 |
| --- | --- |
| `cargo check --lib` | 通过 |
| `cargo test` | 26/26 通过（lib 1 + basic 8 + c_api 5 + p1 5 + smoke 2 + steps 4 + doc 1） |
| `cargo +nightly miri test` | 26/26 通过（仅 int-to-ptr cast warning，设计固有） |
| 探针 1（payload 对齐） | align-8 类型 payload `mod16 = 8`（CR-A 实证） |
| 探针 2（pin + 字段边 + collect） | `live_count 2→1`，子对象被回收而父对象存活（CR-A UAF 实证） |
| 探针 3（嵌套 with） | `RefCell already borrowed` panic（HI-A 实证） |
| Header size 独立编译验证 | `size_of::<Header>() = 40` |

> 审计期间工作树曾被并发会话短暂修改（scan.rs `rebuild_index` 函数头在审计中途出现；最终 md5 核对：src/scan.rs=a60e42ff…、src/nest.rs=9a8410eb…，报告基于最终稳定状态，且审计开始后已连续 7 分钟 hash 不变）。

## 7. 残余风险

- CR-A 的纯 Rust 触发面当前被借用检查掩盖，但混合 FFI 场景立即可达；修复后需配套回归测试（ME-B）。
- HI-C 需要 C 侧多 pin 来源重叠的特定调用序列，未在测试中覆盖。
- 碎片化（ME-A）对 8MB 默认堆的影响需压力测试量化（当前无长 churn 测试）。
- `Nest::alloc` 直调语义（HI-B）与 PDR「GC 即 Root」表述的差距需要文档定案。

## 8. 结论

**必须先修**：CR-A（payload 16 对齐，扫描器核心前提被 40B Header 破坏）、HI-A（with 再入 panic + pin 泄漏）、HI-B（直调 alloc 永久 Root）。
**低成本加固**：HI-C（pin 计数）、ME-A（块大小 16 对齐）、ME-B（补 G6 传递保留测试，当前代码下必失败——即 CR-A 回归测试）。
generation/free-list 沿袭、mark 终止性与边界、sweep 保序、destroy 幂等、scope 嵌套记账等核心算法点经推导与实证均正确。
