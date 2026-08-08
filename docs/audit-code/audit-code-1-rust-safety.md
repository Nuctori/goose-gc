# GOOSE 实现级对抗性审计 #1：Rust 内存安全（代码级，非文档级）

- 审计对象：`D:/goose` 实现代码（P0+P1 已完成），聚焦 `src/nest.rs`、`src/scan.rs`、`src/gc.rs`、`src/ffi.rs`、`src/header.rs`、`src/scope.rs`、`src/c_api.rs`、`src/handle.rs`
- 基线：`cargo test` 25 绿（1 scan 单测 + 8 basic + 5 p1 + 5 c_api + 2 smoke + 4 steps）+ 1 doctest；`cargo +nightly miri test` 24 绿（miri 下 ffi 用 std::alloc 模拟）
- 方法：静态对抗审查 + 在 `/tmp/goose-audit`（原仓库只读拷贝）中构造 miri/测试套件**未覆盖**的探针实证（原仓库零改动）
- 结论速览：**2 Critical / 2 High / 4 Medium / 4 Low**，附「通过」项与 miri 盲区分析

> ⚠️ 审计期间观察到 `src/scan.rs` 被并发修改（mtime 00:05→00:06；首次读取时文件处于「rebuild_index 函数头缺失、顶层残留语句」的不可编译状态，随后被修复为当前 196 行正确版本）。本报告基于**最终状态**核验，所有行号引用最终态。

---

## 1. Critical

| ID | 发现 | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| CR-1 | **payload 未按 `max(16, align_of::<T>())` 对齐（违反 PDR §5.1 M-7 契约）→ 保守扫描对 align<16 的类型永久失明 → 存活对象被提前 sweep → 悬垂裸指针 UAF**。`alloc_block`（nest.rs:157-161）把**块起始**对齐到 `align = t_align.max(16)`，但 `header_off` 按 `t_align` 计算（`is_multiple_of(t_align)` 分支对 1/2/4/8 对齐类型成立 → `header_off=0`）→ payload = obj+40 ≡ **8 mod 16**。`candidate_is_ref`（scan.rs:49）第一道检查 `word & 0xF != 0` 直接拒绝该地址 → **u8/u16/u32/u64/f64/usize/String/i32/默认对齐 struct 的 payload 地址永远不可能被识别为引用** → 仅靠裸指针可达的 child 对象在 collect 时被回收。**已实证**（拷贝仓库内测）：holder 被 pin、child 仅经 `holder.next: Option<*mut Node>` 可达，collect 后 child 被 sweep（`child_alive=false`）；16 对齐对照组存活（`child_mod16=0 → alive=true`）。miri 24 绿的原因：**全部测试从未断言「仅裸指针可达对象在 collect 后存活」**——纯 Rust 路径下 mark 只在 roots/pins 非空时扫描，而 scope 存活期间 collect 被借用检查拦截、guard 结束后 roots 已清空，故 mark 在 Rust 测试中从不扫描任何对象；唯一执行 mark 的 c_api 测试用的是 16 对齐 C 对象且无引用边断言。 | 任意 Rust 对象（align<16，即绝大多数标量/指针/默认 struct 类型）作为图节点，经 `as_ptr()`/裸指针字段互连后，由 C 侧 `gn_root_register`/`gn_import` 保活其中一端、外部 `gn_nest_collect` 驱动回收 → 另一端被误回收 → 之后解引用悬垂裸指针 = UAF。P2 若放开 scope 内 collect，纯 Rust 路径立即全量可达。 | 一行核心修复：`header_off` 的 `is_multiple_of`/填充计算改用 `align`（=max(16, t_align)）而非 `t_align`（对 t_align=8：header_off=8 → payload=obj+48≡0 mod 16，且 48 mod 8=0 仍满足 T 自身对齐）。配套：新增测试「一端 pin + 裸指针引用另一端 + collect + 断言双方存活」（当前套件结构性缺口）。 |
| CR-2 | **`alloc(val)` 整值 `ptr::write` 拷贝源值未初始化 padding → 保守扫描读未初始化内存 = UB（miri 实证）**。`alloc`（nest.rs:121）`ptr::write(payload, val)` 按位拷贝 `size_of::<T>()` 字节，把栈上临时值内部**未初始化 padding**（如 `struct { a: u32, b: u64 }` 的 4 字节孔）拷入堆块，覆盖 `init_block` 的零填充；随后 mark 的 `read_unaligned`（scan.rs:34）读该 padding → 抽象机 UB。**miri 实证**：在拷贝仓库给带 padding 类型 + pin + collect 的测试，miri 报 `Undefined Behavior: ... encountered uninitialized memory, but expected an integer (src/scan.rs:34)`。当前 miri 24 绿是因为没有测试让带 padding 的 Rust 对象被 mark 扫描（C 侧对象整块零填充 + C 只写字段 → padding 保持已初始化的 0，安全）。代码注释自认「整值拷贝风险」但 `ScopeGuard::alloc`/`Nest::alloc` 仍默认走该路径。 | 任何带 padding 的 Rust 类型经默认 `alloc` 分配，且在 mark 执行期间存活（同 CR-1 的混合/C 驱动场景，或 P2 scope 内 collect）。优化器可据此做 UB 推断（如假定对象不可变），不止是 miri 报错。 | ① 默认路径改为逐字段初始化契约（`alloc_with`，已存在且安全——`write_bytes` 使 padding/未初始化字段字节为已初始化 0）；② 保留 `alloc(val)` 则必须在文档/审计记录中明确「禁止被扫描」的 carve-out，或由 `alloc` 内部改为「零填充 + 仅拷贝已初始化字节」的等价物（通用不可行 → 倾向 ①）；③ 补「带 padding 类型 + pin + collect」测试作为回归门（miri 会立刻红）。 |

