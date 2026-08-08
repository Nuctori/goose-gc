# 对抗性代码审计 #3：C FFI 边界与整体一致性（代码级）

- 审计对象：`D:/goose`（GOOSE 保守 GC 库，P0+P1 声称完成）——**代码级**审计，非文档级
- 审计范围：`src/c_api.rs` 全套 `gn_` API、`gn_scope_t`（CScope）roots/pins 记账、`gn_handle_t` 弱引用校验、C dtor → `DropKind::C` ABI 包装、`include/goose.h` 与实现一致性、`tests/c_api.rs` 覆盖、README/PDR v0.3 一致性（§6.2、D1-D3、§10）
- 上下文文件缺失说明：`C:\Users\Nuctori\plan.md` / `progress.md` 均不存在（ENOENT），无法对照；本报告基于代码、头文件、测试与文档全文核对
- 验证基线：`cargo check --all-targets` ✅、`cargo test --all-targets` 25/25 ✅、`cargo test --doc` 1/1 ✅、`cargo clippy --all-targets` 零告警 ✅；Miri 24/24 声明因本环境无 nightly+miri 无法复核（见残留风险）
- 结论摘要：**0 Critical + 3 High + 4 Medium + 7 Low**；14 项「通过」

---

## 一、通过项（明确确认）

| # | 检查点 | 证据 |
| --- | --- | --- |
| P1 | **头文件 ↔ 实现签名逐项一致** | 14 个符号全部匹配：`gn_nest_new(const char*, size_t)`↔c_api.rs:50、`gn_nest_destroy`↔:66、`gn_nest_collect`↔:78、`gn_nest_live_count(const)`↔:89、`gn_scope_enter`↔:104、`gn_scope_exit`↔:121、`gn_alloc`↔:142、`gn_alloc_dtor(void(*)(void*))`↔:152、`gn_export`↔:175、`gn_import(gn_handle_t)`↔:199、`gn_root_register(nest,ptr)->uint64_t`↔:223、`gn_root_unregister(nest,uint64_t)`↔:247、`gn_nest_usage(const)`↔:258；`gn_handle_t{addr,generation}` 两端均 `#[repr(C)]` 双 u64；`Option<CDtor>` 靠函数指针 niche 与 C 可空函数指针 ABI 兼容 |
| P2 | **gn_nest_destroy 语义 = free（调用一次）** | 实现 `Box::from_raw` 直接释放（c_api.rs:66-75），头文件注释「语义 = free，调用一次」、README「C 侧 gn_nest_destroy 语义 = free（幂等保证属 Rust 层）」三方一致；Rust 侧幂等由 `destroyed` 标志 + `Nest::Drop` 兜底（nest.rs:225-240） |
| P3 | **16 字节对齐存储约束成立** | `Header::SIZE` 实测 = 40B（Option<DropKind>=16B，niche 存在），C 路径 t_align=16 → header_off=8 → payload = obj+48 ≡ 0 (mod 16)（独立 rustc 验证：SIZE=40, header_off=8, payload%16=0）；扫描候选字 16 对齐校验与 payload 起点自洽（scan.rs:48-63） |
| P4 | **resolve_raw 弱引用校验正确** | (1) addr 命中存活表 addr_index；(2) 头部 magic；(3) generation 匹配（nest.rs:338-350）；跨巢 fail-closed（addr 不在本巢表 → None）；generation 随 free-list 复用递增（scan.rs:87-88），u64 防回绕（H-4/H-5 落地） |
| P5 | **C dtor ABI 包装正确** | `dtor.map(DropKind::C)`（c_api.rs:161）；`call_drop` 以 payload 指针调用，Rust/C 两条路径统一 catch_unwind + abort（scan.rs:175-191）；dtor 内调用 gn_ 函数 → RefCell 重入 panic → 被 catch → abort，约束有执行保证 |
| P6 | **gn_alloc 零初始化（C1）** | `init_block` 整块 `write_bytes(0)` 含 pad（nest.rs:210-226）；头文件「零初始化」注释与实现一致 |
| P7 | **scope roots/pins 结构记账正确** | alloc 注册 root（c_api.rs:164）、exit 批量注销（c_api.rs:126-133）、import 临时 pin + exit unpin（c_api.rs:207-210, 133-136）流程自洽（共享集合引用计数缺陷见 H-1） |
| P8 | **D1/D2/D3 定案全部落地** | D1 guard.alloc（scope.rs:24-40）、D2 弱引用（export 不 pin；with() 临时 pin，nest.rs:287-296）、D3 `gn_import`（c_api.rs:199） |
| P9 | **§10 审计项全部落地** | C1/C2/CR-1/CR-2/HR-1/HR-2/HR-3/HR-4/H-1/H-2/H-4/H-5/HI-2/HI-3/M-1/M-2/M-3/M-5/M-7/MD-1/MD-2/MD-4 逐项核对均有对应实现；唯一未落地项 `leak_report()` 属 §8.2 P1 而非 §10（见 L-1） |
| P10 | **扫描边界安全** | 扫描上界 clamp 到堆末端（scan.rs:28-29，M-2）；逐块扫描至多越界 7B 落入下一块/间隙（均为已初始化内存：块零填充、bump 区 mmap 零、free 区保留旧值），无 UB |
| P11 | **测试基线** | 25 测试 + 1 doc-test 全绿（1 lib + 8 basic + 5 c_api + 5 p1 + 2 smoke + 4 steps）；clippy 全绿 |

