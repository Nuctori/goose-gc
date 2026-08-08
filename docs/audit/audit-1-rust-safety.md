# GOOSE-PDR 对抗性审计 #1：Rust 侧内存安全

- 审计对象：`C:/Users/Nuctori/goose/GOOSE-PDR.md`（Draft v0.2，纯设计文档，无配套代码）
- 审计范围：Rust 侧内存安全——UB 面、double-free/UAF 路径、生命周期/类型系统漏洞、drop_fn 机制、与 Rust 语义的冲突点、上一轮审计遗漏
- 上下文：任务指定的 `C:\Users\Nuctori\plan.md` 与 `C:\Users\Nuctori\progress.md` 均不存在（ENOENT），仅以文档全文为据
- 平行审计：`audit-2-gc-algorithm.md`（算法/工程正确性）、`audit-3-c-ffi-consistency.md`（C FFI/文档一致性）已存在；本报告聚焦 Rust 侧内存安全，重叠处交叉引用并补充机制层面的独立分析
- 结论速览：**2 Critical / 4 High / 5 Medium / 5 Low**，另列「通过」项与「上一轮修复闭环核验」

---

## 1. Critical

| ID | 发现 | 影响场景 | 修复建议 |
| --- | --- | --- | --- |
| CR-1 | **C1 修复按文档描述未闭环：`write_bytes(0)` + `ptr::write` 的组合无法保证 padding 已初始化**。§5.1/§5.2 声称「先零填充整个分配块、再 ptr::write 写入 T ⇒ padding 为确定值」；§7 声称「已消除：alloc 全块零填充」；§10 列 C1 闭环。但 `ptr::write` 是整值按位拷贝（`copy_nonoverlapping` size_of::\<T\>() 字节），会把**源值内部的未初始化 padding**（如 `Player { name, hp, weapon }` 中 hp 与 weapon 之间的字节，栈上构造时抽象机视为未初始化）逐字节拷入目标块，**覆盖掉刚写入的零**。按 Rust 抽象机/Miri 模型，拷贝传播未初始化字节；随后保守扫描（§5.3 逐字读 payload）读取这些 padding 字 → 正是 C1 声称消除的「读未初始化内存 = UB」（Miri 报错，优化器可静默利用）。在 LLVM 实机上因编译器常整槽写栈临时变量而多半表现正常，但文档自己的验收标尺（Miri 洁净）不满足。**C 侧二次开口**：§6.2 `gn_alloc` 未规定零填充，C 代码写 struct（字段赋值不写 padding）→ 扫描读 C 对象 padding = 从未被任何人写过的字节 → 同源 UB（该点 audit-2/audit-3 均未覆盖）。 | 文档声称的唯一 Critical 修复按其指定机制不成立；任何带 padding 的 T 对象在 Miri/抽象机下扫描即 UB；C 侧对象无条件带病。 | ① 主修复：提供 `alloc_with<T>(init: impl FnOnce(&mut MaybeUninit<T>))`，在零填充块上**逐字段初始化**（`(*slot.as_mut_ptr()).field = v` 只写字段字节、不碰 padding）；明确文档化「禁止 `slot.write(整值)`/`ptr::write` 整值路径」——`MaybeUninit::write` 同样传播未初始化 padding，不解决问题。② 兜底：若保留 `alloc(T)` 整值路径，须在 §7 诚实边界中把「T 内部 padding 读取」列为已接受风险（carve-out），并注明 Miri 无法通过。③ C 侧：`gn_alloc` 强制 `memset` 整块（header+payload+rounding）或等价 calloc 语义。 |
| CR-2 | **destroy() 与 `Nest: Drop = destroy` 双重执行 → 同一批对象 drop_fn 双调 → String/Vec/Box 缓冲 double-free**。§5.5（M4）规定「Drop 即执行 destroy」作为忘记调 destroy 的兜底，但未规定任何幂等机制；§6.1 规范示例就是「显式 `nest.destroy()` 后让 nest 在作用域结束自然 drop」。两条路径都无条件执行 destroy：第二次执行时对象已被 drop、堆已 munmap，drop_fn 再跑一遍 = 对已释放的 String 缓冲 double-free（glibc 检测即崩 / 攻击面），且 munmap 已映射外区域。**M4 修复（防泄漏）引入了新的确定性 double-free 路径，上一轮审计未覆盖**（audit-2 CR-1 同源，本报告从 drop_fn 双调机制角度确认）。 | 文档自己的示例流程（destroy 后自然 drop）即触发；任何「显式 destroy + 后续 drop」的常规用法 → 内存破坏。 | 规定幂等：`Nest` 持 `destroyed: bool`（或 heap 置 null），`destroy()` 取 `&mut self` 先查标志；`Drop` 仅当未销毁时执行销毁逻辑；其余全部方法（collect/with/import/alloc）入口先查标志。文档写明「destroy 恰好执行一次，重复调用为 no-op」。 |

