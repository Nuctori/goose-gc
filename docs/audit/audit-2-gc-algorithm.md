# GOOSE-PDR 对抗性审计报告（保守式 GC 算法与工程正确性）

- 审计对象：`C:/Users/Nuctori/goose/GOOSE-PDR.md`（v0.2）
- 审计范围：mark 正确性、代际验证、对象头 magic 验证、性能模型、sweep/destroy 顺序、错误回收与泄漏面
- 方法：独立推导 + 逐条对照文档原文（行号引用 § 小节与行号）
- 结论速览：**1 Critical / 5 High / 7 Medium / 7 Low**，另列「通过」设计点

---

## 1. Critical

| ID | 发现 | 影响场景 | 修复建议 |
| --- | --- | --- | --- |
| CR-1 | **`destroy()` 与 `Nest: Drop` 双重执行，幂等性未规定**。§5.5（L195）说 Drop 兜底「用户忘记 destroy 时 Drop 即执行 destroy」；§6.1（L260）的规范示例却显式调用 `nest.destroy()` 后让 nest 自然 drop。若 `destroy()` 与 `Drop` 都无条件执行销毁，则同一批对象被调两次 `drop_fn`（String/Vec 的全局堆缓冲 double-free）、堆被二次 `munmap`（第二次 munmap 时对象内存已失效，drop_fn 直接读已映射外内存 → SIGSEGV）。文档未规定任何「已销毁」标志或消费式 destroy。 | 文档示例即触发路径：任意「显式 destroy + 作用域结束」的用法 → 内存破坏。这是规范层面必然复现的 bug，不是边界情况。 | 规定 `destroy()` 幂等：内部 `destroyed: bool`（或 heap 置 null + 表清空），`Drop` 仅当未销毁时执行 destroy；`destroy()` 建议取 `&mut self` 并检查标志。文档明确「destroy 可安全调用一次，Drop 不重复执行」。 |
| | | | |

---

## 2. High