---

## 二、分级发现表

### Critical

无。

### High

| ID | 发现（证据） | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| H-1 | **pins 共享集合无引用计数：scope exit 会注销他人的 pin，Root 保护被静默撤销 → C 侧 UAF**。`NestInner.pins` 是单一 `HashSet<u64>`（nest.rs:39），`pin_id`/`unpin_id` 无计数（nest.rs:353-360）。`gn_root_register` 与 `gn_import` 对同一对象都走 `pin_id`（c_api.rs:232, 206）；`gn_scope_exit` 对 scope.pins 逐个 `unpin_id`（c_api.rs:133-136）——exit 时无法区分该 pin 是 import 的还是 root 登记的，一律删除。Rust 侧 `Nest::with` 同样 insert+remove 共享此集合（nest.rs:287, 296），会抹掉 C root 的 pin | C 用户按 H2 语义登记长期 Root：`r = gn_root_register(nest, obj)` → 另一 scope 内 `p = gn_import(s2, h)`（h→obj）→ `gn_scope_exit(s2)` **unpin 掉 root 的 pin** → `gn_nest_collect(nest)` 回收 obj（其余不可达时）→ C 仍持有 obj 指针 → UAF。对称场景：`gn_root_unregister` 先执行也会抹掉活动 scope 的 import pin。均无前置条件违约 | pins 改为 `HashMap<u64, usize>` 引用计数（pin_id/unpin_id 增减计数，清零才删）；或拆分「root pins」与「scope pins」两个集合；`Nest::with` 的临时 pin 同样计数 |
| H-2 | **`gn_alloc_dtor`/`gn_alloc` 的 size 算术溢出 → 块尺寸回绕 → 堆破坏**。`let total = header_off + Header::SIZE + payload_size`（nest.rs:157，无 checked_add）；`size` 来自 C 任意 usize。`size = usize::MAX` 时 total 回绕为 47 → `obj_off + total <= cap` 断言通过（nest.rs:198）→ 返回 payload = obj+48（**超出 47B 块之外 1B**），`hdr.size = size as u32` 截断为 0xFFFF_FFFF（header.rs:40）→ 下次分配 obj+48 与前一对象 payload 重叠，`heap_usage`/bump 记账错乱，扫描将 4GB 范围当本对象 payload 逐字扫（clamp 后全堆） | C 用户 `gn_alloc(scope, usize::MAX)`（或 ≥ usize::MAX-47）单次调用，无任何文档化前置条件可拦（头文件只要求 size≠0）→ 重叠分配、越块 payload、指针写穿；debug 构建下加法溢出直接 panic（并入 H-3 的 FFI-UB） | `size` 上限校验（如 `payload_size <= cap - Header::SIZE - 16`），`checked_add` 计算 total，`size` 截断 u32 前检查 ≤ u32::MAX；失败返回 NULL |
| H-3 | **panic 跨 extern "C" 边界 unwind = UB，gn_ 入口无 catch_unwind 兜底**。可触发 panic 的路径：堆容量耗尽 `assert!(obj_off + total <= inner.cap)`（nest.rs:198）、`assert!(!inner.destroyed)`（nest.rs:165）、`assert!(!base.is_null())`（nest.rs:79，gn_nest_new 大 cap 时 alloc_pages 失败）、RefCell 重入、debug 溢出。全部会从 `gn_alloc_dtor`/`gn_alloc`/`gn_nest_new` 等 extern "C" 帧 unwind——Rust 引用明确定义为 UB（实践上 abort，但规范层面非法；cdylib 供 C 消费时无 panic=abort 保证） | C 用户正常驱动：8MB 默认堆内连续 `gn_alloc` 直至耗尽（README 声称「超限 panic」是设计行为，但 C 侧无安全错误通道）；或 `gn_nest_new(name, 0xFFFFFFFF)` 分配失败。panic 即跨 FFI unwind | 所有 gn_ 入口用 `catch_unwind` 包裹：catch 后 abort（与 HR-4 一致）或返回 NULL；容量耗尽改为返回 NULL + 可选错误码；README「超限 panic」改为「C 侧返回 NULL」 |

