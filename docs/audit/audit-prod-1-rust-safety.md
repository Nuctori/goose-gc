# GOOSE 生产就绪批次最终审计：Rust 内存安全（audit-prod-1）

- 审计对象：`D:/goose` 实际实现（commit 9e584f3，GOOSE v0.1，38 测试 + clippy + Miri(Tree Borrows) + C 端到端实测已通过）
- 审计范围：`src/c_api.rs`（全局注册表 `LazyLock<Mutex<HashMap<u64, NestPtr>>>` + `gn_nest_t{id, inner}` + `resolve_nest → &'static Nest`）、`gn_nest_destroy` 的 `Box::from_raw` 双重释放路径、`src/nest.rs`（alloc_block/register/with 三段式/pin 计数/Root guard）、`src/scan.rs`（mark 统计/merge_free_list）、`src/gc.rs`（GC Drop）、`src/ffi.rs`（cfg(miri) 分支 + 平台 FFI）
- 方法：静态推导（逐行核对 + 不变量论证）+ 实测复核（`cargo test --release` 38/38、`cargo +nightly miri test --test c_api` 9/9 含警告清单）
- 结论速览：**1 Critical / 4 High / 5 Medium / 5 Low**，12 项「通过」
- 前置说明：`C:\Users\Nuctori\plan.md` 与 `C:\Users\Nuctori\progress.md` 均不存在（ENOENT），以仓库代码、测试、CI 配置与 prior audits（docs/audit/audit-1~3，均为 PDR 文档级审计，不覆盖实现）为据

---

## 1. Critical

| ID | 发现（证据） | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| CR-1 | **goose.h 公开契约「destroy 之后任何 gn_ 调用安全返回 NULL/no-op（不崩溃）」与实现矛盾 → 确定性 UAF/双重释放**。goose.h:13 明文承诺该契约；但 `gn_nest_destroy`（c_api.rs:124-144）`Box::from_raw(nest)` 释放 shell、`Box::from_raw(shell.inner)` 释放 Nest，之后**直传 nest 指针的 6 个 API 仍解引用已释放的 shell**：`gn_nest_collect`（c_api.rs:146-158 `(*nest).inner`）、`gn_nest_live_count`（:162）、`gn_nest_usage`（:372）、`gn_scope_enter`（:179-193 读 `(*nest).id`）、`gn_root_register`（:331）、`gn_root_unregister`（:356）；二次 `gn_nest_destroy` 则对已释放指针 `Box::from_raw` = **双重释放**。实现内部注释（c_api.rs:124 附近「直接传本指针的 API … 不得再调用（free 后 use）」）与头文件契约**互相矛盾**。现有测试只覆盖安全侧：`c_scope_ops_after_destroy_safe` 仅验证 scope 句柄路径（scope 存 nest_id、经注册表解析），fuzz_lite 也不在 destroy 后调用直传 API。 | 任何按头文件契约行事的 C 用户：`gn_nest_destroy(nest)` 后调用 `gn_nest_live_count/usage/collect` 做清理诊断、或对全局保存的 nest 指针二次 destroy（误以为 no-op）→ 读已释放内存 / glibc double-free。确定性、契约背书的内存破坏。 | 契约与实现必须对齐，二选一：① **推荐**：修改 goose.h 契约为「destroy 后仅 scope 句柄操作安全（经注册表解析，返回 NULL/no-op）；nest 指针本身为 free 后 use，禁止再传」；② **兑现契约**：destroy 时 shell 置毒不释放（`inner = null`、`id = 0`）或 shell 也入全局表，使直传 API 全部变 no-op——保留「任何 gn_ 调用安全」承诺。 |
| CR-2 | —（并入 CR-1：`gn_nest_destroy` 内单次调用的 Box 配对无内部双 free，`destroyed` 幂等标志闭环，见「通过」第 1/2 条） | — | — |

## 2. High