---

## 2. High

| ID | 发现 | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| HR-1 | **FFI 传入 size 无算术溢出防护：release 下静默 wrap → 越界写 → SIGSEGV（实证 0xc0000005）**。`alloc_block`（nest.rs:161 `total = header_off + SIZE + payload_size`、nest.rs:198-200 `obj_off + total <= cap`）对 C 侧 `gn_alloc(scope, size)` 的任意 `usize` size 无 checked 运算：先小分配使 bump>52，再传 `size = usize::MAX-100` → `obj_off + total` 在 release（overflow-checks 默认关）下回绕为小值 → 容量断言误过 → `write_bytes(obj, 0, usize::MAX-52)` 向未映射内存写入 → 进程崩溃；debug 下为 double-panic abort（0xc0000409）。**实证**：拷贝仓库 release 构建运行 FFI 探针 → `STATUS_ACCESS_VIOLATION`。miri 因自带 overflow 检查（回绕即报错）且套件无此输入，无法呈现 release 的静默 wrap 行为。 | C 侧传入不可信/损坏的 size（文件长度字段、网络数据）→ 任意崩溃，wrap 落点不同时可能成为可控 OOB 写。 | `total`、`obj_off + total`、`payload + size` 全部改 `checked_add`/`checked_mul`，失败路径返回 NULL（C）或 `Err`（Rust），绝不 panic 跨 FFI 边界、绝不回绕。 |
| HR-2 | **pins 集合非引用计数：`with()` 无条件 `remove` 他人 pin（实证 `still_pinned=false`）→ C 侧保活的 pin 被剥离 → 提前 sweep → C 指针悬垂 UAF**。`Nest::with`（nest.rs:287 insert / nest.rs:296 remove）把「with 临时 pin」与 C 侧 `gn_root_register`/`gn_import` 的持久 pin 共用同一个 `HashSet<u64>`，不做引用计数；任何一次 `with()` 结束都会把该 id 从 pins 中剥掉。**实证**：`pin_id(id)`（模拟 C root_register）→ `nest.with(&h, ...)` → 断言 `pins.contains(id)` 失败（被剥离）。 | 混合 API：C 侧 `gn_root_register`/`gn_import` 保活某对象，Rust 侧随后对同一对象调 `nest.with()` → C pin 消失 → 下一次 `gn_nest_collect` 把 C 仍持指针的对象 sweep → C UAF。 | pins 改 `HashMap<u64, usize>` 引用计数（insert+1/remove-1，归零才删），或 with 的临时 pin 与 C pin 分集合管理；C 侧 unpin 语义（`gn_scope_exit` 批量 unpin）同步改为计数递减。 |