---

## 2. High

| ID | 发现 | 影响场景 | 修复建议 |
| --- | --- | --- | --- |
| HR-1 | **with_mut / Deref 别名 → 同一对象同时存在 `&mut T` 与 `&T`（或双 `&mut T`），safe-code 即触发 UB**。§4.2 组件清单仍列「GC\<'scope, T\> … Deref 到 T」；§6.1 提供 `with_mut(&self, …)` 内部由裸指针铸造 `&mut T`。路径：(a) `let r = &*gc;` 存活期间调 `gc.with_mut( | m | …)` → `&T` 与 `&mut T` 别名同对象；(b) GC 若实现 Copy/Clone → `let g2 = *g;` 双 GC 双 `with_mut` 嵌套 → 双 `&mut`；(c)`export(&self)` 可重复调用 → 同对象双 Handle → `nest.with_mut(h1, …)` 内嵌 `nest.with_mut(h2, …)` → 双 `&mut`。三条路径全部落在安全代码内，借用检查器看不到（`&mut` 从裸指针铸造）。 | 共享内存语义的 GC 系统里「同一对象多条访问路径」是常态，按文档示例组合使用即可能踩中；这是 safe-code 级别的 UB。 | ① 每对象运行期借用标志（RefCell 式：with_mut 时置位、闭包结束/panic 时 RAII 释放，冲突 panic）——把 UB 变 panic；② GC 规定非 Copy（移动语义）；③ `export(self)` 消费式、单次导出；④ 删除 §4.2 的 Deref 行（与 C2 口径一致），只留 with/with_mut。 |
| HR-2 | **collect/destroy 签名未定（现为 &self 语义）→ 闭包内重入与引用逃逸两条 safe-code 路径**。路径 A（重入）：`p.with_mut( | t | nest.collect())` / `nest.destroy()` 可编译（collect 若 &self）→ sweep 在 `&mut T` 存活期间扫描其内存（别名读 = UB），destroy 则在 `&mut`存活期间 munmap（UAF）。路径 B（逃逸）：`let r = nest.with(h, | x | x);` 若 with 返回 `R = &'a T`，r 绑定 &nest；随后`nest.collect()`（&self）编译通过 → 无根对象（Handle 弱引用）被 sweep → **r 悬垂，safe-code UAF**。 | 文档把「collect/destroy 仅由外部调用」作为自觉约束，无任何编译期/运行期拦截；路径 B 是文档 API 的自然组合。 | ① `collect()`/`destroy()` 取 `&mut self`：闭包内重入被借用检查器拦截（闭包捕获 &nest，&mut 冲突 → E0502），引用逃逸路径同样被拦（r 持 &nest 共享借用）；配合 CR-2 的 destroyed 标志。② 代价与取舍：若 GC 持有 `&'scope Nest` 真借用，则 scope 内（GC 存活期间）无法 collect——与 §6.1 示例（scope 后 collect）一致，建议明确「collect 仅能在无 GC 存活时调用」并写入文档。 |
| HR-3 | **Handle 跨 nest 类型混淆：§5.6 校验清单漏 `nest_id` 检查**。Handle 结构体含 `nest_id: u64`（§5.6），但 import 校验只列 (a) 地址区间+payload 起始+magic、(b) generation。两个 Nest 先后 mmap 到同一地址区间（destroy 后重建，内核常复用基址）：旧巢 Handle(addr=X, gen=g) 对新巢 `nest.with()` 校验，(a)(b) 全过（新巢在 X 处对象 gen 恰为 g，magic 是全局常量）→ 对**不同真实类型**的对象按 Handle\<T\> 解引用 → 类型混淆 UB。generation 跨 nest 重置为 0，单巢内递增防线在此失效。 | 「destroy 后立刻重建同构 Nest」（文档定位为阶段性任务堆，这是常规生命周期）→ 旧 Handle 误用新巢 → 类型混淆。 | 校验清单加第 (0) 条：`handle.nest_id == self.nest_id`，不等即返回 None（O(1)）。同时规定 Handle 构造字段私有防伪造。（audit-2 H-3 同源确认） |
| HR-4 | **drop_fn 执行期无 panic 遏制、无重入守卫**。① panic：sweep/destroy 对每个对象调 `drop_in_place::<T>`，用户 Drop 可 panic（debug_assert/unwrap 常见）→ sweep/destroy 中途退出：部分对象已 drop、mark 位半重置、户籍部分清除 → 之后任何 collect/destroy/alloc 都可能在半清状态上再跑 drop_fn → double-drop 或读已释放内存；若发生在 Nest::drop（如 unwind 途中）→ 双重 panic → abort。② 重入：drop_fn（用户 Drop）内调用 `nest.alloc/collect/destroy` → sweep 正迭代户籍表时表被改写（Vec 扩容/条目移除）→ 迭代器失效、递归 sweep、状态损坏。文档只禁止「drop_fn 内解引用岛内指针」（§5.5），未覆盖调用 Nest 方法与 panic。 | 任何含可 panic Drop 的用户类型（Rust 生态常态）+ collect/destroy → 级联内存破坏或 abort；Drop 内意外调用 nest 方法 → 静默损坏。 | ① 每个 drop_fn 用 `catch_unwind` 包裹：捕获后记录「首个 panic」并继续其余对象，全部结束后统一 abort（或标记 Nest poisoned，拒绝后续操作）——与 Rust「析构不应 panic」约定对齐；② 运行期 `in_destroy/in_sweep: Cell<bool>` 守卫：Nest 方法入口检测到处于 drop 阶段即 panic/abort；③ 文档把约束从「不得解引用岛内指针」升级为「drop_fn 不得调用 Nest 任何方法、不得访问任何岛内对象」。 |