| ID | 发现（证据） | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| HR-1 | **GC 级借用标志（非对象级）→ 同对象双 `&mut T`，安全代码直接 UB**。`GC.borrow: RefCell<()>`（gc.rs:23）为每个 GC 实例独立（from_parts gc.rs:41 每次新建），注释明言「HR-1 简化：GC 级；对象级 P1」。审计-1 HR-1 要求的「每对象运行期借用标志」未落地。`Handle` 是 `Copy`（handle.rs:15），`Nest::with` 共享借用可重入（nest.rs:318，HI-A 文档化）。组合路径（零 unsafe）：`nest.with(&h, \|g1\| g1.with_mut(\|a\| nest.with(&h, \|g2\| g2.with_mut(\|b\| /* a 与 b 同时为同一对象 &mut T */))))`——g1/g2 各自 RefCell 均放行，两个 `&mut T` 同时存活 = 严格 UB。现有 `concurrent_access_panics` 测试只覆盖**同一 GC** 的冲突路径（`p.with(\|_\| p.with_mut(...))`），双 GC 路径无测试。 | 复制 Handle（`let h2 = h1;`，Copy）+ 嵌套 `with`/`with_mut`——安全代码的自然组合，无任何编译期/运行期拦截。Miri 也无法覆盖（指针经暴露 provenance，见 HR-4）。 | 借用标志移到对象元数据：`NestInner` 中 per-id 借用位（GC 构造时登记、闭包结束/GC drop 释放，冲突 panic）；或在 `with_mut` 路径对对象 id 加运行时排他检查。 |
| HR-2 | **`Root` guard 的 drop 顺序约束无类型强制 → 安全代码 UAF**。`Root { nest: *const Nest, id }`（nest.rs:474）无生命周期参数、不借用 Nest；`nest.root(&gc)`（nest.rs:442-446）返回即解绑。`let r = nest.root(&gc); drop(nest); drop(r);` 可编译 → `Root::drop` 解引用**已释放的 Nest 结构内存**（nest.rs:485-490）。文档约束「r 存活期间 Nest 必须存活（drop 顺序：先 r 后 nest）」只是注释，类型系统不拦截。 | Rust 侧用户违反文档约束（先 drop nest 再 drop root）——借用检查器不报错，静默 UAF。 | `Root` 加 `PhantomData<&'a Nest>`（或直接持 `&'a Nest`），使 `drop(nest)` 在 Root 存活期间被借用检查拦截。代价：Root 存活期间 `collect(&mut self)` 被拦——与审计-1 HR-2 已接受的取舍一致（文档已写明）。 |
| HR-3 | **注册表 Mutex + `unsafe impl Send for NestPtr` + `resolve_nest` 返回 `&'static Nest`（锁内取指针、锁外使用）→ 跨线程 UAF/数据竞争**。`NESTS: LazyLock<Mutex<HashMap<u64, NestPtr>>>`（c_api.rs:42）的 Mutex 只保护 HashMap 本体；`resolve_nest`（c_api.rs:54-57）在锁释放后返回 `&'static Nest`，随后所有方法调用（RefCell 借用于 Nest 内）都在锁外执行。`unsafe impl Send for NestPtr`（c_api.rs:38）是 static 编译所必需，注释以「单线程语义」为据——但这是**无强制**的隐式契约：Mutex + Send 的组合给 C 侧造成「注册表线程安全」的假象，任何线程经 gn_ 入口都可解析同一 Nest。T1 在 `gn_alloc` 内解析并调用（`&'static Nest` 存活中），T2 并发 `gn_nest_destroy`（c_api.rs:131-134：`Box::from_raw` → `unregister_nest` → free）→ T1 的引用悬垂；同对象并发 `borrow_mut`（RefCell !Sync）→ 数据竞争。goose.h 对线程模型只字未提（audit-3 ME-3 已标文档缺失，实现未补）。 | 多线程 C 宿主（如主线程 alloc、关闭线程 destroy 同一 nest；或两个线程各自建巢——静态注册表本身即被并发访问）→ 悬垂/竞争，且单线程 Miri 无法覆盖（见 HR-4）。 | ① 头文件与代码注释显式声明「注册表/Nest/scope 全部非线程安全，禁止跨线程调用 gn_ 任何 API」；② 消除假象：Mutex 改 `RefCell`（单线程语义自洽，编译期体现非 Sync）或保留 Mutex 但把「解析+使用」收进锁内临界区；③ 长远：per-thread 注册表（TLS）。 |
| HR-4 | **Miri(Tree Borrows) 对核心指针流不检查——实测 14 处 integer-to-pointer cast 警告，验收证据力被高估**。`MIRIFLAGS=-Zmiri-tree-borrows cargo +nightly miri test --test c_api` 9/9 通过，但 Miri 对以下 14 处发出警告并明示「*Tree Borrows does not support integer-to-pointer casts, so the program is likely to go wrong when this pointer gets used*」：nest.rs:265/270（init_block 零填充+头写入）、nest.rs:411（with 的 `addr as *mut T`）、c_api.rs:259（alloc payload）、c_api.rs:317（import 返回值）、scan.rs:39/53/81/89/95/120/126（mark/sweep/drop 全程）、header.rs:55/64（header_of）。整个堆指针流是 mmap base → `usize` 算术 → `as *mut` 铸造（暴露 provenance），**Tree Borrows 的别名/生命周期检查对这些指针不生效**。因此「38 测试通过 Miri(Tree Borrows)」只证明无崩溃，不证明 `&'static Nest`/注册表指针悬垂/`Box::from_raw` 双重释放/drop_fn payload 指针的别名安全——恰是本次审计的重点区，结论依赖静态推导（本报告第 1-2 节）而非 Miri。 | Miri 干净性是本项目验收标尺（决策链 D-008 选 Tree Borrows 以降低误报）；当前盲区使验收声明超出证据。 | ① 改用严格 provenance：`base: *mut u8` 全程 + `add(offset)`（消除 90% 的 int→ptr），剩余注入点用 `ptr::from_exposed_addr` 集中封装并文档化；② 无法全改时，在 README/审计记录明确「Miri 盲区：堆指针经暴露 provenance，别名检查退化，依赖 C 侧契约」；③ CI Miri 矩阵补 fuzz_lite + stress（见 MD-3）。 |

