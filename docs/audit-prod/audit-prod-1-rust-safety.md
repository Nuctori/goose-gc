## Review

**结论：1 Critical / 4 High / 5 Medium / 5 Low，12 项「通过」。** 已写入 `D:/goose/docs/audit/audit-prod-1-rust-safety.md`。全程只读（未改任何源码/测试），唯一产物是审计文档。

### 核心发现（摘要）

- **Blocker（CR-1）**：`include/goose.h:13` 承诺「destroy 之后任何 gn_ 调用安全返回 NULL/no-op（不崩溃）」，但 `gn_nest_collect/live_count/usage/scope_enter/root_register/root_unregister`（c_api.rs:146/162/372/179/331/356）在 destroy 后直接解引用已 `Box::from_raw` 释放的 shell；二次 destroy = 双重释放。头文件契约与实现注释互相矛盾，测试只覆盖了经注册表的 scope 路径。
- **High（HR-1）**：借用标志是 GC 级而非对象级（gc.rs:23，注释自认「简化」）→ `Handle` 是 `Copy` + `with` 可重入 → 同一对象嵌套 `with_mut` 双 `&mut T`，安全代码 UB（审计-1 HR-1 要求未落地）。
- **High（HR-2）**：`Root` guard（nest.rs:474）无生命周期参数，`drop(nest)` 先于 `drop(r)` 可编译 → 安全代码 UAF，文档约束无类型强制。
- **High（HR-3）**：注册表 `Mutex` + `unsafe impl Send for NestPtr`（c_api.rs:38）+ `resolve_nest` 锁外返回 `&'static Nest`（c_api.rs:54）→ 跨线程悬垂/竞争，「单线程语义」无任何强制，Mutex 造成线程安全假象。
- **High（HR-4，实测证据）**：`-Zmiri-tree-borrows` 跑 c_api 9/9 通过，但 Miri 对 **14 处** integer-to-pointer cast 发警告（nest.rs:265/270/411、c_api.rs:259/317、scan.rs×6、header.rs×2），明示「Tree Borrows does not support integer-to-pointer casts」——整个堆指针流（mmap base→usize→as *mut）在 Tree Borrows 检查域之外，「38 测试过 Miri」的验收证据力被高估，恰是本次审计重点区。
- **Medium**：`alloc(T)` 整值拷贝的 padding 未初始化面未闭环（MD-1，测试全规避）；cap<64 下溢预检→abort 而非 NULL（MD-2）；CI Miri 矩阵排除 fuzz_lite/stress（MD-3）；`&'static` 生命周期谎言脆弱（MD-4）；sweep/destroy 均逆序与 prior 审计口径不一致（MD-5）。
- **通过**：destroy 幂等闭环、unregister 先于 dtor 无悬垂窗口、merge 后 generation 防线保持、mark 迭代+置位、扫描范围 clamp、野指针不读头、nest_id 跨巢校验、drop_fn catch_unwind+abort、with 三段式 panic 路径 unpin、gn_guard、弱引用三重校验、ffi.rs 平台分支与 Miri 分支配对。

### 实测复核

- `cargo test --release` → 38/38 通过（与「38 测试」声明一致）。
- `MIRIFLAGS="-Zmiri-tree-borrows" cargo +nightly miri test --test c_api` → 9/9 通过，14 处 int→ptr 警告（见 HR-4）。