---

## 3. Medium

| ID | 发现 | 影响场景 | 修复建议 |
| --- | --- | --- | --- |
| MD-1 | **GC 对象身份（id）的解析契约未定义；若 id = 户籍表 Vec 下标，sweep 移除条目后索引漂移 → 根指向错误对象 → 巢内类型混淆**。§5.1 有 `objects: Vec<ObjectMeta>` 与 `next_id: AtomicU64`，但未规定 GC.id 与户籍条目的映射。若 id 即 index：sweep 用 remove/swap_remove 删条目 → 存活 GC 的 id 现在解析到另一个对象（可能不同类型）→ Deref/with_mut 按 T 操作错误对象 → UB。若 id 是稳定计数（next_id），则需规定 id→entry 的查找结构（Vec 线性/哈希），文档未写。 | 实现者按最直观的「id=index」落地即引入巢内类型混淆；sweep 移除是每次 collect 都发生的常规操作。 | 明确契约：id 为 `next_id` 单调递增的稳定 u64，与地址无关；户籍表条目增删不改变存活对象 id 的解析；查找结构文档化（MVP 线性扫描或独立 HashMap，见 audit-2 M-3 的 bitmap 建议）。sweep 移除条目必须保序（retain/分区压缩，不能用 swap_remove）——与 M1 承诺联动。 |
| MD-2 | **destroy 之后无操作守卫 → 读已 munmap 内存（SIGSEGV）或静默 UB**。destroy 后 `nest.with(handle)` 的校验先做「addr 落在岛堆区间」（对记录的虚拟区间做算术比较，仍成立），随后读对象头做 magic/generation 校验 → **读已解除映射的内存** → 段错误；`collect()` 后 destroy 同样遍历已失效堆。文档未定义「destroy 后一切操作非法」的错误形态。 | 「destroy 后误用」（用户按示例 destroy 后仍持有 handle 并调用 with）→ 进程崩溃，且崩溃点远离根因。 | CR-2 的 `destroyed` 标志兼作全方法入口守卫：destroy 后任何 alloc/collect/with/import 返回错误（Rust 侧 `Err`/`None`，C 侧 NULL）或 panic——绝不触碰堆内存。可选再加 heap epoch 使 Handle 校验在 destroy 前就能识别陈旧 handle。 |
| MD-3 | **尾部字读取越界未界定**。§5.3 按 8 字节字扫描 payload，T 的 size 未必为 8 倍数：最后一个对象的末字 `roundup(size,8)` 可能越过 mmap 堆末端 → STW 中 SIGSEGV；中间对象的末字越入下一块头部（该内存已初始化、可读，但其内容会被当作候选字 → 低概率 ghost 边，方向安全但属无效开销）。 | 末尾小对象（size 非 8 倍数）+ 堆末端对齐不佳 → mark 阶段崩溃；越入邻块头部在低地址映射平台可能偶发误标。 | 块尺寸统一向上取整到 8/16 对齐、堆 mmap 尺寸对齐 16，使任何 payload 的字粒度读取不越映射边界；扫描上界 clamp 到堆末端。（audit-2 M-2 同源，本报告补充「块尺寸取整」这一具体修法） |
| MD-4 | **Handle 弱引用语义与 G7/Go 语义期望落差：导出即「保活」是 Go 心智，实际是「导出后一次 collect 即静默回收」**。§5.3 把「Handle 导入」列为 Root 集合成员，§5.6/§6.1 语义却是弱引用（不计数、collect 后 with 返回 None）——同一文档两处口径冲突。§6.1 注释「Handle 保持存活」会误导用户以为目标被保活。安全上无 UB（with 校验失败返回 None），但数据静默消失是设计层面的坑。 | 跨 scope 持 Handle 期间外部触发 collect（文档 G5 明确 collect 由外部驱动）→ 目标被 sweep，with 返回 None，游戏/解析器数据无声丢失。 | 定案并文档化：弱引用语义 + with 调用期间临时 pin 目标为 Root（防闭包内被 sweep）+ 显著标注「Handle 不保活」；或改为强引用（Handle 表入 Root 集合）并接受泄漏语义。§5.3「Handle 导入」措辞必须与定案对齐。（audit-2 H-2 同源确认） |
| MD-5 | **内部指针 footgun 的 Rust 侧形态**。R1（§9）文档化了「不支持指向字段的内部指针」——但 Rust 侧 `with_mut( | t | …)` 让拿 `&mut t.weapon`地址是自然操作：若该地址被写进另一对象（或外部）并仅靠它引用目标，保守扫描看不到（候选字必须命中 payload 起始），目标对象被提前 sweep → 之后经内部指针访问 = UAF。文档把这一面归为「用户责任」，但 §6.1 示例（`weapon.owner: Option<*mut Player>` + `as_ptr()`）与内部指针模式混用时的边界不够醒目。 | 对象仅通过字段内部指针可达（如把 `&mut p.weapon` 存到某容器）→ 被 sweep → 悬垂访问。 | 在 §6.3/§9 R1 加 Rust 侧专属警示：任何存入被扫描内存/外部的指针必须是对象 payload 起始地址；提供 `#[deny]`-风格 lint 或调试期检测（记录内部指针来源，sweep 前断言）作为工程兜底。 |