## 3. Medium

| ID | 发现（证据） | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| MD-1 | **`Nest::alloc(T)` 整值拷贝路径保留 → audit-1 CR-1 未闭环**。`alloc`（nest.rs:140-145）`ptr::write` 按 size_of::\<T\> 字节整值拷贝，把源值**未初始化 padding** 拷入堆块、覆盖 init_block 的零填充；带 padding 的 T 在存活期间被 mark 扫描（scan.rs:53 `read_unaligned` 整字读）→ 读未初始化字节 = UB（Miri 可证）。修复方向（alloc_with 逐字段，nest.rs:149）已落地，但**公共 API `alloc` 仍暴露且无警告**；现有测试全部规避该场景（带 padding 对象在 collect 时均不存活/不被扫描：basic.rs `string_field_released_on_sweep`、p1 `cycle_survives_collect` 等均在 scope 退出后 collect）。 | 用户按 API 文档使用 `nest.alloc(padded_type)` 且对象在 collect 时存活（有 root/被引用）→ 扫描读未初始化字节。 | ① `alloc` 内按 `size_of::<T>()`/`align_of` 对 padding 槽补零（拷贝后清扫）或改为 `alloc_with` 代理；② 至少 `#[doc(hidden)]`/文档显著标注风险并建议 alloc_with（审计-1 建议的「禁止整值路径」未落地）。 |
| MD-2 | **cap < 64 时 `gn_alloc` 下溢预检 → abort 而非 NULL，违反错误契约**。`if size > nest.capacity() - 64`（c_api.rs:253）：cap=1..63 时 `capacity()-64` 回绕为巨大值，任何 size 通过预检 → alloc_block `assert!(total <= inner.cap)` panic → gn_guard abort。`gn_nest_new(name, 1)` 合法返回非 NULL，随后首个 gn_alloc 即崩。 | C 用户传小 cap（如 32 字节）——头文件只说「cap 为 0 时用默认容量」，未限定下界。 | `try_with_capacity` 把 cap clamp 到 ≥ Header 最大开销（≥64 或页对齐），或 pre-check 改 `size.saturating_add(64) > capacity`。 |
| MD-3 | **CI Miri 矩阵排除 fuzz_lite 与 stress**（.github/workflows/ci.yml：`--lib --test basic --test c_api --test p1 --test smoke --test steps` = 33 测试 + doctest）。fuzz_lite 恰覆盖野指针 root_register（依赖 LW-3 防线）、随机 destroy 时序；stress 覆盖 generation 稳定性与 churn。声称「38 测试过 Miri」时这 4 个测试（fuzz 1 + stress 3）不在 CI Miri 矩阵内。 | Miri 覆盖声明超出 CI 实际执行范围；destroy 时序/野指针路径无 Miri 实证（本机补跑 c_api 通过，fuzz/stress 未跑）。 | CI Miri 步骤追加 `--test fuzz_lite --test stress`（Miri 慢但小堆用例可接受）。 |
| MD-4 | **`resolve_nest` 的 `&'static` 生命周期谎言（c_api.rs:54-57）是脆弱的隐式不变量**。当前单线程调用内安全（各 gn_ 入口在引用存活期间不运行用户代码，unregister 先于 free），但该不变量无任何机制固化：未来在 gn_ 函数内引入任何用户代码（dtor 回调、可重入点、OOM 处理）即静默破坏；且 `'static` 使借用检查与 Miri 都无法为其背书。 | 未来重构引入重入点（P2 的 catch_unwind 硬化、错误处理路径）→ 悬垂回归且无编译期信号。 | 收窄：`resolve_nest` 返回生命周期参数化的引用（与调用栈绑定），或把「解析+方法调用」合并为锁内临界区的闭包形式，使不变量显式。 |
| MD-5 | **sweep 与 destroy 的 drop 顺序与 prior 审计记录口径不一致**。实现：sweep（scan.rs:77-112，doomed 按 iter().rev() 收集、顺序执行）与 destroy_all（scan.rs:114）**都**用逆分配序；audit-1 §6 记录为「sweep 分配序 / destroy 逆分配序」。逆序本身更安全（后分配者先析构），非缺陷，但文档/审计口径需同步，避免后续实现按旧口径回改。 | 文档驱动维护时误「修正」为分配序 → 引入不一致。 | 更新 audit-1 §6 第 5 条口径为「sweep/destroy 统一逆分配序」。 |