| ID | 发现 | 影响场景 | 修复建议 |
| --- | --- | --- | --- |
| H-1 | **`GC<'scope, T>` 生命周期绑定与 Root 注册脱节 → 活对象可被回收（UAF）**。§5.7 用 TLS ScopeStack 在 `GC::new` 时注册、scope guard drop 时注销；但 §6.1 的 API 是 `nest.alloc(...)` 直接返回 `GC<'scope, T>`。若 `'scope` 绑在 `&self`（nest 共享借用）而非 scope guard 的排他借用上，则：`let g = nest_scope!(nest, { ...; p })` 这类把 GC 带出宏的写法可编译（共享借用不冲突），而 TLS 栈已弹栈 → g 的 Root 已注销，但 g 仍可 Deref → 下一次 `collect()` 回收仍被引用的对象 → UAF。同理：`alloc` 在无活动 scope 处调用（TLS 栈为空）时 GC 注册到无处 → 永不成为 Root。§6.3 声称「GC<T> 逃逸出 nest_scope! 是编译错误」，但该保证依赖 `enter()` 取 `&mut nest` 且 alloc 挂在 guard 上——PDR 未给出签名，安全不成立。 | 任何「GC 逃逸宏 / alloc 于 scope 外」的合法编译路径 → 活对象被回收 → 悬垂解引用。根完备性在此断裂。 | 把 `'scope` 绑定到 `nest.enter()` 返回的 guard 的排他借用（`scope.alloc(...)`，`enter(&mut self)`），或让 Root 注册/注销跟随 GC 自身生存期（构造注册、Drop 注销，与 scope 栈无关），二选一并在签名层面锁定；`alloc` 在无活动 scope 时编译期拒绝（借用规则天然保证）或 panic。 |
| H-2 | **Handle 存活语义自相矛盾（强引用 vs 弱引用未定）**。§5.3（L165）把「Handle 导入」列为 Root 集合成员；§5.6（L206）与 §6.1（L255-260）的语义却是弱引用（Handle 不增引用计数、collect 后 with 应返回 None）。若按 §5.3 把 Handle 表整体当 Root：任何 export 过的对象永不被回收 → `collect()` 对导出数据完全失效 → 长期泄漏（与 G8「保守 GC 无泄漏」冲突）。若按弱引用：外部持 Handle 期间一次 `collect()` 即静默回收目标，`with()` 返回 None——§6.1 注释「Handle 保持存活」会误导用户以为目标被保活。 | 两种实现方向后果截然不同（泄漏 vs 静默数据丢失），且都无错误信号。游戏/解析器在 scope 外持 Handle 跨 collect 使用是文档示例的常规流程。 | 明确选择并文档化：(a) 弱引用 + 代际验证（推荐，与 §5.6 一致），`with()` 期间临时 pin 为 Root（见 M-4），并在 API 文档显著标注「Handle 不保活，collect 后可能失效」；(b) 若需强引用，则 Handle 表按 Root 扫描并接受泄漏语义。§5.3 的「Handle 导入」措辞必须与最终选择对齐。 |
| H-3 | **`import()` 校验清单漏掉 `nest_id` 检查**。Handle 结构体有 `nest_id: u64`（L200），但 §5.6（L205）的校验只列 (a) 地址区间+payload 起始+magic、(b) generation。两个 Nest 先后映射到同一地址区间（先 destroy 后重建，mmap 常见复用同一基址）时：巢 A 的旧 Handle(addr=X, gen=1) 用在巢 B 的 `with()` 上，(a)(b) 全部通过（B 在 X 处首个对象 gen 恰为 1）→ 对 B 的对象按 Handle<T> 的 T 类型解引用 → 类型混淆/UB。 | 跨巢 Handle 误用 + 地址区间复用 + generation 巧合，三重条件在「destroy 后立刻重建同类 Nest」流程中现实可达。 | 校验清单加第 (0) 条：`handle.nest_id == self.nest_id`，不匹配返回 None。成本 O(1)，纯正确性收益。 |
| H-4 | **generation 为 u32，回绕后 ABA 复现 → 旧 Handle 命中新对象（类型混淆/UAF）**。§5.6：防 ABA 靠「地址复用递增 generation」。u32 计数在**同一地址**被复用 2³² 次后回绕：任一存活足够久的旧 Handle 会在计数回到其 gen 值时通过校验，指向全新对象（可能不同类型）→ 按 T 解引用 → UB。热地址槽（如子弹/粒子常驻的固定 slot）+ 高频 alloc 下现实可达：小 arena 每槽 2³² 次复用 ÷ 1M alloc/s ≈ 71 分钟即回绕一轮。 | 长运行进程（服务器/长时间游戏会话）+ 小堆热槽 + 被长期持有的 Handle → 代际防线整体失效。 | generation 改 u64（头 +4B）；或槽位计数回绕时永久退休该地址（不再复用）；或 free-list 记录并拒绝超过 2³²-1 的复用。文档注明计数溢出策略。 |
| H-5 | **sweep 后户籍表条目去留未规定；「重置 mark 位」（L182）暗示条目保留 → 已回收地址可通过 import 校验 → UAF**。若被回收对象仍留在 `objects` 表且其头部 magic/generation 未变（gen 只在**复用**时递增，L185），则：mark 的校验 3「命中某对象 payload 起始」会把指向死区的候选当合法边（ghost 边，递归扫描已释放内存）；更严重的是 stale Handle 的 import 校验 (a)(b) 全部通过 → `with()` 解引用**已释放**的对象内存 → UAF。这正是代际机制本要防的场景，但「free 时不递增、表不清除」使防线形同虚设。 | 任何「export → 对象被 sweep → 地址未复用前 import」的路径 → 解引用已释放内存；且每次 mark 都产生扫死区开销。 | 明确规定：sweep 时从户籍表**移除**被回收条目（或 free 时即递增该地址 gen 且 import 只对表内存活条目校验）；import 校验 (a) 的「命中」必须限定为存活对象 payload 起始。mark 校验同样只查存活表。 |
| | | | |

---

## 3. Medium