---

## 4. Low

| ID | 发现 | 影响场景 | 修复建议 |
| --- | --- | --- | --- |
| LW-1 | **§4.2 仍列「Deref 到 T」与 C2「闭包 API 已堵」口径矛盾**；§6.1 示例 `p.as_ptr()` 未标 unsafe（as_ptr 已声明为 unsafe 逃生口）。 | 实现者按 §4.2 保留 Deref → C2 的防护面实际未建立（`&*gc` 路径仍在）；示例误导。 | 删除 §4.2 Deref 行；示例补 `unsafe {}`。 |
| LW-2 | **GC 进 struct 字段的禁令只是约定（§3.2），无法编译期强制**；GC 的 Copy/Clone 语义未规定（HR-1 依赖此定案）。 | 违反约定 → root 注册错位/别名面扩大，但无编译报错。 | 文档定案 GC 非 Copy；可选提供 `#[doc(hidden)]` 内部字段 + `!Send` 使违规更明显。 |
| LW-3 | **跨 nest scope 混用无防护**：在 nest A 的 `nest_scope!` 内对 nest B 调 `alloc` → GC 生命周期合法（同一 'scope），但 root 注册到 B 的 root set、由 A 的 scope guard 负责注销 → 归属错配（提前注销或滞留）。 | 双 nest 嵌套使用（P2 前非常规）→ root 生命周期错乱。 | TLS ScopeStack 条目绑定 nest_id；GC::new 校验当前 scope 归属，不匹配 panic。 |
| LW-4 | **对象头布局未定 repr/字节偏移**：`MAGIC(8)+drop_fn(8)+size(4)+mark(1)+generation(4)`=25B，32 位目标下 drop_fn 为 4B、对齐规则变化；scan/校验按固定偏移读头 → 平台差异。 | 32 位目标（文档未排除）→ 头偏移错误 → 校验全错。 | 明确 `#[repr(C)]` + 常量偏移（offset_of!），文档声明 64 位为首要目标（与 audit-2 L-1 的 64-bit-only 建议联动）。 |
| LW-5 | **递归 mark 栈溢出与 alloc 失败未定义**：mark 伪代码无「已置位跳过」、递归深度随图深增长（G6 环场景即无限递归）；alloc 堆满/`ptr::write` 后登记失败（OOM）的路径未定义（对象未登记 → destroy 不调 drop_fn → 泄漏而非 double-free，方向安全）。 | 深图/环 → mark 崩溃；堆满 → 未定义失败形态。 | 迭代 mark 栈 + 置位先行（audit-2 M-1/audit-3 HI-5 已详述，不重复）；alloc 失败返回 `Result` 并保证「未登记不调 drop_fn」（当前泄漏方向安全，仅需文档化）。 |