## 4. Low

| ID | 发现 | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| LW-1 | `Handle::raw()`（handle.rs:23-26）把 addr 截断到低 32 位：`addr as u64 & 0xFFFF_FFFF`。 | >4GB 地址映射下诊断失真（MVP 已注明诊断用途）。 | P1 二进制格式定案时改全 64 位或弃用。 |
| LW-2 | gn_alloc 的 `scope_ref.roots.push(id)`（c_api.rs:262）与 import 的 `pins.push(id)`（c_api.rs:317-320）在 OOM panic 路径下留下未配对计数（nest 侧已登记）。 | 进程内 OOM → panic → gn_guard abort，进程终止，无实际危害。 | 无需修复；注释说明即可。 |
| LW-3 | ffi.rs Miri 分支（:93-102）`Layout::from_size_align(size, 64)`——size 非 64 倍数时 std::alloc 实际按对齐上取整，free 用同一 layout 配对 ✓；与实机页对齐（4096）语义差异不影响扫描 clamp（heap_end = base+cap 双端一致）。 | 无。记录 Miri/实机对齐粒度差异。 | 无需修复。 |
| LW-4 | nest_id 生成 `AtomicU64::fetch_add(Relaxed)`（nest.rs:125-129）——u64 回绕理论可致跨巢混淆；Relaxed 序在单线程语义下无碍。 | 2^64 次建巢（不可达）。 | 无需修复；回绕策略随 HR-3 线程化改造一并定案。 |
| LW-5 | CI 的 clippy/测试矩阵含 `--all-targets`（含 benches），benches/gc.rs 无 guard——无安全问题，仅记录 bench 与库共用。 | 无。 | 无需修复。 |

## 5. 正确点（通过，含证据）

