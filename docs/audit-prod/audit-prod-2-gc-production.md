# GOOSE 生产场景正确性审计 #2（GC 生产就绪批次）

- 审计对象：`D:/goose`（GOOSE 保守式区域化 GC，生产就绪批次，commit 9e584f3）
- 审计范围：`src/nest.rs`（free-list 切分/合并/generation 递增、bump 对齐、pins 引用计数、with 三段式、destroy 幂等 + 注册表联动）、`src/scan.rs`（mark 迭代/候选验证/统计、sweep 逆序、destroy_all）、`tests/stress.rs`、`tests/fuzz_lite.rs`、`benches/gc.rs`
- 方法：逐函数代码审查 + 独立代数推导（对齐/切分边界）+ release 全量测试复跑（38 通过）+ bench 实测 + C 端到端集成测试复跑
- 计划/进度文件缺失说明：`C:\Users\Nuctori\plan.md` 与 `C:\Users\Nuctori\progress.md` 均 ENOENT，无对照基线；本次审计以代码 + 既有审计文档（docs/audit/*）为基准
- 结论速览：**0 Critical / 2 High / 2 Medium / 3 Low**；16 项「通过」

---

## 一、分级发现表

### High

| ID | 发现（证据） | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| HD-1 | **`gn_scope_enter` / `gn_root_register` / `gn_root_unregister` 在 destroy 后是 UAF，与 destroy 文档承诺直接矛盾**。`gn_nest_destroy`（c_api.rs:124-137）`Box::from_raw` 释放 shell 与 Nest 指针；其文档（c_api.rs:116-121）宣称「之后：scope/alloc/import/root 相关操作经注册表查不到 → 安全返回 NULL/no-op；直接传本指针的 API（collect/live_count/usage）不得再调用」——即文档只把 collect/live_count/usage 列为必须活指针的 API。但 `gn_scope_enter`（c_api.rs:179-184，`let shell = &*nest;`）、`gn_root_register`（c_api.rs:331-348，`&*(*nest).inner`）、`gn_root_unregister`（c_api.rs:356-365）都直接解引用已释放的 shell/Nest 指针，未走注册表。测试 `c_scope_ops_after_destroy_safe`（tests/c_api.rs:96-116）只覆盖了 destroy 后 `gn_alloc` + `gn_scope_exit`（这两者经 scope→注册表，确实安全），**恰好漏掉上述三个入口**；`tests/fuzz_lite.rs` 也从不销毁后复用指针。 | C 调用方按 destroy 文档（"destroy 后 scope/root 操作安全"）销毁后调用 `gn_scope_enter(nest)` / `gn_root_register(nest, ptr)` / `gn_root_unregister(nest, root)` → 读取已 free 内存（UB，可能崩溃或被复用内存内容误导）。 | ① 最小修复：destroy 文档明确列出这三个 API 属「不得再调用」；② 正确修复（保住 MD-2 设计意图）：为 shell 指针本身加注册表（`Mutex<HashSet<usize>>` 存活 shell 集），`gn_scope_enter`/root 两个入口先查集再解引用，miss 返回 NULL/no-op，使 destroy 后全部 gn_ 入口统一安全；③ 补测试：destroy 后调 `gn_scope_enter`/`gn_root_unregister` 不崩。 |
| HD-2 | **运行期借用标志是 GC 实例级而非对象级 → 安全代码可制造同一对象双 `&mut` 别名 UB**。`GC` 的 `borrow: RefCell<()>`（gc.rs:22-23，注释自认「HR-1 简化：GC 级；对象级 P1」）随实例创建；`with_mut`/`with` 的 panic 文案与公开文档声称「**同一对象**并发 with/with_mut 访问（HR-1）」panic（gc.rs:49、55-58），但两个不同 GC 实例指向同一对象时互不知情。同一对象可同时存在两个实例：scope 内 `s.alloc` 返回 GC1（rooted）+ `p.export()` 后经 `nest.with(&h, ...)` 创建 GC2（pinned，nest.rs:270-296 三段式专门支持这种双路径）。GC1 与 GC2 的 RefCell 相互独立 → `gc1.with_mut(...)` 与 `gc2.with_mut(...)` 双双通过 → 对同一内存两个 `&mut T` → UB（Rust 别名规则），且无任何运行时信号。 | `nest_scope!` 内持有 `p`，随后 `nest.with(&h, |q| { p.with_mut(|a| ...); q.with_mut(|b| ...); })`——合法安全代码，双 `&mut` 静默达成，优化器可基于别名假设做出破坏性变换。 | 借用标志改对象级：Nest 维护 `HashMap<id, RefCell<()>>`（或借用状态位图），`with`/`with_mut` 按对象 id 取锁；或退而求其次：文档与 panic 文案改为「同一 GC 实例」，并在 README/PDR 明确「同一对象禁止同时经 GC 与 Handle 双路径可变访问」；补一个双路径 with_mut 冲突测试（当前 `concurrent_access_panics` 只测单实例）。 |

### Medium

| ID | 发现（证据） | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| MD-3 | **free-list 碎片化三来源，长运行混合对齐场景下固定容量堆会提前耗尽**。(a) **前导 pad 丢弃**：free-list 路径 `obj = (blk.addr + align - 1) & !(align - 1)`（nest.rs:224）——当空闲块起始不满足请求对齐时，`[blk.addr, obj)` 字节被静默丢弃、永不回表（代数验证：16 对齐块 0x1010 上分配 align=64 → 48B 蒸发）；(b) **<48B 死碎片**：块总大小下限 48B（align=16：pad 8 + Header 40 + payload≥0，上取整 16），切分余块 `rem_start = (obj+total+15)&!15` 后若余 16/32B 则**永久不可用**（例：96B 空闲块 + 80B 分配 → 16B 死碎片，见推导）；(c) **bump 尾不回收**：`inner.bump` 单调递增（nest.rs:246-250），bump 前端与最高空闲块之间区域永不回收。三者叠加：固定 8MB 堆 + 混合 align16/align64 长期 churn → 累计容量损耗 → 「GOOSE: 堆容量耗尽」panic（nest.rs:245）。现有 stress 测试只用单一尺寸（全 48B 或 112B），**未覆盖混合对齐/混合尺寸，碎片路径零测试**。 | 长运行进程（游戏/解析器）交替分配 16 对齐与 64/128 对齐对象（SIMD 负载、对齐池），碎片累计 → 虽存活字节很少仍 OOM panic。 | ① 前导 pad 回收入表（pad ≥16 时作为独立 FreeBlock 推回并合并）；② 死碎片（<48B）至少统计进诊断（heap_usage 增报碎片量），长期与相邻 freed 块合并已能部分缓解；③ bump 尾在 free-list 全空时并入最高空闲块；④ 补混合对齐 churn stress 测试（如每轮随机 align∈{16,64}、size∈{8,64,256}），断言不 OOM。 |
| MD-4 | **注册表 Mutex 制造伪线程安全；`resolve_nest` 的 `&'static` 交出存在 TOCTOU**。`NESTS` 是全局 `LazyLock<Mutex<HashMap>>`（c_api.rs:42-47），`resolve_nest` 加锁取出裸指针、**解锁后** `unsafe { &*ptr }` 返回 `&'static Nest`（c_api.rs:54-58）。Nest 含 `RefCell`（!Sync），`NestPtr` 靠 `unsafe impl Send` 存储。后果：① 线程 A 经 resolve_nest 取得引用后，线程 B 调 `gn_nest_destroy` → A 用已 free 内存（UAF）；② 线程 A/B 同时对同一 Nest 调 `gn_nest_collect`（`&mut`）与 `gn_import`（`&`）→ RefCell 内部数据竞争（UB）。Mutex 只串行化注册表查表，不保护 Nest 本体——API 表面无任何跨线程拦截，注释「单线程语义」（c_api.rs:24-26）仅存于代码注释，gn_ 函数无文档级线程契约（与 audit-3 ME-3 一致）。 | 多线程 C 集成（每个线程各自 gn_nest_new 是安全用法；**共享同一 nest 指针跨线程**即 UB，且无任何报错）。 | ① gn_ API 层（goose.h）显式声明「Nest/scope 非线程安全，单 Nest 限单线程」；② debug 构建加线程归属检查（TLS 记录创建线程 id，异线程访问 assert）；③ 中期：每线程独立 Nest + 跨线程值拷贝，或对 Nest 操作整体加锁（性能换安全）。 |

### Low

| ID | 发现（证据） | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| LW-5 | **过期注释**：nest.rs:269 写「header_of(payload)=payload-32」，实际 `Header::SIZE = 40`（已实测确认 size_of::<Header>()==40；nest.rs:172 同一文件另一处注释正确写 40）。 | 维护者按注释推断 header 偏移会算错。 | 改为 payload-40。 |
| LW-6 | **mark 工作栈重复入栈**：scan.rs:87-88 对每个候选边 `stack.push(child_id)`，去重靠出栈时 `hdr.mark != 0` 检查（置位在出栈时，scan.rs:77-80）——同一子对象被多个父引用时重复入栈。上界为堆内候选字数（每字最多一次 push），最坏（全连接图）瞬时栈 O(堆字节/8)，8MB 堆 ≈ 8MB 临时内存。 | 稠密引用图（每对象指向所有其他对象）的 collect 峰值内存翻倍。 | 入栈前读子对象 header 判 mark（push 即置位），栈上界降为对象数；或接受现状（有界、仅 STW 峰值）。 |
| LW-7 | **destroy 后 `leak_report()` 返回陈旧 `last_stats`**：destroy 清空一切但不清 `last_stats`（nest.rs:327-328 读自 inner.last_stats，destroy 未重置）。 | destroy 后调 leak_report 得到最后一次 collect 的统计，误导诊断。 | destroy 时 `last_stats = MarkStats::default()`。 |

---

## 二、通过项（明确确认，附证据）

1. **destroy 幂等（CR-1 闭环）**：`destroyed: bool` 标志 + `destroy()` 首行早退（nest.rs:316-321）+ `Drop = destroy()` 检查（nest.rs:362-365）；测试 `destroy_is_idempotent` / `drop_guard_fallback` / `c_destroy_once` 通过。✓
2. **sweep 逆分配序 drop（M-5 闭环）**：scan.rs:105-107 `objects.iter().rev()` 收集 doomed、逆序调 `call_drop`（scan.rs:110-112）；`destroy_all` 同样逆序（scan.rs:140-155）；顺序承诺与依赖直觉一致。✓
3. **generation u64 回绕不可达（H-4 闭环）**：`wrapping_add(1)`（scan.rs:122）在 u64 上需同一地址复用 2⁶⁴ 次才回绕（1M alloc/s 单槽 ≈ 58 万年）；Handle 校验 gen 匹配（nest.rs:285-289）。✓
4. **Handle 四重校验（H-3/H-4/H-5 闭环）**：`with` 依次校验 nest_id（nest.rs:279）、存活表 addr_index 命中（nest.rs:281）、magic（nest.rs:283-284）、generation（nest.rs:286-288）；sweep 从存活表移除不可达条目（scan.rs:117-129 rebuild_index），freed 地址无表内残留。✓
5. **with 三段式 + panic 路径 unpin（MD-3 闭环）**：登记 pin 后释放内部借用（nest.rs:270-291），闭包经 `catch_unwind(AssertUnwindSafe)` 包裹，`unpin_id(id)` 无条件执行（nest.rs:293-299）——panic 也保证归零，无 pin 计数泄漏。✓
6. **pins 引用计数语义（HR-2/HI-C 闭环）**：`pin_id`/`unpin_id` +1/-1、归零才删（nest.rs:344-356）；with/import/root_register 各自 +1、对应 -1，互不抹除（测试 `c_root_survives_import_scope_exit` 验证）。✓
7. **mark 迭代终止（M-1 闭环）**：置位先行（scan.rs:79 `hdr.mark = 1` 后才扫描）+ 显式工作栈（scan.rs:70-72），环/深图无递归栈溢出。✓
8. **扫描边界 clamp（M-2 闭环）**：`scan_end = (payload + round_up8(size)).min(heap_end)`（scan.rs:84），末对象不越 mmap 末端；越界读仅限相邻已分配块，由候选校验兜底。✓
9. **候选校验 O(1)（M-3 闭环）**：`addr_index: HashMap`（nest.rs:42）16 对齐 + 堆区间 + 表命中 + magic 四重过滤（scan.rs:88-100），mark 每字 ~常数。✓
10. **payload 恒 16 对齐（扫描过滤硬前提）**：`Header::SIZE=40` 实测确认；`align = t_align.max(16)` 且 Rust align 恒 2 的幂 → `header_off = (align - 40%align)%align` 使 `payload ≡ 0 mod align`，且 obj 恒 16 对齐（bump 上取整 + 块大小 16 对齐 + free-list 块 16 对齐起始）→ payload 恒 16 对齐；代数验证 align∈{16,32,64,128,256} × payload∈{0,1,7,8,64} 全过。✓
11. **零填充 + padding 确定性（C1 闭环）**：`init_block` 整块 `write_bytes(0)`（nest.rs:261）→ 复用块无陈旧 magic/gen 残留；free-list 复用先清零再写头（nest.rs:262-265）。✓
12. **drop_fn panic → abort（HR-4/L-5 闭环）**：`call_drop` catch_unwind + `process::abort()`（scan.rs:160-172），防半清状态 double-drop。✓
13. **C size 预检（HR-1/H-2 闭环）**：`size > capacity()-64` → NULL（c_api.rs:225-229），usize::MAX/1TB 均 NULL（测试 `c_alloc_oversize_returns_null`）。✓
14. **destroy 后 Rust 侧状态一致**：`with`→None（nest.rs:279）、`alloc`→panic 有明确消息（nest.rs:212）、`live_count`=0、`heap_usage`=0（destroy_all 重置 bump）；Rust `Root::drop`/`GC::drop` 在 destroy 后均为 no-op（pins/roots 已清）。✓
15. **collect 与 with 交互**：pin 计入 mark 根集（scan.rs:72 `stack.extend(inner.pins.keys())`）→ with 闭包期间（C 侧）触发 collect 不会回收被 pin 对象；Rust 侧 collect 需 `&mut`，闭包内被借用检查拦截。✓
16. **全量验证**：`cargo test --release` 38/38 通过（含 stress 3 + fuzz_lite 1）；`cargo bench` 实测 alloc 吞吐 2.93M obj/s、**collect STW 11.755ms**（声称 17.5ms 同量级，机器相关）、churn 3.30M obj/s；`ctest/ctest.exe` C 端到端通过（对齐/零初始化/环保留/弱引用/root/dtor）。✓

---

## 三、残留风险（未覆盖/未能验证）

1. **HD-2 未做运行时验证**：miri 组件未安装，双 `&mut` 别名 UB 基于代码路径与 RefCell 语义推导，未用 miri/TB 实测。
2. **HD-1 未做崩溃实测**：destroy 后调 gn_scope_enter 的 UAF 为代码审查结论；实测需故意调用已 free 指针（read-only 审计未执行）。
3. **C ABI**：ctest 用预构建 `goose.dll` + gcc 链接通过，但本审计未重新构建 dll（read-only）；符号表 goose.def 手工维护，增删 gn_ 符号需同步（ctest/README 已注明）。
4. **碎片量化**：MD-3 的容量损耗率取决于实际分配序列，stress 无混合对齐用例，建议按修复建议 ④ 补测试后量化。

---

## 四、总评

生产就绪批次的正确性主干（destroy 幂等、sweep/destroy 逆序、generation u64、Handle 四重校验、with 三段式 panic 安全、pins 引用计数、mark 迭代/边界/查表、对齐数学）经代码审查 + 代数推导 + 38 项测试 + bench + C 集成全部验证成立，无 Critical。两个 High 均非主路径算法缺陷，而是**安全承诺与实现的错位**：destroy 文档对三个 C 入口的安全承诺未兑现（UAF），借用标志的对象级承诺未兑现（别名 UB）。建议在生产使用前优先闭环 HD-1（文档 + 注册表补强）与 HD-2（对象级借用或明确降级承诺），MD-3 补充混合对齐测试后再放量。