---

## 5. 上一轮修复闭环核验（任务指定重点）

| 上一轮 ID | 声称 | 核验结论 | 依据 |
| --- | --- | --- | --- |
| C1（Critical） | alloc 全块零填充消除读未初始化 padding 的 UB | **未闭环（CR-1）**：`ptr::write` 整值拷贝把源值未初始化 padding 拷回目标块，覆盖零填充；C 侧 `gn_alloc` 无零填充规定另开一口。 | §5.1/§5.2 vs Rust 抽象机（Miri）整值拷贝语义 |
| C2（High） | 默认闭包 API 防 ptr::read double-free | **基本闭环（按文档口径）**：with/with_mut 消除了隐式 Deref 路径；`ptr::read` 仍可在闭包内/as_ptr 下发生，但均需 unsafe，与「as_ptr() 为 unsafe 逃生口」声明一致。附注：`with_mut` + `mem::replace`/`mem::swap` 是安全路径（旧值由用户 drop 一次、对象持新值，无 double-free）；「已堵」措辞宜软化为「默认路径已堵，unsafe 逃生口保留」。**连带问题**：§4.2 Deref 未删（LW-1），且 Deref 与 with_mut 的别名组合构成 HR-1。 | §6.1/§6.3 |
| M1（Medium） | 户籍表保序 Vec，drop 顺序可预测 | **闭环**：Vec 保序；sweep 按分配序、destroy 按逆分配序，均可预测。实现注意：移除条目须 retain/分区压缩，禁用 swap_remove（MD-1）。 | §5.1/§5.4/§5.5 |
| M4（Medium） | Nest: Drop = destroy 防静默泄漏 | **引入新洞（CR-2）**：无幂等机制 → 显式 destroy + 自然 drop = double-free。 | §5.5/§6.1 |
| H3（High） | Handle 改 (addr, generation) | **单巢内闭环，跨巢未闭环（HR-3）**：校验清单漏 nest_id；generation 归零 + 地址复用 → 跨巢类型混淆。 | §5.6 |
| H1（High） | gn_alloc_dtor 显式析构 | **闭环**（C 侧泄漏面）：C 侧 dtor 注册对称于 drop_fn。连带：C 侧零填充缺失（CR-1 支线）。 | §6.2 |
| H2（High） | 裸指针不保活 + gn_root_register | **闭环**（文档层面）：Rust 侧硬约束 + C 侧显式登记，语义清晰。 | §6.2/§9 R5 |
| M5（Medium） | 元数据全部进对象头 | **闭环**：户籍表只存定位索引，无重复。 | §5.1 |
| M2/M3（Medium） | 分代/小对象池（P2） | 属于路线图延期项，非正确性问题，不评估闭环。 | §8.3 |