| ID | 发现 | 影响场景 | 修复建议 |
| --- | --- | --- | --- |
| M-1 | **mark 伪代码无「已标记」检查（L167-173：验证通过 → 递归 Mark）**。G6 声称「循环引用无害」，但按伪代码，A→B→A 的环会无限递归 → 栈溢出崩溃；即便加 visited，深链（如 10 万节点链表）递归深度 = 链长 → 栈溢出。 | 任何环（G6 的目标场景）或深对象图 → mark 阶段崩溃（STW 中直接挂）。 | 伪代码补「先置 mark 位、已置位跳过」；实现用显式工作栈/迭代 mark，避免递归深度随图深增长。 |
| M-2 | **payload 读取越界未界定**。扫描按 8 字节字读取 payload（L169），但 T 的 size 未必是 8 的倍数：末对象读 `roundup(size,8)` 可能越过 mmap 堆末端 → SIGSEGV（STW 中崩溃）；中间对象越界读到下一对象头部时，头部字（如 size(u32)+mark(u8)+padding 拼成的 64 位值，32 位平台或低地址映射下可能恰为堆内地址）会被当作候选字 → 低概率 ghost 边。 | 末尾小对象（size 非 8 倍数）+ 堆末端对齐不佳 → 崩溃；低地址映射平台 → 偶发误标。 | 扫描上界 clamp 到 `min(payload+roundup(size,8), heap_end)`；明确允许读入相邻块（已分配内存）但要求候选校验查表兜底。 |
| M-3 | **payload-start 校验的数据结构未指定（§5.1 `objects: Vec<ObjectMeta>`）**。逐候选字校验 3 若用 Vec 二分 → 每次校验 O(log N)：100MB 存活 = 1250 万字 × log₂(10⁵)≈17 次比较 ≈ 数亿次操作 → mark 停顿秒级，与文档「阶段小堆可接受」矛盾。 | 中等规模堆即出现数秒 STW；性能模型（§9 R4）失真。 | 维护 payload 起始 bitmap（每 16B 1 bit）或 HashSet，校验 O(1)：mark 每字成本压到 ~1-2ns。 |
| M-4 | **`with()`/`with_mut()` 无别名保护、无 pin，且闭包内可重入 `collect()`**。同一对象可同时经 GC 路径（`p.with_mut`）与 Handle 路径（`nest.with(h)`）访问 → `&mut` 与 `&` 别名 → Rust UB；`with_mut` 闭包内调用 `collect()`（外部驱动约束靠自觉）→ 对象在可变借用中被回收 → UAF。 | 用户按文档示例组合使用双路径即可能踩中；重入 collect 无编译期拦截。 | `with`/`with_mut` 期间将该对象临时登记为 Root（pin），并加每对象借用标志（borrow state）拒绝并发/重入访问（RefCell 式 panic）；文档禁止闭包内 collect。 |
| M-5 | **sweep 正向 drop 与 destroy 逆序 drop 的 rationale 不一致**。§5.5 逆序理由是「后分配的先销毁，贴近依赖直觉」；§5.4 sweep 却按分配序（正向）。相互成环的两个不可达对象 A(早)→B(晚)、B→A：sweep 先 drop A，B 的 drop_fn 访问 A 时已释放。「drop_fn 不得解引用岛内指针」是承重墙（§5.5 L191-193），C 侧无编译期保障，最容易违反。 | 违反约束的 drop_fn（尤其 C 侧手写 dtor）→ 悬垂访问；行为在 sweep 与 destroy 下不一致，调试困难。 | 统一 drop 顺序（sweep 也改逆分配序，与 destroy 一致）；约束升级为「drop_fn 不得访问任何岛内对象」，并在 C 头文件注释中重复强调。 |
| M-6 | **mark 只读 8 字节对齐的字（L169）→ 未对齐存储的指针不可见 → 漏边 → 提前回收 → UAF**。C 侧 packed struct、memcpy 缓冲、`#[repr(packed)]`、4 字节对齐容器里存放的岛内指针会横跨两次读取之间，扫描不到。Boehm 的做法是按最小指针对齐逐字扫描 + 对候选**值**做对齐过滤；GOOSE 只扫 8 字节字。 | C 侧（G1 明确支持 C）解析器/游戏数据中的打包结构 → 指向对象的指针被漏扫 → 对象提前 sweep → 后续解引用 UAF。 | 文档硬性规定「岛内指针必须以 8 字节对齐偏移存储」（Rust 侧编译器天然保证，C 侧标注）；或扫描粒度降到 4 字节并对候选值做 16 对齐过滤（性能代价约 2×，换取 C 侧安全）。 |
| M-7 | **payload 对齐与 `T::align` 冲突**。头部 `MAGIC(8)+drop_fn(8)+size(4)+mark(1)+generation(4)` = 25B，按 8B 对齐补到 32B（L147）→ payload 32 对齐。`#[repr(align(64))]` 或 SIMD 类型（align 32/64）会落到 32 对齐而非其要求对齐 → 错位访问 = Rust UB。校验 3 的「16 字节对齐」作为过滤条件与真实对齐（≥32）不一致但可接受，问题在分配端。 | 使用高对齐类型的对象 → 未定义行为（可能静默错位读写）。 | alloc 按 `max(16, align_of::<T>())` 放置 payload（头部后加填充）；校验过滤用最小对齐 16 即可。 |
| | | | |