---

## 3. Medium

| ID | 发现 | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| MD-1 | **`with()` 闭包期间持有 `inner` 的 `RefCell` 独占借用 → 同一 nest 上任何嵌套访问（含**不同对象**的第二次 `with`/`get`/`alloc`）必 panic**（实证 `RefCell already borrowed`）。这也恰好封死了「Copy Handle → 双 GC → 双 `&mut`」的别名路径（HR-1 设计项意外闭环，见通过项 #10），但代价是同一 nest 无法同时以两把 GC 访问两个对象（如跨对象 swap）。 | 用户自然的组合：`nest.with(&h1, |g1| nest.with(&h2, |g2| ...))` 访问两个不同对象 → panic。 | 文档化限制；或把 with 的 `inner` 借用降级为只在校验/登记阶段持有（用 `RefCell<HashSet>` 单独管理 pins，避免整表独占贯穿闭包）。 |
| MD-2 | **C 侧销毁/生命周期顺序无守卫：`gn_scope_exit`/`gn_alloc` 在 `gn_nest_destroy` 之后调用 → `scope.nest` 悬垂指针 → UAF**。`gn_scope_t`（c_api.rs:30-35）持裸 `*mut Nest`，`gn_scope_exit`（c_api.rs:98-107）直接解引用；`Nest::destroy` 只置 `destroyed` 标志，C scope 不知道。头文件契约「先 exit scope 再 destroy nest」无任何机制强制。 | C 用户按任何顺序误用（异常路径/回调时序）→ 对已 munmap/Box-drop 的 Nest 解引用 → UAF/段错误。 | scope 结构改持 nest 的弱句柄（`Arc` 或 nest_id + 全局注册表），exit 时校验 nest 存活；或 destroy 时遍历登记中的 scope 一并失效（`Cell<bool>` 失效标记）。 |
| MD-3 | **`with()` 闭包 panic → `inner.pins.remove` 不执行 → 对象永久 pin（泄漏）**（实证 `still_pinned=true`）。非 UB，但对象从此不可回收，且若多次触发可累积。 | 用户闭包内 panic（错误处理、assert）后 catch_unwind 恢复 → 目标对象永驻堆。 | RAII pin guard（`struct PinGuard` 持 `&NestInner`/`&Nest`，Drop 时 remove）；与 HR-2 的引用计数修复合并实施。 |
| MD-4 | **4GB+ 单对象：`hdr.size = size as u32` 截断（header.rs:34）→ mark 扫描上界 `payload+round_up8(截断后 size)` 过小 → 对象尾部引用漏标 → 尾部 child 提前回收**。需 cap > 4GB（`Nest::with_capacity` 或 `gn_nest_new(cap)` 可配）且单对象 > 4GB，64 位可行。另有同源：`objects.len() as u32` / `id_index` u32 下标在 >4G 对象时截断（nest.rs:250 等）。 | 大内存场景（>4GB 堆 + >4GB 单对象，或 >2^32 个对象）→ 漏标 → UAF。 | size/下标改 `usize`（或分配时 `try_from` 失败返回 NULL）；header 的 size 字段与 scan 均以 usize 为准。 |

---

## 4. Low