---

## 6. 设计正确点（通过）

以下点经独立推导验证，未发现问题：

1. **drop_fn 注册机制本身正确**：分配时拥有 `T` 完整类型信息 → `drop_in_place::<T>` 存对象头，sweep/destroy 释放 String/Vec/Box 的全局堆资源（G8 闭环）；`T: Sized` 前提下调用时指针与类型匹配，类型擦除到 `unsafe fn(*mut u8)` 的存储/回调一致（64 位布局，见 LW-4）。
2. **H3 单巢内代际验证无复活路径**：import 校验「命中 payload 起始」若以**存活户籍表**为权威（sweep 即移除条目），则指向已回收地址的候选字/stale Handle 均因无表内命中而失败——无 ghost 边、无复活；地址复用 + generation 递增正确防 ABA（单巢内）。实现前提：表权威 + free 时递增 gen，须按 MD-1/H-5（audit-2）落地。
3. **保守扫描误标方向安全**：三重验证（区间/对齐/magic）只会**多保留**（泄漏不崩溃），与 §7 承诺一致；零填充同时降低误标率（0 不命中任何地址）。
4. **根集合精确、不扫栈**：`GC<T>` 注册制 + C 侧显式登记，无 Boehm 式假根噪音（§5.3）。
5. **M1 保序承诺**：sweep 分配序 / destroy 逆分配序，均可预测（§5.4/§5.5）。
6. **零填充对 fresh mmap 冗余但无害**：匿名 mmap 内核保证零页，`write_bytes(0)` 的必要性在 free-list 复用块（必须零填充），设计方向正确。
7. **`Option<*mut T>` niche（0 不匹配有效地址）**：与零填充自洽（§7）。
8. **单线程 STW 前提自洽**：mark 期间无用户代码运行，扫描读对象内存无并发别名；配合 HR-2 的 `&mut self` 签名后更强。
9. **Handle 的 `PhantomData<T>` + 裸指针字段 → Handle 天然 !Send/!Sync**，与 MVP 单线程模型一致，跨线程误用被类型系统拦截。
10. **`Nest: Drop = destroy` 的意图（防忘调 destroy 泄漏）正确**——问题只在幂等缺失（CR-2），方向本身值得保留。