---

## 4. Low

| ID | 发现 | 影响场景 | 修复建议 |
| --- | --- | --- | --- |
| L-1 | **magic 常量未指定；「误标概率压到工程可忽略」（L153/L302）仅 64 位成立**。magic 无法区分「整数恰好等于某存活对象 payload 起始」与「真指针」——该误标方向安全（多保留）；32 位平台每轮误标期望 ≈ 对象数 × 候选字数 × 2⁻³²（10⁵ 对象 × 10⁶ 字 ≈ 2.3%/轮），不可忽略。 | 32 位目标上误标导致的对象滞留不可忽略。 | 文档明确 64 位 only（或接受 32 位误标率）；magic 选固定高熵常量（高位为 1，如 0xGOOSE 风格），避免与堆地址空间重叠。 |
| L-2 | **复用块零填充会抹掉旧 generation，且 gen 递增时机（free 时 vs alloc 时）未规定**。§5.2 C1 要求 alloc 全块清零；若新 gen = old+1 需在清零前读到旧值。 | 实现歧义：清零后从哪读旧 gen；free 时递增与「地址复用递增」措辞（L185）不一致。 | 规定 gen 在 free 时递增并随 free-list 条目保存（或 alloc 时先读头再清零）；与 H-5 的存活表过滤联动。 |
| L-3 | **destroy 后 Handle 失效未文档化；MSVC 无 `__attribute__((cleanup))`**。§5.3（L176）C 侧自动注销依赖 GCC/Clang 扩展；Windows/MSVC 下 `gn_root_register` 无自动注销 → Root 泄漏（对象滞留，泄漏而非崩溃）。 | Windows C 侧长运行进程 Root 集合持续增长；destroy 后误用 Handle 无错误提示。 | 文档化 destroy 使全部 Handle 失效（with 返回 None 或 UB 由调用方负责）；C 侧提供显式 `gn_root_unregister` 并要求配对使用（MSVC 路径）。 |
| L-4 | **size 字段 u32 → 单对象上限 4GB；Nest 堆总大小策略未规定**。 | 超大对象（>4GB）分配失败或截断；堆尺寸无约束。 | 文档注明对象/堆上限；MVP 阶段可接受，P1 明确 mmap 区域大小参数语义。 |
| L-5 | **drop_fn 在 sweep/destroy 中 panic → 半清状态**。部分对象已 drop、表/堆状态不一致；用户随后再 collect/destroy → 重复 drop → double-free。 | 用户 drop_fn panic（Rust 侧常见）→ 级联内存破坏。 | sweep/destroy 期间 panic 统一 abort（`catch_unwind` + abort），或标记 poisoned 拒绝后续操作。 |
| L-6 | **sweep 从 Vec 移除条目须保序**（M1 依赖分配序）；`swap_remove` 破坏顺序，`remove` O(n) 逐条。 | 实现细节踩坑：顺序被破坏则 drop 顺序承诺失效。 | 用 retain/分区分段压缩保持相对序（整体 O(n)）。 |
| L-7 | **`GC<T>` Copy/Clone 语义与多巢 ScopeStack 归属未规定**。GC 每实例注册 vs 单实例注册；嵌套两个 Nest 的 scope 时 GC 注册到哪个 scope（TLS 栈需记录所属 nest）。 | 复制语义导致 Root 重复注册/注销错配；多巢嵌套误注册。 | 规定 GC 非 Copy（移动语义，单次注册）；ScopeStack 条目绑定 nest_id，GC::new 校验当前 scope 归属。 |
| | | | |