### Medium

| ID | 发现（证据） | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| M-1 | **PDR §6.2/§6.4 与实现/头文件/README 直接矛盾：`gn_nest_destroy` 幂等性**。PDR §6.2 注释「`gn_nest_destroy(nest); /* 幂等：二次调用 no-op */`」、§6.4 对照表「`gn_nest_collect / gn_nest_destroy（幂等）`」；而最终头文件为「语义 = free，调用一次」、README 明确「幂等保证属 Rust 层」、实现 `Box::from_raw` 二次调用即 double-free | C 用户按 PDR 文档写「destroy 两次保险」→ 二次调用 double-free/UB | PDR §6.2/§6.4 改为「语义 = free，调用一次」 |
| M-2 | **PDR §6.2 C 示例 API 形状与最终头文件不一致**。示例 `gn_root_t tmp = gn_root_register(&doc)`（单参数、返回 gn_root_t、`&doc` 传指针地址）vs 实现 `uint64_t gn_root_register(gn_nest_t*, void*)`；`gn_ptr_t`/`gn_root_t` 类型不存在；`gn_import` 在示例中仍是注释掉的 P1 占位 | 按 PDR 示例写 C 代码无法编译 | §6.2 示例同步为最终头文件签名（nest+ptr 双参、u64 返回、gn_import 转正） |
| M-3 | **tests/c_api.rs 覆盖缺口**（5 个测试仅覆盖 happy path + dtor-sweep + root 保活）：未覆盖 (a) H-1 pin 记账缺陷（root_register + import + scope_exit 组合）；(b) `gn_alloc_dtor` 的 dtor 在 **destroy** 路径被调用（现有测试只验证 sweep 路径）；(c) import 失败模式：零 handle、generation 不匹配、跨巢 handle、地址复用后旧 handle（Rust 侧 p1.rs 覆盖，C 侧无）；(d) 返回 payload 的 16 字节对齐断言；(e) payload 零初始化断言；(f) scope 开启状态下 `gn_nest_collect`（scope 内 Root 应存活）；(g) `gn_alloc(scope,0)`/null scope/nest → NULL；(h) `gn_nest_usage`/`live_count` 诊断；(i) 大 size 溢出（H-2） | 回归无网：H-1/H-2 类缺陷现网测试无法拦截 | 按 (a)-(i) 补测试，至少覆盖 H-1 与 H-2 两条 High |
| M-4 | **goose.h 缺关键生命周期契约注释**：`gn_scope_exit` 无「调用一次、调用后失效」注释（对比 `gn_nest_destroy` 有明确 free-once）；无「destroy 前必须 exit 全部 scope」「scope exit 后 gn_alloc/gn_import 返回指针失效」警告；无「gn_nest_destroy 后一切指针/scope 失效」汇总句 | 只读头文件的 C 用户（不读 Rust doc）在 destroy 后调用 scope_exit、或在 scope exit 后继续用指针 → UAF（前置条件违约但头文件未提示） | 头文件补注释：scope_exit 调用一次、返回指针在 exit 后失效、destroy 前须 exit 全部 scope、destroy 后所有句柄失效 |

### Low