---

## 7. 与 Rust 语义冲突点汇总

| 冲突点 | 表现 | 处置建议 |
| --- | --- | --- |
| 扫描读取可能被独占借用（`&mut T`）的内存 | 保守扫描按地址读对象内存，与 Rust「&mut = 排他」模型冲突 | STW + `&mut self` 签名（HR-2）+ 每对象借用标志（HR-1），把冲突从 UB 变成编译错误/panic |
| 整值拷贝传播未初始化 padding | `ptr::write` 行为与「零填充即确定 padding」的直觉冲突 | 逐字段初始化契约（CR-1） |
| Drop 在任意外部时刻运行且可 panic | Rust 约定「析构尽量不 panic」，此处 drop_fn 由 collect/destroy 外部驱动 | catch_unwind + abort 策略（HR-4） |
| drop_fn 期间禁止访问岛内对象 | 与 Rust「Drop 中可自由访问内存」的默认假设冲突 | 文档升级为硬约束 + 运行期守卫（HR-4） |
| `Nest::drop` 在 unwind 途中运行用户 drop_fn | 双 panic → abort | 同上；必要时 Drop 中捕获 panic 后吞掉或 abort |
| 值被当指针读（无类型边界） | 保守扫描的固有语义，依赖零填充 + 字段初始化契约 | CR-1 修复后成立；误标方向安全（§6 第 3 条） |

---

## 8. 残留风险（本审计未覆盖/无法验证）

1. **无实现代码**：纯文档审计；C1/CR-1 的抽象机判定需实现后以 Miri 实测确认（尤其 `ptr::write` padding 传播与字段级初始化修复）；HR-1 的别名面需 `-Zmiri` 或 loom 类验证。
2. **与兄弟审计交叉确认项**（不再重复展开）：mark 无置位/递归栈溢出（audit-2 M-1、audit-3 HI-5）；生命周期绑定/GC 逃逸宏（audit-2 H-1、audit-3 HI-1）；generation u32 回绕（audit-2 H-4）；payload 对齐与 `align_of::<T>` 冲突（audit-2 M-7）；未对齐指针漏扫（audit-2 M-6）；Handle 表死组件/C 侧无 import（audit-3 CR-1）。
3. **C 侧零填充**：`gn_alloc` 的 memset 语义属 C 实现细节，本报告只论证其必要性，头文件落地后需实测（与 audit-3 对齐）。
4. **多线程演化**：若未来做每线程独立 Nest + 跨线程 Handle，nest_id 校验与 Send/Sync 标记需重设计；当前 MVP 立场与之兼容但不覆盖。
5. **理论边界**：误标（泄漏）/漏标（UAF，用户责任）已由文档认账，本报告不重复评估。

---

## 9. 结论

按 Rust 侧内存安全口径：**必须先修**：CR-1（C1 修复机制重写为逐字段初始化 + C 侧 memset）、CR-2（destroy 幂等）；**建议随 v0.3 定案**：HR-1（别名借用标志）、HR-2（collect/destroy 取 &mut self）、HR-3（nest_id 校验）、HR-4（drop_fn panic/重入守卫）；**低成本加固**：MD-1（id 契约）、MD-2（destroy 后守卫）。

C1/C2/M1 三项指定核验中：**M1 闭环、C2 按文档口径闭环、C1 未闭环（CR-1）**；M4 修复引入 CR-2。文档 v0.2 声称「1 Critical + 2 High + 5 Medium 全部闭环」与 §10 表（4 个 High）已不自洽（audit-3 ME-1），本报告新增的 CR-1/CR-2/HR-1~4 建议并入 v0.3 审计记录。