---

## 5. 设计正确点（通过）

以下点经独立推导验证，未发现问题：

1. **alloc 全块零填充（C1）**：先 `write_bytes(0)` 再写 T，padding 确定化，保守扫描读取全部为已初始化内存——消除了 Rust UB 面，方向正确（§5.2）。
2. **三重验证的误标方向安全**：候选字通过「堆区间 / 16 对齐 / payload 起始+magic」只会**多保留**（泄漏不崩溃），漏标被限定在文档化场景（内部指针、隐藏指针、未对齐存储——见 M-6/L-1）。这是保守 GC 的正确取舍。
3. **drop_fn 注册机制**：分配时拥有类型信息 → `drop_in_place::<T>`，sweep/destroy 释放 String/Vec/Box 的全局堆资源（G8 闭环）；C 侧 `gn_alloc_dtor` 对称设计（§5.4/§6.2）。
4. **循环引用整体可达性**：mark 从根集做整体可达性标记，环不可达整体回收、可达整体保留——在 M-1 的置位前提下成立（G6）。
5. **不扫栈 + 精确根**：Rust 侧 `GC<T>` 注册制、C 侧显式 `gn_root_register`，避免 Boehm 式全栈扫描的假根噪音（§5.3）。
6. **保序户籍表**：Vec 保序 → drop 顺序确定可预测（M1 闭环，§5.1）。
7. **destroy 逆分配序 + munmap + Drop 兜底**：顺序设计合理，在 CR-1 幂等化后成立（§5.5）。
8. **Handle 类型化 + (addr, generation) 思路**：与地址定位的保守 GC 自洽（H3 闭环）；不增引用计数与弱引用语义一致（在 H-2 定案后）（§5.6）。
9. **无写屏障/读屏障、无 compaction**：与保守路线一致，避免精确 GC 的屏障成本；P2 分代/半空间作为缓解路径合理（§8.3）。
10. **`Option<*mut T>` niche 表示**：0 不匹配任何有效堆地址，正确（§7）。
11. **`leak_report()` 误标观测**：把理论误标变为开发期可观测指标，良好实践（§7/§8.2）。
12. **对象头承载全部元数据、户籍表只存定位索引（M5 闭环）**：消除元数据重复，地址定位自洽（§5.1/§5.2）。

---

## 6. 性能模型核验

- **mark 成本修正**：文档 §9 R4 写「O(堆字节数)」，实际 mark = O(可达字节数)（只扫被标记对象），sweep = O(户籍表大小)。措辞应修正。
- **量化**（bitmap 校验落地后）：存活 100MB → 1250 万字 × ~1.5ns/字 ≈ 20-40ms STW；60fps 下 1.5-3 帧尖峰。若校验退化为 O(log N) 查表（M-3），量级升至秒级。
- **无分代**：长存活对象每轮全量重扫；对「阶段性任务堆」可接受，但对频繁 collect 的长期场景（如游戏常驻场景）是主要瓶颈——P2 分代方向正确，建议补充半空间复制与「可达字节数」预算化的停顿目标（如 2ms/帧）。
- **零填充成本**：alloc O(size)，大对象热路径有开销，MVP 可接受。
- **free-list 化后失去 bump 语义**：分配变 O(空闲表查找)，碎片化随收集轮次增长——P1 可考虑「bump + 整块回收」或空闲表按地址排序合并。

---

## 7. 结论

- **必须先修**：CR-1（destroy 幂等）、H-5（存活表语义，否则代际防线失效）、H-1（生命周期绑定）。
- **定案后即闭环**：H-2（Handle 强弱语义）、H-3（nest_id 校验）。
- **低成本加固**：H-4（u64 generation）、M-1/M-2/M-3（mark 终止性、边界、查表结构）。
- 文档 v0.2 已闭环自身审计（§10 的 C1/H1-H3/M1-M5），本审计发现的 CR-1/H-1 至 H-5/M-1 至 M-7 属**新增**发现，建议并入 v0.3 审计记录。