| ID | 发现（证据） | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| L-1 | **README「P0 + P1 全部实现」与 PDR §8.2 P1 清单不符**：`leak_report()`（误标观测）在代码库中不存在（grep 仅命中 PDR 文本）；「岛内字符串方案评估」亦无痕迹 | 按 P1 清单验收的读者发现漏项 | README 改为「P0 + P1（除 leak_report() 外）」或补实现 |
| L-2 | **README「MVP 已知限制」两条已过时**：「drop_fn panic 直接传播（catch_unwind 硬化 P2）」——实际已 catch+abort（scan.rs:175-191）；「free-list 不合并相邻块（碎片优化 P2）」——实际已实现 `merge_free_list`（scan.rs:127-144，含单元测试） | 读者误以为限制仍存在 | 删除/更新这两条 |
| L-3 | **PDR §5.7 宏注释「enter(&mut self) 排他借用」过时**：实现为 `enter(&self)` 共享借用支持嵌套（nest.rs:227-231，P1 项） | 文档读者对嵌套 scope 合法性产生疑问 | 同步为「enter(&self) 共享借用，嵌套合法」 |
| L-4 | **MD-2「destroy 后任何方法返回 Err/None」不精确**：`alloc`/`alloc_with` 在 destroy 后走 `assert!(!inner.destroyed)` → panic（nest.rs:165），非 Err/None；`enter()` 也不守卫 | Rust 用户 destroy 后误 alloc → panic（非文档承诺的优雅失败） | 文档改为「alloc 返回 panic / 其余返回 None/no-op」或实现返回 Result |
| L-5 | **`gn_nest_new` 的 name 有效性未文档化**：`CStr::from_ptr`（c_api.rs:54）要求 NUL 终止，头文件未注明 | C 用户传非 NUL 终止字符串 → 越界读（UB） | 头文件注明「name 必须为 NUL 终止，可传 NULL」 |
| L-6 | **C 路径 payload 对齐固定 16，高对齐 C 类型未文档化**：`gn_alloc_dtor` 硬编码 t_align=16（c_api.rs:162），`_Alignas(32/64)` 或 AVX 类型（alignof>16）的 C struct 落在 16 对齐 payload 上 → C 侧未对齐访问 UB；头文件只写「指针须 16 字节对齐偏移存储」，未写「payload 对齐上限 16」 | C 用户分配含 32/64 字节对齐字段的 struct | 头文件注明 payload 对齐上限 16B；P2 增加对齐参数或按 size 探测 |
| L-7 | **错误约定缺失**：`gn_alloc*` 仅 null scope/size=0 返回 NULL；容量耗尽/建堆失败为 panic→FFI-UB（H-3）；头文件无任何「失败返回 NULL」约定（对比 `gn_import` 有） | C 用户无法区分「失败」与「未定义行为」 | 头文件补错误约定表：分配失败返回 NULL、容量耗尽返回 NULL（配合 H-3 修复） |

---

## 三、残留风险（本审计未覆盖/无法验证）

1. **Miri 24/24 声明未复核**：本环境无 nightly + miri 工具链，README 的严格 UB 检测声明无法独立验证。
2. **无 C 编译器**：未能构建真实 C 消费者链接 goose.dll 做端到端 ABI 实测（本报告 ABI 结论为代码级核对）。
3. **32 位目标未测**：`usize→u64` 句柄、`Header` 常量偏移等 64 位假设在 32 位平台未验证。
4. **跨巢地址碰撞理论存在**：`gn_handle_t` 无 nest_id（D3 定案），跨巢保护依赖 addr 唯一性（并发 mmap 天然避免），碰撞概率可忽略但非形式保证。
5. **Rust/C 混用同一 Nest**：`Nest::with` 与 C `gn_import` 共享 pins 集合（H-1 同根因），混用场景未测试。
6. **扫描越块 7B 读取**：逐块扫描上界可读至下一块前 7B（已初始化内存，安全），但依赖「间隙/free 区内存已初始化」这一不变量，Miri 未覆盖 C 路径。

---

## 四、总评

C FFI 的**骨架是健康的**：头文件与实现签名全等、16 字节对齐与弱引用三重校验正确、dtor ABI 与约束执行闭环、D1-D3 与 §10 审计项全部落地、测试基线全绿。实质问题集中在三处：**(1) pins 单一共享集合无引用计数**（H-1，C 用户可按文档化模式触发 UAF）；**(2) size 算术溢出**（H-2，单次合法调用即堆破坏）；**(3) panic 跨 FFI unwind**（H-3，容量耗尽这一被 README 称为「设计行为」的路径在 C 侧是 UB）。文档层面 PDR §6.2/§6.4 的 destroy 幂等表述与最终定案直接矛盾，README 的「P1 全部实现」与两条「已知限制」均已过时。建议优先修复 H-1/H-2/H-3 并补 M-3 对应回归测试后再宣称 C FFI 交付。