| ID | 发现 | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| LW-1 | **`Handle::raw()`（handle.rs:19-22）把 addr 截断为低 32 位**——`generation<<32 | addr & 0xFFFFFFFF`；堆基址 >4GB（mmap 高地址/大 cap）时 raw 值丢失高位，不同对象可碰撞同一 raw。当前仅诊断用途（c_api 用完整 `gn_handle_t`），未实际用于 round-trip。 | 未来若以 raw() 做 C 句柄/序列化 → 对象混淆。 | 删除或改 64 位完整编码（`(generation << 48) | (addr_low48)`），并注明仅供诊断。 |
| LW-2 | **非 Linux Unix 的 `MAP_ANONYMOUS` 固定写死 `0x1000`（ffi.rs:51-53）**——macOS/BSD 正确，但 Solaris/illumos（0x100）、AIX 等错误 → mmap 失败 → `alloc_pages` 返回 NULL → 建巢 assert panic。fail-safe（不 UB），但平台不可用。 | 在 Solaris 系目标上构建/运行。 | 按目标三态分派：Linux 0x20 / BSD·macOS 0x1000 / 其余（Solaris 0x100）显式列出或改用 `MAP_ANON` + `cfg` 表；声明 64 位 Linux/macOS/Windows 为首要目标。 |
| LW-3 | **`gn_export`/`gn_root_register` 在**任何校验之前**对用户传入 ptr 执行 `header_of(ptr)` 读 40 字节（c_api.rs:182、229）**——ptr 非法（接近 0 地址/未映射）时 SIGSEGV；依赖 C 契约「必须是 gn_alloc 返回值」。 | C 侧传入损坏指针（尤其 `ptr < 40`）。 | 先做区间/表命中校验再读头（与 `resolve_raw` 同序）；或文档明确 UB 面。 |
| LW-4 | **陈旧注释**：nest.rs:224「header_of(payload)=payload-32」应为 40（Header::SIZE）；`mark` 的 `payload + round_up8(size)`（scan.rs:31）与 `hdr.size` 依赖「size ≤ cap」隐含无溢出（4GB+ 场景见 MD-4）。 | 无功能影响；注释误导后续维护者（32B 头已改为 40B）。 | 注释修正；扫描上界补 `checked_add` 兜底。 |

---

## 5. miri 盲区总结（任务重点：miri 测不到什么）

| 盲区 | 为什么 miri 测不到 | 对应发现 |
| --- | --- | --- |
| **保守扫描保留语义零断言** | 纯 Rust 路径下 mark 永不扫描（scope 存活期间 collect 被 `&mut self` 借用拦截；guard 结束后 roots 清空）；唯一跑 mark 的 c_api 测试只扫 16 对齐 C 对象且不验证引用边 → miri 在「扫描正确性」上结构性失明 | CR-1 |
| **`alloc(val)` 的 padding UB** | 需要「带 padding 的 Rust 对象 + 被 mark 扫描」组合，套件不存在；一旦存在，miri 立即报（本审计已在拷贝中实证） | CR-2 |
| **release 算术回绕** | miri 恒开 overflow 检查，回绕即报错；而真实 release 静默 wrap 成越界写 → miri 与实机行为分叉 | HR-1 |
| **真实 syscall/常量错误** | miri 分支用 `std::alloc` 模拟，从不执行 mmap/VirtualAlloc/munmap 调用与平台常量（MAP_ANONYMOUS、调用约定） | LW-2（本审计核验 Linux/macOS/Windows 64 位声明与常量正确，见通过项 #8） |
| **pin 计数/panic 路径** | 需混合 C+Rust API 或故意 panic；套件无此组合 | HR-2、MD-3 |
| **C 顺序误用（destroy 后 access）** | C 侧非法使用不在 Rust/miri 视线内 | MD-2 |

---

## 6. 通过项（独立核验正确，明确列出）