1. **destroy 内部幂等闭环**：`destroyed` 标志（nest.rs:294-296 `destroy()` 先查标志）→ 显式 destroy + Drop 兜底不 double-free；测试 `destroy_is_idempotent`、`drop_guard_fallback`（basic.rs）通过 ✓（audit-2 CR-1 / audit-1 CR-2 修复成立）。
2. **gn_nest_destroy 注册表移除顺序单线程安全**（c_api.rs:131-134）：`Box::from_raw(shell.inner)` → `unregister_nest` → `destroy()`（dtor 运行）。unregister **先于** dtor → dtor（违规）内调用 gn_ 时注册表已 miss，无悬垂窗口；`Box::from_raw` 与 unregister 之间无用户代码交错 ✓。
3. **free-list 合并的 generation 不变量保持**（scan.rs:139-156 merge_free_list `gen = max`）：合并块上任一地址的新对象 gen > 旧占用者 export 时 gen（每次 free 至少 +1），ABA 防线在 merge/remainder 路径均成立（推导：块 gen = 各成分 max ≥ 旧占用者 gen+1）✓（audit-2 H-4 单巢内闭环）。
4. **mark 迭代式 + 置位先行**（scan.rs:30-73 显式工作栈、`hdr.mark != 0` 跳过）→ 环/深图无递归栈溢出 ✓（audit-2 M-1 / audit-3 HI-5 闭环）。
5. **扫描范围不越界**：`round_up8(hdr.size)` 后仍在零填充块内（obj/total 16 对齐、payload≡0 mod 16、header_off=(align-(40%align))%align 推导），且 clamp 到 heap_end（scan.rs:44）✓（audit-1 MD-3 / audit-2 M-2 闭环）。
6. **野指针不读头**：`resolve_addr` 先存活表命中再 `header_of`（nest.rs:404-417，LW-3 修复）；fuzz_lite 的随机野指针 root_register 用例安全 ✓。
7. **跨巢 Handle 混淆已堵**：`with` 校验 `handle.nest_id != self.nest_id`（nest.rs:329）✓（audit-1 HR-3 闭环）。
8. **drop_fn panic/重入守卫**：`call_drop` catch_unwind + abort（scan.rs:119-131）→ 无半清状态；drop_fn 内重入 `alloc/collect` 经 RefCell 借用冲突 → panic → abort，无 UB ✓（audit-1 HR-4 闭环）。
9. **with 三段式 + panic 路径 unpin**：借用释放后才调闭包（HI-A），catch_unwind 保证 unpin 执行（nest.rs:318-343）✓（audit-1 MD-3 闭环）。
10. **panic 不跨 FFI**：gn_guard 全局 catch_unwind → abort（c_api.rs:18-27）✓（H-3）。
11. **C 侧弱引用语义单巢内正确**：export 取当前 gen（c_api.rs:278-296）、import 三重校验（表命中+magic+gen，c_api.rs:307-327）、sweep 移除表条目 → 无 ghost 边/复活 ✓（audit-2 H-5 闭环）。
12. **ffi.rs 平台分支正确**：mmap/munmap 配对、VirtualAlloc(MEM_RESERVE|MEM_COMMIT)/VirtualFree(0, MEM_RELEASE) 参数正确、Miri 分支 alloc_zeroed/dealloc 同一 layout 配对 ✓；`Option<CDtor>`（c_api.rs:103）利用 fn 指针 NULL niche，FFI 安全 ✓。
13. **实测复核**：`cargo test --release` → 38/38 通过（lib 1 + basic 8 + c_api 9 + fuzz_lite 1 + p1 9 + smoke 2 + steps 4 + stress 3 + doctest 1）；`MIRIFLAGS=-Zmiri-tree-borrows cargo +nightly miri test --test c_api` → 9/9 通过（含 HR-4 的 14 处警告，非失败）。

## 6. 残留风险（未覆盖/无法验证）

1. **Miri 盲区**（HR-4）：堆指针经暴露 provenance，Tree Borrows 的别名检查不生效——`&'static Nest` 注册表流、Box::from_raw 时序、drop_fn payload 指针的别名安全结论依赖本报告的静态推导，未获 Miri 实证。
2. **多线程**：HR-3 的跨线程 UAF 无法在单线程 Miri 下复现；loom/threads 化 Miri（`-Zmiri-threads`）或专门的并发 C 测试可进一步验证。
3. **C 侧 UAF 面**（CR-1）：按头文件契约调用即触发，属契约-实现错配；若采用「置毒不释放」方案，需重跑 C 端到端测试确认语义。
4. **padding 面**（MD-1）：`alloc(T)` 的未初始化 padding 需构造「带 padding 存活对象 + collect」的 Miri 测试才能实证（现有 38 测试均规避）。
5. **计划/进度文件缺失**：`C:\Users\Nuctori\plan.md`、`progress.md` 不存在，无法核对任务上下文；本报告仅以代码+测试+CI+prior audits 为据。

## 7. 结论

生产就绪批次的核心机制（destroy 幂等、注册表移除顺序、generation 防线、mark 迭代、drop_fn 守卫、弱引用三重校验）经推导与实测均成立，38 测试全绿。但存在 **1 个发布阻断级契约违背（CR-1：goose.h「destroy 后任何 gn_ 调用安全」为假）**，以及 4 个 High：同对象双 `&mut T` 安全代码 UB（HR-1）、Root 顺序约束无类型强制（HR-2）、注册表跨线程假象（HR-3）、Miri 对核心指针流不检查导致验收证据高估（HR-4）。建议按 CR-1 → HR-1/HR-2 → HR-3 → HR-4 的顺序修复后重新出审计签名。