1. **destroy 幂等闭环**（CR-2 设计项）：`destroyed` 标志 + `Drop = destroy` 双路径幂等，`destroy_is_idempotent`/`drop_guard_fallback` 测试覆盖；`destroy` 后 `with`/`resolve_raw` 返回 None、`collect` no-op、`alloc` assert。✓
2. **collect/destroy 取 `&mut self`**（HR-2 设计项）：scope 存活期间 collect 被借用检查拦截；`with` 内重入被 `RefCell` 拦截（panic 而非 UB）。✓
3. **`with()` 的 nest_id 校验**（HR-3 设计项）：nest.rs:271 `handle.nest_id != self.nest_id → None`，跨巢类型混淆已堵。✓
4. **`resolve_raw`/`with`/`candidate_is_ref` 的读头顺序**：一律「先 addr_index 存活表命中、后 `header_of` 读 magic/generation」→ 不会对堆外/已回收地址读头（`with`/`resolve_raw` 命中即活，`candidate_is_ref` 命中才读）。✓
5. **drop_fn 恐慌遏制**（HR-4 设计项）：`call_drop` catch_unwind + 记录 + `abort`，杜绝 sweep/destroy 半清状态 double-drop；sweep 逆分配序、destroy 逆分配序一致；drop_fn 重入 nest 方法 → RefCell panic → catch → abort（fail-safe）。✓
6. **Header 布局**：`repr(C)`，`magic(8)+Option<DropKind>(16，无 niche 正确)+size(4)+mark(1)+pad(3)+generation(8)=40B`，对齐 8；`header_off` 取值恒 ≡0 mod 8（header 8 对齐成立）；全代码经 `Header::SIZE` 常量访问。✓
7. **C 侧对象安全**：`alloc_raw` 恒传 align=16 + `init_block` 整块零填充 → C 对象 payload ≡0 mod 16 且 padding 保持已初始化 0 → 扫描路径对 C 对象安全（CR-2 只伤 Rust `alloc`）。✓
8. **ffi.rs 声明核验**（64 位）：Linux `MAP_ANONYMOUS=0x20`、macOS/BSD `0x1000` 正确；`mmap/munmap/VirtualAlloc/VirtualFree` 签名与返回处理（MAP_FAILED/NULL 判定）正确；Windows `MEM_RELEASE` + size=0 语义正确；miri `alloc_zeroed`/`dealloc` 配对正确。✓
9. **mark 迭代 + 置位先行**（防环/深图栈溢出）；`scan_end` clamp 到 `heap_end`（末块不越映射）；`read_unaligned` 用 8 字节步进，读取始终在映射内且已初始化（除 CR-2 的 alloc() padding）。✓
10. **GC 借用标志封死同对象双 `&mut`**（HR-1 设计项）：GC 级 `RefCell<()>` 挡住同 GC 重入；「Copy Handle → 两次 with → 双 GC → 双 with_mut」的路径被 NestInner 独占借用（MD-1 的 panic）拦截——**实证为 panic 而非静默别名**，安全面成立（代价见 MD-1）。✓
11. **Handle Rust 侧类型安全**：字段 `pub(crate)` 不可伪造、`export(self)` 消费式单次导出、`PhantomData<T>` 保证 T 绑定；Handle 含 `RefCell` 的 GC 不可 Copy、Nest 不可 Send/Sync → 单线程模型自洽。✓
12. **free-list first-fit/切分/合并 + generation 单调**：切分余块 16 对齐、gen 沿袭偏高保守；sweep 时 gen+1 保证地址复用后旧 Handle 失效（H-4）；`merge_free_list` 单测覆盖。✓
13. **ZST/空 payload/边界读取**：size=0 时 scan 循环不读字；`gn_alloc(scope, 0)` 返回 NULL；块尾 7 字节越读（size 非 8 倍数时）落在映射内已初始化区域，方向安全。✓

---

## 7. 残留风险（本审计未覆盖/无法验证）

1. **32 位目标**：`ffi.rs` 的 `isize` offset、`usize` 语义、Header 布局（LW-4 设计项）未在 32 位实测；代码注释自认 64 位优先。
2. **多线程演化**：当前单线程模型靠 `RefCell`/`!Send` 自洽；若 P2 引入每线程 Nest + 跨线程 Handle，pin 计数（HR-2）与 nest_id 校验需重审。
3. **P2 若放开 scope 内 collect**：CR-1（扫描失明）与 CR-2（padding UB）从「需混合 C/Rust」升级为纯 Rust 全量可达，必须在 P2 前修复。
4. **保守扫描方向性残留**：内部指针（指向字段而非 payload 起始）漏标仍属用户责任；CR-1 修复后该边界不变。
5. **C 侧 DTO/dtor 内非法操作**（访问岛内对象、调用 gn_ 函数）依赖文档契约与 abort 兜底，无编译期防护。

---

## 8. 结论

**必须先修**：CR-1（header_off 按 `max(16, align_of)` 计算 + 补扫描保留语义测试）、CR-2（默认路径改 `alloc_with` 逐字段契约或显式 carve-out）、HR-1（FFI size 全链 checked 运算）。**建议随 P1.1 修**：HR-2（pin 引用计数）、MD-1/MD-3（with 借用面与 pin RAII）、MD-2（C scope 失效守卫）。**低成本**：MD-4、LW-1~4。

25 绿 + 24 miri 绿是**真实的**，但覆盖存在结构性盲区：保守扫描的正确性从未被任何测试断言，CR-1/CR-2 正是寄生在该盲区上；本报告全部结论均有拷贝仓库中的可复现探针实证。
