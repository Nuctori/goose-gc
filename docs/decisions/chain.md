# Decision Chain

<!--
  结对决策审计（pi-pair）的决策链。只追加，不修改旧条目。
  捕获：审计者从对话日志提取主 agent 的决策自动入链；主 agent 也可用 decision_add 主动记录。
  修订旧决策 = 新条目声明 Supersedes: D-00X。
-->

## D-001: 保守扫描方案（不写屏障边表） [Accepted]
- Context: 扫描器需要判断哪些块被修改；写屏障边表方案需为每次写入记录边表条目，保守扫描方案则重新扫描验证
- Decision: 采用保守扫描，不引入写屏障边表
- Rationale: 写屏障边表复杂度高且容易漏同步；保守扫描在正确性上更稳
- Alternatives: 写屏障边表（否决：复杂度高、同步易漏）
- Confidence: high
- Date: 2026-08-08T17:15:52.780Z

## D-002: 命名体系 Island 改为 Nest（GOOSE 双语义） [Accepted]
- Context: 模块命名原为 Island，需承载 GOOSE 的双重语义（既是隔离单元又是嵌套结构）
- Decision: 改名为 Nest，保留约定俗成的既有命名
- Rationale: Nest 同时表达'嵌套'和'隔离巢'，贴合 GOOSE 语义
- Confidence: medium
- Date: 2026-08-08T17:16:00.492Z

## D-003: D1：alloc 挂 scope guard（排他借用保 G4） [Accepted]
- Context: 需要保证安全不变量 G4（分配的资源生命周期受作用域约束）
- Decision: alloc 挂 scope guard，资源释放绑定作用域，实现排他借用
- Rationale: scope guard 保证作用域结束必然释放，排他借用保证无别名访问
- Confidence: high
- Date: 2026-08-08T17:16:08.120Z

## D-004: D2：Handle 弱引用（不保活） [Accepted]
- Context: 句柄若强引用会阻止资源回收，导致生命周期延长
- Decision: Handle 用弱引用，不保活底层资源
- Rationale: 弱引用避免句柄泄漏导致资源无法回收
- Confidence: high
- Date: 2026-08-08T17:16:16.917Z

## D-005: D3：C 侧补 gn_import [Accepted]
- Context: C 侧缺少导入符号，导致 FFI 边界符号不完整
- Decision: C 侧补 gn_import 符号
- Rationale: 补齐 FFI 边界，保证跨语言调用完整
- Confidence: medium
- Date: 2026-08-08T17:16:28.968Z

## D-006: CR-A 修复取舍：header_off 按 max(16, t_align) [Accepted]
- Context: CR-A 需要对齐 header 偏移，扫描可见性与 header 位置存在权衡
- Decision: header_off 取 max(16, t_align)，牺牲 header 位置换取扫描可见性
- Rationale: 16 字节是保守下界，t_align 保证类型对齐，两者取大兼顾
- Confidence: high
- Date: 2026-08-08T17:16:38.075Z

## D-007: 字节级初始化约束（Option<*mut T> niche 移除的现实妥协） [Accepted]
- Context: Option<*mut T> 依赖 niche 优化但某些场景被移除，需字节级初始化保证
- Decision: 接受字节级初始化约束，不依赖 niche 优化
- Rationale: 编译器版本/场景下 niche 不可靠，字节级初始化是现实妥协
- Confidence: medium
- Date: 2026-08-08T17:16:48.554Z

## D-008: Miri 用 Tree Borrows（Stacked Borrows 误报的取舍） [Accepted]
- Context: Miri 默认 Stacked Borrows 对某些合法模式误报
- Decision: Miri 改用 Tree Borrows 检查
- Rationale: Tree Borrows 误报更少，适合本项目别名模式
- Confidence: medium
- Date: 2026-08-08T17:17:01.052Z

## D-009: P1 重构：mmap 专用堆 + free-list + generation [Accepted]
- Context: MVP 用零依赖 arena 堆实现以便编译；用户"全部去做"要求 P1 全量实施（convlog）；ffi.rs 提供匿名 mmap（Unix）/ VirtualAlloc（Windows）页对齐零初始化平台层（已核实 ffi.rs:1,10,23）
- Decision: P1 用 mmap/VirtualAlloc 专用堆 + free-list（first-fit + 切分）+ generation 递增替代 arena；新增 alloc_with 逐字段初始化；enter(&self) 支持嵌套 scope
- Rationale: 页对齐零初始化满足 C1 零填充前提；free-list 复用 + gen 递增使旧 Handle 自动失效；保持零外部依赖
- Alternatives: 保持 arena bump 分配（否决：无法复用已回收块、Handle 失效依赖弱）
- Confidence: high
- Date: 2026-08-09T09:20:00.000Z

## D-010: Lua runtime 思路采纳范围（P1 不推倒，P2 借鉴每类型 trace） [Accepted]
- Context: 用户问"用 lua runtime 的思路做？"（convlog）；主 agent 对照发现 P1 重构后的对象管理骨架（对象头/保序户籍表/mark-sweep/分配器/finalizer 队列）与 Lua runtime 天然同构
- Decision: P1 不推倒重构；Lua 的根本差异（每类型 trace 函数 = 精确 GC）留到 P2 混合精确路径借鉴
- Rationale: 零侵入（G3）是立身之本，保守扫描保留；P1 与 Lua 骨架同构无需推翻
- Alternatives: 全面转向 Lua 式精确 GC（否决：违背零侵入承诺）
- Confidence: high
- Date: 2026-08-09T09:20:30.000Z

## D-011: C dtor 双 ABI：Header 加 DropKind 枚举 [Accepted]
- Context: C dtor 是 extern "C" ABI，与 Rust drop_fn 签名不同；统一对象头需承载两种析构 ABI（已核实 header.rs 含 DropKind 枚举 3 处）
- Decision: Header 增加 DropKind 枚举（Rust drop_fn / C dtor 双 ABI 分派）；Option<DropKind> 无 niche 使 Header 实测 40B，代码统一用 Header::SIZE 常量
- Rationale: 一个对象头承载两种析构语义，FFI 边界完整；常量引用避免硬编码漂移（header_off 公式曾硬编码 32 导致 CR-A）
- Confidence: high
- Date: 2026-08-09T09:21:00.000Z

## D-012: root pin 独立集合（与 scope 注册分离） [Accepted]
- Context: pin_id（外部 Root）与 scope 注册共用 roots 集合，gn_scope_exit 把 root pin 也注销（bug）；已核实 nest.rs:61 现有独立 `pins: HashMap<u64, usize>` 引用计数集合
- Decision: root pin 用独立 pins 集合（引用计数），与 scope roots 分离；with() 临时 pin 到 pins
- Rationale: 外部 pin 生命周期不随 scope 退出而注销；计数支持多次 pin/with 嵌套
- Confidence: high
- Date: 2026-08-09T09:21:30.000Z

## D-013: CR-2 修复取舍：alloc_with 逐字段 + alloc(val) 文档化 carve-out [Accepted]
- Context: Miri 实证 alloc(val) 整值拷贝传播未初始化 padding → 保守扫描读未初始化内存（UB）；Rust 1.9x 起 Option<*mut T> 无 niche（16B）写 None 留抽象机空洞；已核实 nest.rs:184、scope.rs:32 有 alloc_with
- Decision: 逐字段初始化走 alloc_with（新 API，被扫描类型须字节级初始化）；alloc(val) 保留但文档化 carve-out
- Rationale: 保留便利 API 同时提供正确路径；文档约束让用户选择
- Alternatives: 移除 alloc(val)（否决：破坏 API 便利性）
- Confidence: high
- Date: 2026-08-09T09:22:00.000Z

## D-014: C 侧生命周期守卫：全局注册表 + 句柄壳（MD-2） [Accepted]
- Context: 审计 MD-2：gn_scope_exit/gn_alloc 在 gn_nest_destroy 后调用 → 悬垂 UAF；Miri 泄漏检测否决"destroy 后 leak Nest 本体"方案；已核实 c_api.rs:42 有 `NESTS: LazyLock<Mutex<HashMap<u64, NestPtr>>>`
- Decision: 全局注册表 NESTS + 句柄壳 gn_nest_t{id, inner}：destroy 后 scope 操作安全返回、无泄漏
- Rationale: 注册表避免悬垂 shell；Miri 泄漏检测通过；destroy 后操作 fail-closed
- Alternatives: destroy 后 leak Nest 本体（否决：Miri 泄漏检测失败）
- Confidence: high
- Date: 2026-08-09T09:22:30.000Z

## D-015: crates.io 包名 goose → goose-gc [Accepted]
- Context: 审计 C1：crates.io 包名 goose 已被占用（v0.18.1 load-testing framework）；cargo publish 必被拒；已核实 Cargo.toml `name = "goose-gc"`、`[lib] name = "goose"`
- Decision: 包名改 goose-gc；[lib] name 保持 goose（use 路径与 cdylib 名不变）
- Rationale: 满足发布唯一性同时保持 Rust 侧 crate 名 API 不变
- Confidence: high
- Date: 2026-08-09T09:23:00.000Z

## D-016: 发布到 GitHub + 三平台 CI 矩阵 [Accepted]
- Context: 用户要求"充分的使用 githubci 测试，发布到 github"（convlog）；仓库 Nuctori/goose-gc（private）；审计预测 CI 首跑必失败（fmt 未过 + dtolnay 默认工具链漂移为 nightly）
- Decision: GitHub 发布 + CI 矩阵（ubuntu test/clippy/C 集成、Miri 独立 job 用 Tree Borrows、Windows MSVC+msys2 gcc/dlltool）；修复默认工具链漂移
- Rationale: 发布前 CI 全绿是质量门禁；Miri 独立 job 避免工具链漂移
- Confidence: high
- Date: 2026-08-09T09:23:30.000Z

## D-017: P2 混合精确路径（goose-derive + Trace + alloc_traced） [Accepted]
- Context: 用户"继续P2"（convlog）；保守扫描对 align<16 类型 payload 有固有限制（CR-A 根因）；对话定 Lua 思路借鉴点 = 每类型 trace 函数（D-010）；已核实 trace.rs、derive crate（workspace members 含 "derive"）、nest.rs:202/scope.rs:42 有 alloc_traced
- Decision: 新增 goose-derive proc-macro + Trace trait + GcVisitor + alloc_traced（opt-in）与保守扫描共存；mark 分派：trace_fn 存在 → 精确字段遍历，否则保守逐字扫描
- Rationale: 精确路径 opt-in 不破坏零侵入；derive 支持 Gc/Option<Gc>/Vec<Gc>/裸指针字段
- Confidence: high
- Date: 2026-08-09T09:24:00.000Z

## D-018: 完成前审计阶段：before_agent_start 注入非用户阶段提醒 [Accepted]
- Context: 用户要求"不要模拟用户信息，必须是明确的阶段注入信息"（convlog）；pi 的 before_agent_start 支持 customType 注入；已核实 decision-chain.ts:704 有 `customType: "pi-pair:audit-phase"`
- Decision: 完成前审计阶段用 before_agent_start 注入 customType:"pi-pair:audit-phase" 持久消息（非用户消息，display 可见），检测 needsSignoff 触发
- Rationale: 不冒充用户；下一轮开始前补上一轮未签名的账
- Alternatives: 模拟用户消息注入（否决：用户明确反对）
- Confidence: medium（print 模式注入行为未文档化，交互模式待实测）
- Date: 2026-08-09T09:24:30.000Z

## D-019: 审计优先级低于用户请求（提醒非门禁） [Accepted]
- Context: 用户两次强调"优先级肯定不如用户"、"相当于提醒，但信息优先级不是用户"（convlog）；v1.2.0 初版写"审计阶段 > 用户请求"
- Decision: 推翻初版设计：用户请求始终优先，审计是提醒不是门禁，来不及可后续轮次补审；同步修改 SKILL.md/agent/CHANGELOG 4 处措辞（已核实 SKILL.md:46-53 措辞）
- Rationale: 结对编程本质（Mentor 不打断 driver）；审计结论在请求处理过程中/后纳入
- Alternatives: 保持门禁式拦截（否决：用户明确反对）
- Supersedes: v1.2.0「审计阶段 > 用户请求」设计
- Confidence: high
- Date: 2026-08-09T09:25:00.000Z

## D-020: 会话边界重置（session_start resetForSessionStart） [Accepted]
- Context: 用户反馈"为什么在新一轮的会话会受到之前的影响？一开始就提醒了需要审计"；根因：state.json/convlog 按 cwd 持久共享，旧会话未签名状态污染新会话；已核实 decision-chain.ts:417-419 session_start 调用 resetForSessionStart
- Decision: session_start 调用 resetForSessionStart：清待签名状态、保留决策链审计进度
- Rationale: 隔离会话污染；决策链跨会话延续不受影响
- Confidence: high
- Date: 2026-08-09T09:25:30.000Z

## D-021: 三层触发 L0/L1/L2 + L2 交付审查 fanout [Accepted]
- Context: 用户要求"subagent 交叉审计最正确的方案"（convlog）；核心矛盾：独立性 vs 上下文、频率 vs 成本；RPC 只支持单个 spawn；已核实 decision-chain.ts:340/377/668 有 L2 fanout 实现
- Decision: 单一审计角色 + 三层触发：L0 捕获（增量阈值自动唤起）/ L1 签名提醒（未签名工作）/ L2 交付审查（用户交付信号 → 并行 fanout 3 个 fresh reviewer，多次 spawn 实现）
- Rationale: fresh context + 确定性记录（convlog/决策链）保证独立性；成本随风险递增
- Confidence: high
- Date: 2026-08-09T09:26:00.000Z

## D-022: decision_signoff 签名工具（M1 闭环） [Accepted]
- Context: 交叉审计 M1：recordSignature 死代码、签名无闭环（审计者手写 state.json 会整体覆盖）；已核实 decision-chain.ts:530-532 有 decision_signoff 工具注册
- Decision: 新增 decision_signoff 工具（status=passed/blocked + blockers），替代手写 state.json 收尾签名
- Rationale: 签名走工具避免整体覆盖；字段级更新保状态安全
- Confidence: high
- Date: 2026-08-09T09:26:30.000Z

## D-023: 移除 before_agent_start 审计注入 [Accepted]
- Context: 用户要求审计提示"不影响新一轮对话"（convlog："移除 before_agent_start 注入"）；pi 扩展注入持久消息可能冒充用户/干扰下一轮；已核实 decision-chain.ts 现无 before_agent_start / turn_start 处理器（仅 session_start/agent_end/agent_settled/message_end）
- Decision: 移除 before_agent_start 注入，审计触发改为预启动（agent_settled 锁兜底）+ agent_end 签名检查
- Rationale: 审计不干扰新一轮对话；下一轮开始前补账改为事件驱动（agent_end 签名门）
- Alternatives: 保留 before_agent_start 注入（否决：用户明确要求不影响新一轮）
- Supersedes: D-018 的 before_agent_start 阶段注入机制（保留自定义类型注入思路，时机迁移）
- Confidence: high
- Date: 2026-08-09T09:27:00.000Z

## D-024: agent_end 签名门（签名是结束的硬前提；未就绪经主 agent，客观原因算了） [Accepted]
- Context: 用户两次强调（convlog）"agent_end 必须签名，不然不允许结束" + "如果没签名就经过主 agent，如果客观原因没法审计就算了"
- Decision: agent_end 检查签名：预启动审计就绪（signatureConvLine 覆盖到当前行）→ 自动签 passed；未就绪 → 不阻塞不补签（经主 agent、客观原因算了）
- Rationale: 签名是结束的硬前提保证产物过审；客观原因豁免避免无限卡死（用户明确允许）
- Confidence: high
- Date: 2026-08-09T09:27:30.000Z

## D-025: v1.4.0 产物交叉审计：审计时机迁到 agent_end 阻塞等待真实本轮产物 [Accepted]
- Context: 架构正确性评审发现 3 真问题（convlog）：①预启动太早（turn_start 时本轮产物不存在，审旧数据时序错位）②签名可能假阳性（只查行号不保证审过本轮 diff）③自捕获自审独立性悖论；用户决议（convlog）"可以允许阻塞，一切操作是为了降低阻塞时间资源开销，同时产物必须交叉审计"；Pi awaits extension handlers（阻塞前提）；已核实 decision-chain.ts:644 agent_end async handler、:228 waitForAuditCompletion（轮询 signatureConvLine≥targetLines，:245 inFlight 释放兜底）
- Decision: agent_end spawn fresh 审计者 + 【阻塞等待】await waitForAuditCompletion（120s 超时 → 未过审标记 bocked，不无限阻塞）；审计聚焦本轮 git diff + 决策链增量
- Rationale: 审计者审真实本轮产物（不再是空 diff/旧 convlog）；签名 = 审计者显式结论（passed 推进签名行 / blocked 不推进），解决假阳性；阻塞被允许后独立性可达成
- Alternatives: 保持 turn_start 预启动（否决：审旧数据、签名空洞）；无限阻塞（否决：用户要求降时间开销、120s 上限）
- Supersedes: D-023 的"agent_settled 预启动 + agent_end 只查行号"结构（审计时机与签名语义升级到真实产物审计）
- Confidence: high
- Date: 2026-08-09T09:28:00.000Z

## D-026: 审计者每次 fresh spawn 复用（不采用 resume 伪常驻） [Accepted]
- Context: 用户问"审计都是复用同一个 pair 吗"（convlog）；主 agent 调研后确认：subagent 是 task-scoped（spawn→干活→结束），resume 是"复活"带旧上下文会随轮膨胀，违背上下文恒定小；已核实 decision-chain.ts:290/427/624/665 全部 `context: "fresh"`
- Decision: 每轮 spawn 全新 fresh-context 审计者（零跨轮记忆，靠 convlog/chain.md/git diff 重建目标感与历史），不采用 resume 复用
- Rationale: fresh 保证独立判断（全新视角）与上下文恒定小；跨轮连续记忆的缺失靠确定性的 convlog/chain.md 记录补偿
- Alternatives: resume 伪常驻（否决：上下文随轮膨胀、成本↑、可能被自身结论锚定）
- Confidence: high
- Date: 2026-08-09T09:28:30.000Z

## D-027: 常驻审计者（resume 伪常驻复用）[Accepted]
- Context: 用户坚持真结对需常驻——"我的想法是，每个会话都带个结对会话，所有需要结对工作的东西都由这个结对会话新增，包括提灯，交叉审计"、"session 会随轮膨胀可以接受，因为有缓存。价格反而比从头更便宜"（convlog）；主 agent 调研确认 pi 无"常驻独立会话"原语，但 resume 从持久化 session 重启、带宽历史；supervisor 裁决采纳 resume 伪常驻；已核实 decision-chain.ts:667-694 agent_end 用 state.auditorRunId 判断 resume（RPC "resume" 传增量 task）或首次 spawn，chain-store.ts:232-246/289 新增 auditorRunId 字段
- Decision: v1.5 起审计者 resume 伪常驻复用（首次 spawn 记 runId，后续轮 resume 同一 run 带宽 session 历史）；session 膨胀由 provider 前缀命中缓存吸收
- Rationale: resume 让审计者记得既往轮次目标/已审发现（真结对连续性）；前缀缓存使 session 膨胀成本递减，价格比 fresh 全量重发便宜
- Alternatives: 每次 fresh spawn（否决：每轮失忆、非结对、无跨轮连续性）；保持 D-026 原判
- Supersedes: D-026（审计者每轮 fresh spawn）
- Confidence: medium（缓存命中假设依赖历史逐字不变，未在真实 provider 实测成本曲线）
- Date: 2026-08-09T12:13:08.000Z

## D-028: cwd 解析修复：resolveProjectRoot 定位真实项目根 [Accepted]
- Context: 审计者连续上报 cwd 错位（会话在 C:\Users\Nuctori 启动但真实项目在 D:\goose，chain.md/state.json 写到错误位置）；supervisor 裁决维持单决策链但修 cwd 解析；已核实 chain-store.ts:52-61+ resolveProjectRoot 从 cwd 向上最多 5 层探测仓库根标记（Cargo.toml/package.json/go.mod/.git）退化 cwd，decision-chain.ts 全 handler 改用 resolveProjectRoot(ctx.cwd)
- Decision: 新增 resolveProjectRoot，所有 handler/decision_add/审计路径用解析后的真实项目根而非 ctx.cwd；保留审计任务内的路径检查兜底
- Rationale: 链与状态应落在真实项目根（保证跨会话一致性与决策链可发现）；"D:\goose\src → D:\goose"，无标记目录退化 cwd
- Alternatives: 依赖会话启动目录 ctx.cwd（否决：cwd 错位久已污染链位置）；按会话拆链
- Confidence: high
- Date: 2026-08-09T12:13:08.000Z

## D-029: 决策链默认私有化：chainPath 写 .pi/（PI_PAIR_CHAIN_PUBLIC 公开开关） [Accepted]
- Context: 用户问"目前的插件会给项目的目录写入额外文件吗"、"你觉得正确的做法是什么"（convlog）；主 agent 分析 A/B/C 三案后推荐 C；用户"好"采纳；已核实 chain-store.ts:35-42 chainPath 默认返回 `<cwd>/.pi/decision-auditor/chain.md`，仅 PI_PAIR_CHAIN_PUBLIC=1|true 才返回 docs/decisions/chain.md；git 提交 34d1edd（v1.6.0）
- Decision: 决策链默认写项目根 `.pi/decision-auditor/chain.md`（私有、gitignore 覆盖）；`PI_PAIR_CHAIN_PUBLIC=1` 时才写 `docs/decisions/chain.md`（团队可见，ADR 风格）；同步审计任务模板（用 chainPath(cwd) 而非硬编码 docs/decisions）、SKILL.md、README、CHANGELOG、agent 副本
- Rationale: 插件不应替项目做它没要求的文档决策（越权）；隐藏目录是插件私有区域，尊重项目归属；社区实践（.claude/.cursor 等均放隐藏目录）；保留公开模式供团队显式选用
- Alternatives: A 默认写 docs/（否决：默认污染项目 git、替用户做文档决策）；B 全隐藏（否决：丧失团队可读决策记录价值）
- Confidence: high（代码 + 18 单测 + tsc + CI 全绿均已核实）
- Date: 2026-08-09T12:50:00.000Z

## D-030: 版本重置 1.0.0 + npm 发布（首个正式发布，含双语 README） [Accepted]
- Context: 用户"我还没注册，引导我注册，readme需要中英文双语版本"、登录后"我登录了 重置1.0.0"（convlog，明确用户要求）；此前 supervisor 裁决版本重置 pending 等用户拍板——现已明确；已核实 package.json version=1.0.0、git tag v1.0.0 指向 HEAD(2e443d3，含全部 1.1-1.6 修复)、npm view pi-pair=1.0.0（发布成功）、CHANGELOG [1.0.0] 首个正式发布、README 中英双语
- Decision: 版本重置为 1.0.0 作为首个正式发布（删除 v1.5.0 tag，v1.0.0 tag 重打到最新 HEAD）；README 双语化（英文为主+中文注解）；npm publish pi-pair@1.0.0 成功
- Rationale: 首个正式发布从 1.0.0 起步符合社区语义（内部 1.1-1.6 为开发迭代，合并为 1.0.0）；tag 与版本号对齐保证 pi install git:...@v1.0.0 可用；双语 README 兼顾中文用户与国际社区
- Alternatives: 保持 1.5.0 直接发布（用户否决）
- Confidence: high（package.json/tag/npm registry 三处独立核实一致）
- Date: 2026-08-09T12:56:37.000Z

## D-031: 严格结束门禁 A2/B1/C1（阻塞等审计 + 当场修复循环 + 3 次降级放行 + 窗口内通信） [Accepted]
- Context: 用户指出真问题并拍板三机制（convlog 1410-1544 行）：①"审计完成前不能声明是完全完成"；②"主agent必须等待审计结论，如果审计有问题当然需要马上修，至少9成9没问题才能end"；③"结对工作不应该跨会话"；④最终选型"A2 B1 C1. end就是end. 下一轮会话有疑问反正还有上下文，ai会问"；已核实 pi-pair repo (C:\Users\Nuctori\pi-pair) commit 4d3805f (v1.0.2)：extensions/decision-chain.ts 新增 MAX_BLOCKED_STREAK=3、tryStopAuditor（rpc stop 超时容错）、handleBlocked（streak<3 → sendUserMessage(followUp) 当场修复轮；≥3 → recordSignature("passed-with-warning") + ctx.ui.notify）、agent_end 超时路径（tryStopAuditor + status:"timeout" + handleBlocked）；lib/chain-store.ts:216 签名状态含 passed-with-warning、:344-347 blockedStreak 递增/清零；agents/decision-auditor.md 新增窗口约束（结论即终/60s 放弃/窗口外禁止联系/修复轮先验证 blockers）；19/19 单测通过、tsc 0 错误、npm view pi-pair=1.0.2 latest、git tag v1.0.2
- Decision: 采纳 A2/B1/C1：B1 严格门禁（agent_end 阻塞等审计结论，passed 才 end；blocked → followUp 当场修复轮 → 再审计循环直到 passed）；A2 降级退出（连续 blocked 3 次 → passed-with-warning 放行 + notify，end 就是 end 不无限循环）；C1 窗口内通信（审计者只在 agent_end 阻塞窗口内 contact_supervisor，约 60s 未回复即放弃；超时后扩展 tryStopAuditor 终止 run 防窗口外唤起主 agent；跨会话疑问不残留机制，留给下一轮 AI 有上下文自己问）；审计任务/协议同步"本轮产物已完整直接给结论"与"修复轮先验证上轮 blockers"
- Rationale: 主 agent 回复生成于 agent_end 之前，不知审计结果却声称"完成"= 假声明（用户洞察）；根因已核实：contact_supervisor 是阻塞式双向通道会唤起主 agent + 审计者生命周期超出 agent_end 窗口（120s 超时后仍在后台跑）导致"审计线程忽然唤起主线程"。B1 把"完成"与"审计通过"绑定；A2 次数上限防死锁且行为可预期；C1 限制联系窗口 + 超时 stop 从机制上消除窗口外唤醒；修复轮先验证 blockers 保证修复真实性
- Alternatives: 缺口1：A1 挂起用户裁决（否决：需用户介入）、A3 时间上限（未选）；缺口2：A 补充审计结论 followUp 事后纠正（用户否决，要求先修再 end）、B2 窗口内交互（采纳为 C1 一部分）；缺口3：B UI 通知（否决：print 模式不可见）、C 每轮追加（否决：太吵成本高）
- Supersedes: D-025 超时处理条款（"超时仅标记 blocked 即返回" → 超时按 timeout 计并进入修复循环/降级）；D-024 的"客观原因算了"豁免由 A2 次数上限降级形式化替代（门禁从查签名升级为修复循环）。作用域注明：D-019（审计优先低于用户、提醒非门禁）约束会话中优先级不变，D-031 门禁只作用于 agent_end 结束时刻，二者不冲突
- Confidence: high（代码 + 19 单测 + tsc + npm 发布均独立核实；E2E 行为依赖 CI 报告未本地复核）
- Date: 2026-08-09T18:59:12.000Z

## D-032: 超时协商中止（steer 先协商，不直接 kill）[Accepted]
- Context: 用户要求「超时路径不是直接中止，而是主agent和subagent协商中止」「这样如果有blocker，也可以快速确认和修复」「通过协商，在审计正式结束前，提前获知问题」。D-031 的 v1.0.2 超时路径是 tryStopAuditor 直接 stop。已核实 pi-pair v1.0.3（commit 1f3ac34）：extensions/decision-chain.ts:276-297 negotiateStop——超时后先 steer 发协商消息（不立即 stop），给 30s 收尾窗口让审计者把已发现问题签成 blockers，窗口内无响应才兜底 stop；agent_end 超时分支（:852-853）调 negotiateStop。
- Decision: 审计超时路径从「直接 stop」改为「协商中止」：① steer 通知审计者已超时，请求快速反馈已发现问题（无需审完）；② 30s 收尾窗口内采纳其签名结论（blockers 提前获知）；③ 协商失败（run 已结束/无响应）才兜底 stop。总阻塞 ≤ 120s + 30s。
- Rationale: 直接 stop 会丢审计者已做的工作且用户无法提前获知问题；协商让"超时"从失败变成提前获知 blockers 的通道（用户核心诉求）。steer 支持 running/queued async run，技术上可行；兜底 stop 保留防失控。
- Alternatives: 维持 tryStopAuditor 直接 stop（否决：丢工作 + 无提前获知通道）；超时仅标记不交互（否决：无法获知问题）。
- Confidence: high（代码 + commit 1f3ac34 + v1.0.3 tag + npm view 核实）
- Date: 2026-08-09T19:37:15.000Z

## D-033: README 中英拆分 + CI 真实路径 E2E 验证 [Accepted]
- Context: 用户要求「1: readme 区分中英文，2: ci上添加E2E AI 真实路径验证」。已核实 pi-pair v1.0.4（commit 3fef124）：README.md（英文主版）+ README.zh-CN.md（中文版）拆分存在；.github/workflows/ci.yml:121 新增真实路径步骤（提示主 agent 创建 calculator.py → agent_end 阻塞审计 → 签名），:138-165 Verify real-path audit signoff（find convlog/state、断言用户提示/助手回复被捕获、签名发生、锁释放）。
- Decision: ① README 按社区标准拆分为英文主版 + 中文版（内容对等，含 1.0.2-1.0.3 新语义），顶部互链；② CI E2E 增加真实工作路径验证：主 agent 真实产物 → agent_end 审计签名闭环 → 断言 convlog 捕获 + 签名发生（本次实测 status=blocked → WARN 不失败，机制运行本身是断言目标）。
- Rationale: 旧 README 双语混排不符合社区高质量库惯例；原 E2E 只测 decision_add 手动触发，未验证 agent_end 审计签名闭环（真实主路径）——CI 必须证明机制活着。签名值由模型决定不硬断言，只断言机制发生。
- Alternatives: 双语混排（否决：不专业）；E2E 只测手动触发（否决：真实路径无覆盖）。
- Confidence: high（README 两文件存在 + ci.yml 实测 + commit 3fef124 + v1.0.4 tag）
- Date: 2026-08-09T19:37:15.000Z

## D-034: 对抗式五维度审计（guilty until proven innocent）[Accepted]
- Context: 用户指出「普通轮次审计是有做交叉审计对抗审计方向吗，还是只是普通的验证。普通验证收益少」「从'优雅的角度'做对抗收益高，原子性正确性一致性内聚完备」。已核实 pi-pair v1.0.5（commit 5d18267）：agents/decision-auditor.md:78-103 审计协议改为对抗式——「产物默认有缺陷（guilty until proven innocent），不要'检查有没有错'——要主动尝试推翻：每个维度找具体缺陷，找到 = 偏离 ✗；五个维度全部无法推翻，才判通过」，五维度 = 原子性/正确性/一致性/内聚/完备。
- Decision: 普通轮次审计立场从「验证式」（检查有无错漏）升级为「对抗式」（主动尝试推翻），按五维度清单逐项进攻：原子性（可独立评审/回滚？混入无关主题？）、正确性（逻辑/边界/错误路径/事实与仓库一致？）、一致性（决策间/实现与决策/既有模式）、内聚（一决策一主题/职责对位/过度设计）、完备（边界/依赖/文档/测试/决策执行）。任一维度找到具体缺陷 → 偏离 ✗（blockers 可操作缺口）；全维度无法推翻 → 一致 ✓。保留链四问（推理有效性/完整性/校准/Supersedes）为基础检查。
- Rationale: 验证式审计有病：同构偏见（同模型共享上下文天然倾向同意）+ 走流程风险（快速扫一遍签 passed）——收益少（用户判断正确）；对抗式五维度结构化清单防走流程 + 主动找茬防同构偏见，成本 = 0（同一次审计、同一审计者，只是检查清单升级）。
- Alternatives: 泛泛找反例（否决：无结构、不可执行、易走流程）；维持验证式（否决：收益少）。
- Confidence: high（agent.md:78-103 全文核实 + commit 5d18267 + v1.0.5 tag）
- Date: 2026-08-09T19:37:15.000Z

## D-035: L0/L1 分层 + 测试门禁（修复 L0 断线）[Accepted]
- Context: 用户质疑「不是每隔一段时间积累了决策就会唤起审计吗」——主 agent 排查发现 L0 增量累积机制断线：maybeAutoAudit 只在 decision_add 被调用（612 行），message_end/agent_settled 均不调它，且 L1 收尾清 L0 记账 → L0 永远攒不够阈值，从 v1.4（agent_end 阻塞门禁）起实际失效。用户拍板「A 必须加上测试门禁」。已核实 pi-pair v1.0.6（commit bce9e66）：chain-store.ts:511 accumulateRound（每轮记账）、:529 checkAuditDue（阈值 6 轮/8000 字符）；decision-chain.ts:367 buildChainAuditTask（L0 链级复审任务）、:409 spawnL0Audit（独立内存锁，不占 state.inFlight）、:950 message_end 接 accumulateRound、:896-897 agent_settled 接 checkAuditDue+spawnL0Audit、:624-625 decision_add force 触发 L0、:762-775 before_agent_start 注入 chainFindings（display:false 只给主 agent）；test/chain-store.test.ts:310 接线守卫测试（静态断言 message_end→accumulateRound、agent_settled→checkAuditDue+spawnL0Audit，断线即 CI 红）；23/23 测试通过。
- Decision: 审计分层：L0 链维护（非阻塞、批量——每轮 accumulateRound 记账，agent_settled checkAuditDue 达阈值 → spawn 链级复审审计，批量捕获入链 + 五维度对抗复审 → findings 写 chainFindings，before_agent_start 注入主 agent 下轮）；L1 产物门禁（每轮、阻塞——去捕获归 L0，只审产物 + 签名门禁；收尾不清 L0 记账）；L0 独立内存锁（不占 L1 的 inFlight、不抢阻塞窗口、不混淆签名）；加测试门禁（阈值全覆盖 + 分层隔离断言 + 接线守卫静态断言防断线回归）。
- Rationale: L0 的「批量攒、少次审、省成本」设计从 v1.4 起被架空（每轮 agent_end 都 spawn 审计者，成本失控），用户质疑抓到真 bug；分层让捕获/链维护与产物门禁职责分离，L0 非阻塞不抢 L1 窗口；测试门禁把「断线」从运行时发现提前到 CI 静态断言。
- Alternatives: A 恢复每轮全审（否决：L0 省成本设计报废）；只修 maybeAutoAudit 接线不测（否决：L1 收尾清 L0 记账的问题仍在，断线会复发）。
- Confidence: high（代码逐行核实 + 接线守卫测试存在 + 23/23 通过 + commit bce9e66 + v1.0.6 tag + npm view=1.0.6）
- Date: 2026-08-09T19:37:15.000Z

## D-036: 过程日志 process.md（高信号过滤通信载体，审计前置收敛版）[Accepted]
- Context: 用户质疑 agent_end 阻塞长（审计者每轮从零审整轮产物、需反推意图），提议"强化 pair 通信，将审计前置到推理阶段，减少最终阶段阻塞"（convlog）；随后两次修正：①"这样频率会不会太高了，我的想法是增加通信不是唤起频率"（否决每 2-3 轮前置增量审计）②"过程日志太多又不行，会大量增加成本"（否决全量工具调用流水记录）；最终拍板"好，落地这个方案吗，然后在CI上看看对比，可以ci跑分吗？"（convlog）；已核实 pi-pair 仓库当前无 process.md/processLog/tool_execution 代码（设计未落地）、agents/decision-auditor.md 无 model 配置（同模型审计，主 agent 诚实评估的缺口 1）
- Decision: 新增 .pi/decision-auditor/process.md 过程日志作为通信载体：message_end(assistant) 检测决策信号词（决定/采用/放弃/方案/架构/改为/引入/移除 等）命中才记，每条 ≤200 字符，每轮平均 0-2 条，超 100 条滚动截断保留最近 50；审计者唤起频率不变（L1 每轮 + L0 阈值），唤起时读 convlog + process.md + diff 对照意图轨迹审产物（agent_end 从"从零审整轮"降为"对照过程确认"）；CI 加跑分对比验证阻塞时间变化
- Rationale: 阻塞长根因=审计者无过程上下文、需从产物反推意图；过程日志让意图轨迹可见（通信密度↑）而唤起频率不变（不增调用成本）；信号词过滤+限长+滚动截断把体积控制在几 KB（成本≈0）；CI 跑分给"减少阻塞"以实测对比而非断言
- Alternatives: 每 2-3 轮前置增量审计（用户否决：频率太高）；全量工具调用流水记录（用户否决：成本暴涨）；审计者换不同模型 PI_PAIR_AUDITOR_MODEL（主 agent 提议 A 未采纳——同构偏见缺口仍开放）
- Confidence: medium（设计经用户两轮修正后拍板，但实现刚起步未落地、CI 跑分未跑，效果未实测）
- Date: 2026-08-09T19:47:47.000Z

## D-037: 阻塞测量三连修——auditStartedAt 前置 + 进程级耗时 [Accepted]
- Context: v1.0.7 落地 process 日志后 CI 跑分 audit_duration=0ms，暴露 print 模式下 agent_end handler 在 spawn 的 `await rpc` 处被 pi 丢弃、扩展侧 duration 写不进去（convlog）；三次修复迭代：①duration 移到审计者侧（审计者完成时一定写）②模型算时间戳不可靠、改 waitForAuditCompletion 轮询内写（v1.0.8）③根因=auditStartedAt 写在 spawn 之后没落盘 → auditStartedAt 前置到 spawn 前写 + bench 加进程级耗时测量（v1.0.9）；已核实 decision-chain.ts:827-833 在 spawn/resume 的 rpc await 之前写 auditStartedAt、ci.yml:191-220 bench 用 `date +%s%3N` 进程级计时 + lastAuditDurationMs 提取、git log d00287a = v1.0.9
- Decision: 阻塞时长测量的可靠落点 = spawn 前写 auditStartedAt + 审计者侧写 lastAuditDurationMs + bench 用进程级 wall-clock（process_ms）三重保障，不依赖扩展 handler 在 await 后的存活
- Rationale: 根因是 print 模式下 handler 在 spawn 的 await 处被丢弃，任何「spawn 之后/await 之后」的写入都不可靠；进程级耗时与 handler 生命周期完全解耦，CI 可测；审计者侧写入保证真实交互模式（TUI）下数据也能落盘
- Alternatives: 只把 duration 移到审计者侧（v1.0.7 尝试，模型时间戳不可靠）；只在轮询内写（v1.0.8，未解决 auditStartedAt 未落盘问题）
- Confidence: high（代码逐行核实 + 三次修复迭代均有独立根因 + v1.0.9 已发布）
- Date: 2026-08-10T06:13:33.000Z

## D-038: CI 跑分结论——成本目标达成、阻塞收益留 TUI 实测，bench 保留为回归护栏 [Accepted]
- Context: v1.0.9 跑分实测 baseline process_ms=12760 vs process 12825（+0.5%，噪声内）；audit_duration=0ms 确认 print 模式下 agent_end 审计根本不阻塞（handler 被丢弃、审计者后台完成），真实交互模式（TUI）Pi 才 await handler、才阻塞，CI 无法模拟交互模式（convlog 主 agent 如实报告）
- Decision: 接受「阻塞减少无法在 CI 实测」的验证边界：成本目标（+0.5% 噪声内、信号过滤+截断近零开销）视为已达成；阻塞收益声明为 TUI 实际使用中验证；bench 步骤保留在 CI 作为回归护栏（process_ms 对比防未来改动显著增时）
- Rationale: 诚实拆分结论（成本✅/阻塞⚠️不可测）优于伪造验证；bench 虽测不出阻塞差异，但能拦住「未来改动显著增加时间成本」的回归，有独立保留价值；print 模式不阻塞本身也印证了 D-036 之前的阻塞痛点只在交互模式存在
- Alternatives: 删掉 bench（否决：失去成本回归护栏）；断言阻塞减少（否决：print 模式测不出，断言无数据支撑）
- Confidence: high（跑分数据 + 根因分析 + 保留决策均记录于 convlog，bench 步骤已核实存在 ci.yml）
- Date: 2026-08-10T06:13:33.000Z

## D-039: 数学家审计——通用 worker 承载 4 个数学视角（不建专用 agent）[Accepted]
- Context: 用户要求「启动多个subagent作为数学家，分析我遇到的所有卡点和反复同步的本质，思考可以编写什么数学工具解决问题」（convlog）；已核实无内置数学家 agent（agents/ 下无 math 类）；证据聚合先行：127 会话文件/24 项目、2743 次工具调用 180 错（6.6%）、sync 热词 92% 在 thinking 推理文本而非命令、cacheRead 占 input 98%；已核实 4 份报告全部落盘 reports/（math1-stochastic 164 行、math2-infotheory 166、math3-graph 317、math4-queue 183）+ evidence-projects.txt/evidence-0808_0810.json 存在 + cvdm_demo.py/pi-coord-metrics.py 可运行
- Decision: 用通用 worker 承载 4 个数学视角（信息论/上下文经济学、图论/序列挖掘、排队论/多智能体协调、随机过程/错误重试），fresh context 并行跑，每人输出独立报告 + 可运行参考实现；主 agent 独立复核数学家声称已验证的脚本（cvdm_demo.py 复现 turn 91、pi-coord-metrics.py 可运行）后才综合
- Rationale: 数学视角是「同质分析能力的多角度切分」而非新工具能力，专用 agent 是过度设计；worker fresh context 并行保证 4 视角互不污染、各自深耕；主 agent 独立复跑防「声称已验证」漂移（子代理自报不可信）
- Alternatives: 建 4 个专用数学家 agent（否决：无新增能力，配置成本高）；主 agent 自己 4 视角串行分析（否决：上下文污染 + 视角不独立）
- Confidence: medium（工具设计属「思考可编写的数学工具」的探索性产出，未落地为 pi 集成；但 4 报告 + 2 可运行参考实现 + 主 agent 复核均已核实存在）
- Date: 2026-08-10T06:13:33.000Z

## D-040: CVDM demo 修复——重新基线 + guard 排除当前 turn [Accepted]
- Context: 用户「CVDM 展开分析这个」（convlog）；主 agent 逐行走查发现 2 个 bug：①`self.t == self.baseline_turns` 只在 t=20 触发一次，compact 后 mu0=None 永不重新基线 → 稳态循环失效（只触发 1 次）②guard 的 recent 含当前 turn，硬 turn 和自己比；全语料扫掠：触发率 12%、短会话 0 误报、A p10=6.9（theta_A=50 能区分健康/膨胀会话）；已核实 cvdm_demo.py 现有 epoch 字段（line 34/39/53-54/73 重新基线）+ 独立运行输出 `compact fired at (91, 0.239, ...) (322, 0.196, ...)` 两次触发
- Decision: 修复 demo 两个 bug（compact 后 epoch 归零重新基线 + guard 的 recent 排除当前 turn），保持最小 diff（不重写架构）；修复后回放触发 2 次（turn 91、322），稳态循环成立
- Rationale: 原实现把「重新基线」做成一次性（只在 t==baseline_turns 时），compact 后监控器失去参照系形同失效；guard 自比让硬 turn 判据失真；两个都是正确性 bug 而非设计取舍，最小 diff 修复即可验证稳态循环（CVDM 的核心卖点）
- Alternatives: 重写 demo（否决：bug 是局部逻辑，非架构缺陷）；不修（否决：展开分析交付有缺陷的参考实现）
- Confidence: high（两个 bug 均代码级定位 + 全语料扫掠验证 + 独立复跑 2 次触发确认）
- Date: 2026-08-10T06:13:33.000Z

## D-041: 成本模型纠正——核心是缓存命中率（冷/热会话），非上下文长度 [Accepted]
- Context: 用户纠正「问题是，成本核心不是上下文长度，而是缓存命中率」（convlog）。主 agent 验证 + 审计者独立复跑 hitrate_probe.py：命中率 p50=0.995、p90=0.999（主 agent 报 n=5090，复跑 n=5243——语料增长，分位数一致），hit<0.8 仅 8.8%；定价 input $0.14/M vs cacheRead $0.0028/M = 50× 杠杆（cvdm2.py PRICES 一致）；cacheWrite 全语料 0（零重建）；冷/热是**会话级二值**：firebookstore 452 turns 恒 0.999 vs e2e 7 turns 恒 0.00（间隔仅 10-15s，非 TTL 过期——provider 对该会话未启用缓存）；同一会话冷/热成本比 29×/45×/38×（cvdm2.py 扫掠独立复跑一致）；最差命中率会话多为 e2e/测试会话（另含 --D--goose-- 10 turns hit=0.00）
- Decision: 采纳用户纠正，成本模型从「N²/2 上下文平方账单」改为「会话冷/热决定成本」：热会话（命中≈0.99）重读 1/50 价、上下文增长近乎免费，N²/2 账单是「不存在的钱」；冷会话（命中≈0）每轮整段按 input 全价。由此推出：热会话中为省钱而压缩 = 摧毁热缓存（新前缀重新预热）= 净亏损，CVDM v1 的 money 逻辑在热会话方向相反
- Rationale: 数据直接证实（中位 turn 99.5% 从缓存服务；cacheWrite=0 全语料零重建）；命中率在会话内近乎二值（452 turns 恒 0.999 vs 7 turns 恒 0.00）而非连续状态，故「缓存状态」而非「上下文长度」是成本核心
- Alternatives: 维持 N²/2 账单（否决：用户纠正 + 数据证实只在冷会话成立）
- Supersedes: 部分取代 D-040 的 CVDM v1 成本前提（N²/2 平方账单只在冷会话成立，热会话方向反转）；与 D-039 Context 的「cacheRead 占 input 98%」一致
- Confidence: high（用户原话 + hitrate_probe/cvdm2 独立复跑全部一致；n 差异因语料增长、分位数不变）
- Date: 2026-08-10T12:44:47.000Z

## D-042: 监测器 v2——冷/热分类改 EMA 滑动状态机，未判定默认热 [Accepted]
- Context: 纠正落地监测器 v2 时三次迭代 bug（convlog）：①hot 默认从 None 改 True 时把分类条件 `self.hot is None` 留成死代码（e2e 明明冷却显示 hot=True）②一次性分类对 codex-tour 错（前 5 turn 冷后热，hot_cost $0.35 说明实际大部分命中）③第二处 edit 误删 `self.mu` 初始化。已核实 cvdm2.py（.pi/agent/sessions/_analysis/）：`self.hot=True` 默认、`h_ema=0.9*h_ema+0.1*h`、`self.hot = h_ema >= 0.5`（滑动适应冷↔热切换）、`money_hit = cold and growth>growth_gate`（money tier 只在冷会话激活）、`quality_hit = d<theta_d`（热会话只按价值衰减触发）、mu/mu0/c0 均在 __init__ 初始化
- Decision: 监测器 v2 分类策略：会话级冷/热用 EMA 滑动状态机（非一次性判定，适应会话内状态切换）；未判定默认 hot=True（保守方向——压缩是破坏性操作，宁按热算不误触发）；成本双账（cold_est/hot_est_cost）并行记账展示 29-45× 杠杆
- Rationale: 一次性分类无法适应会话内切换（codex-tour 实证失败）；未判定默认热是保守选择（误判为冷触发破坏性压缩、误判为热只是少省钱）；EMA 0.9/0.1 系数数 turn 内收敛
- Alternatives: 一次性分类（否决：codex-tour 先冷后热误判）；hot 默认 None 延迟判定（否决：留死代码分支 + 判定前语义不清）
- Confidence: high（cvdm2.py 逐行核实 + 独立运行 4 会话 hot/cold 结果与主 agent 报告一致）
- Date: 2026-08-10T12:44:47.000Z

## D-043: 跨领域交叉审计——范畴论/形式逻辑/CS/系统工程 4 视角并行 [Accepted]
- Context: 用户要求「启动范畴论，形式逻辑，计算机科学，jeff dean，相关各领域的科学家，做一波交叉审计」（convlog）。已核实 .pi-subagents/artifacts/30349372 4 个 reviewer 任务已建并运行：reviewer_0=范畴论（函子/单子/adjunction/自然变换 → audit-cross-1-category-theory.md）、reviewer_1=形式逻辑/分离逻辑/Hoare/frame rule/soundness（→ audit-cross-2-formal-logic.md）、reviewer_2/3=计算机科学 + 系统工程-Jeff Dean 风格；审计对象 D:/goose（Rust 保守式区域化 GC，含混合精确路径），输出至 D:/goose/docs/audit-cross/
- Decision: 对 D:/goose 启动 4 视角并行交叉审计（范畴论/形式逻辑/CS/Jeff Dean 系统工程），fresh context 各跑各的，输出分级发现（Critical/High/Medium/Low + 明确「通过」项），只读不改代码
- Rationale: 延续 D-039 确立的 worker 并行模式（同质分析能力的多角度切分，不建专用 agent）；4 视角互不污染、各自深耕；D:/goose 是当前主项目，跨学科审计提高正确性置信度
- Alternatives: 单视角审计（否决：用户明确要求跨领域交叉）；建专用 agent（否决：D-039 已定不建专用 agent 的取舍）
- Confidence: medium（任务已建并启动已核实；产出未回——convlog 末条即启动消息，结果未验证）
- Date: 2026-08-10T12:44:47.000Z

## D-044: pi-pair 过程日志跑分——成本零增长 + print 模式审计不阻塞 [Accepted]
- Context: CI bench（pi-pair v1.0.9）同代码库两次跑：baseline(PI_PAIR_PROCESS_LOG=0) process_ms=12760 vs process(=1) 12825（+0.5%，模型噪声内）；audit_duration=0ms——print 模式 pi 在 agent_end 的 spawn await 处丢弃扩展 handler，waitForAuditCompletion 轮询不运行（duration 只能交互模式测到）；两次 signature=blocked（print 模式审计者无 git diff/链对照证据判拦截，门禁工作正常）
- Decision: 采纳高信号过滤过程日志方案（process.md：决策信号词命中才记、≤200 字符/条、超 100 条滚动截断、PI_PAIR_PROCESS_LOG=0 可关）；CI bench 步骤保留为成本回归护栏（未来改动不得显著增加 process_ms）；确认 print 模式审计不阻塞是 pi 行为，阻塞收益只能在交互模式（TUI，Pi awaits handler）验证
- Rationale: CI 实测证实"增加通信（过程日志）不增加时间成本"（+0.5% 噪声内）——用户最初"独立唤起审计有明显额外开销"的担忧在通信侧被数据排除；bench 暴露 print/交互模式行为差异（print 不阻塞）是此前审计未抓到的架构事实
- Alternatives: 全量过程日志（用户两次否决：成本膨胀）；每 2-3 轮前置审计批次（用户否决：频率过高）；放弃跑分（否决：需成本回归护栏）
- Confidence: high（CI 实测数据 + 用户三轮修正入链）
- Date: 2026-08-10T13:05:00.000Z

## D-045: 跨领域审计修复批次（root unsafe / collect panic-safe / derive compile_error / generation 校验 / C 预检 / sweep 清理） [Accepted]
- Context: D-043 启动的 4 视角交叉审计产出落盘 D:/goose/docs/audit-cross/audit-cross-1..4.md（范畴论/形式逻辑/CS/系统工程，已核实存在）；多视角共识发现：F-C/H-1 Root 无生命周期参数 → `drop(nest)` 先于 `drop(root)` 是 safe-code UAF（可编译反例，范畴论+形式逻辑双确认）；F-A collect 非 panic-safe（trace_fn panic 残留 mark 位 → 下轮 collect 跳扫 → 活对象子图被回收）；H-2 derive(Trace) 对 Box/Rc/Arc/RefCell 等容器静默漏边 → 精确路径 UAF；H-3 精确路径缺 generation 校验（visit 只传 addr，陈旧 GC 字段误报）；F-O C 侧 available() 预检 vs total 不符 → 碎片时 abort 而非 NULL；F-D/L-1 sweep 不清理 R/B + borrows 归零不删（元数据累积）。已核实修复代码：nest.rs:543 `pub unsafe fn root`、scan.rs:31 collect 前全量复位 mark 位、derive/src/lib.rs:73-76 容器 compile_error、trace.rs:28-54 visit 带 generation 校验、c_api.rs:259 size+72 预检
- Decision: 全部修复落地：root() 改 unsafe（F-C/H-1，测试调用点批量 unsafe 包裹）；collect 前复位全部 mark 位 + F-A 回归测试（trace panic 后 collect 恢复）；derive 对已知 GC 容器 emit compile_error（H-2）；GcVisitor.visit 携带 generation 校验（H-3）；C 侧 size 预检含 header+对齐余量（F-O）；sweep 清理 R/B 集合 + borrows 归零删条目（F-D/L-1）。44 测试 + clippy + C 集成全绿
- Rationale: 多视角共识 = 高置信（两个独立视角确认同一问题）；unsafe 标注把 safe-code UAF 变成编译期强制；compile_error 把静默漏边变编译错误；mark 复位防"半标状态回收活对象"；生成式校验防地址复用误报
- Alternatives: 保持 root safe + 文档约束（否决：可编译反例存在）；derive 静默跳过容器（否决：精确路径 UAF）；不修 F-D/L-1（否决：长运行元数据累积）
- Confidence: high（4 份报告存在 + 修复代码逐项核实 + 44 测试）
- Date: 2026-08-10T21:18:31.000Z

## D-046: 智能增益方向——4 数学家报告（verify-gate / 真值状态寄存器 / 工作记忆分配器 / 计划外化器） [Accepted]
- Context: 用户"我希望数学家目前能更多考虑的是'怎么样的工具可以帮助ai增加智能'"（convlog 2137 行）；上一轮数学审计证明成本优化是第二位的；4 份新报告落盘 C:/Users/Nuctori/.pi/agent/sessions/_analysis/reports/mathA-intelligence-verify.md / mathB-intelligence-state.md / mathC-intelligence-memory.md / mathD-intelligence-plan.md（已核实存在）；统一论点：agent 智能瓶颈是认识论的（epistemic）——在陈旧/未验证/被稀释/不可检查的信念上推理，不是推理能力
- Decision: 数学舰队 4 新视角全部对准智能增益：决策层 verify-gate（VOI=ΔP·C_w−C_v，VERIFY/GUESS/ASK 三态 + EIG 选观察）；事实层真值状态寄存器（F0 文件 hash+eol / F1 git / F2 构建，staleness 加权账本）；注意力层工作记忆分配器（热事实集 ~5K token，75× 聚焦）；规划层计划外化器（计划 DAG + 回放验证）
- Rationale: 第一轮实测证明瓶颈不是成本而是信念精度（edit 错率 31%、guess-unknown 16%、v(t) 随 C 衰减 3.9×）；四个工具把隐式衰减的心智状态转成显式、机器维护、验证过的状态
- Alternatives: 继续成本优化/压缩方向（否决：用户明确转向智能增益）；单工具方案（否决：四层各自独立缺口）
- Confidence: high（4 报告落盘 + 主 agent 独立复核报告引用的脚本可运行）
- Date: 2026-08-10T21:18:31.000Z

## D-047: 工具选型主攻——pi-state-register 真值状态寄存器（mathB 优先） [Accepted]
- Context: 用户"给个具体工具的思路，和优先级"（convlog 2356 行）；主 agent 三句话结论：主攻 = 真值状态寄存器（mathB，最小 diff、最大杠杆、别人都建立在它上面）；形态 = pi 扩展 ~200 行，挂在工具边界（与现有 RE-READ REQUIRED / REDUNDANT 守卫同一包装层），toolResult 复用 ctx_patch 已返回的 preimage md5（零新埋点）
- Decision: 工具落地优先级：① pi-state-register（真值状态寄存器）主攻 ② verify-gate（mathA）次之 ③ 工作记忆分配器（mathC）/计划外化器（mathD）后置；排序原则"先治错行动、再治注意力"
- Rationale: mathB 最小 diff（复用已有 md5 埋点）+ 最大杠杆（verify-gate 等建立在真值事实之上）；edit 错行动（31% 错率）成本高于注意力稀释，故先治错行动
- Alternatives: verify-gate 主攻（否决：依赖真值事实，应在寄存器之后）；工作记忆分配器主攻（否决：注意力是二阶问题）
- Confidence: medium（选型已定，工具未实现，落地优先级可能随实现难度调整）
- Date: 2026-08-10T21:18:31.000Z

## D-048: 真值状态寄存器使用保证——三级强制（关键事实放工具接受条件，不靠注入自觉） [Accepted]
- Context: 用户"这个真值状态寄存器，如何确保ai会去'使用'"（convlog 2360 行）；注入文本无法保证使用（模型可无视上下文任何一段）；pi 已有先例 RE-READ REQUIRED / File modified since read 守卫工作正常（模型不重读 edit 就失败）
- Decision: 设计原则：关键事实永远不放进注入文本，放进工具的接受条件（使用由工具对动作的响应决定，不由模型自觉决定）；三级强制：L1 工具前置检查（主，edit/ctx_patch 提交时机械比对注册哈希 vs 磁盘哈希，不一致硬错误 FILE STALE）/ L2 动作门控（merge/push/带代码 answer 前 stale 警告或阻塞）/ L0 注入（辅助软提示，不再是唯一通道）；最小版只是加宽已有守卫
- Rationale: 由构造保证（不验证就过不去）而非模型自觉——行为塑造让模型学会主动用，但设计不依赖它；已验证机制拓宽从"单文件 mtime 追踪"到"全事实任意写路径任意时刻"
- Alternatives: 只靠注入提醒（否决：可被无视，正是用户质疑的命门）；全量强制门控（否决：误伤合法流程，L0 软提示保留解释层）
- Confidence: high（先例 RE-READ REQUIRED 已实证有效，设计为加宽该机制）
- Date: 2026-08-10T21:18:31.000Z

## D-049: 状态寄存器插件架构——三层分离（观察者/注入器/门卫）+ fail-open [Accepted]
- Context: 用户「作为插件，最正确的做法是什么」「就是插件如果生产就绪，希望通用化的同时控制副作用，那么最正确的行为」（convlog 2366/2374 行，已核实）；主 agent 读 pi 扩展 API（tool_call 可拦截+改参、tool_result 可改结果、context 可注入消息）后给出完整架构答案（convlog 2378 行）
- Decision: state-register 插件按三层分离：OBSERVER（tool_result → 解析 hash/mtime/git 输出 → 更新注册表；turn_end 账目对账+持久化——只读、永不阻塞、零风险）/ INJECTOR（context 钩子仅在存在 stale 事实时注入 ≤2 行差量——只加信息、不改现有内容）/ GATE（tool_call 拦截 edit 族陈旧写入 → block——默认关闭，按度量逐级启用）；任何一环出错必须 fail-open
- Rationale: 生产就绪 = 通用化（不绑定具体工具）+ 副作用可控（写路径默认不启用、拦截默认关闭）；fail-open 保证插件故障不破坏主流程（延续 D-048「最小版只是加宽已有守卫」）
- Alternatives: 门卫默认全开（否决：误伤合法流程）；只做注入提醒（否决：可被无视——D-048 已证注入不保证使用）
- Confidence: medium（设计经用户两轮追问定型并被 D-052 选型延续，插件未实现）
- Date: 2026-08-10T13:37:25.000Z

## D-050: 审计模型暂不切换——同模型 + prompt 盲区校准（维度⑥机制完整性 + 维度⑦运行时行为） [Accepted]
- Context: 用户「不同模型先不考虑，先从prompt优化。同时收尾小事」（convlog 2382 行，已核实）；同模型审计漏过两个真实架构缺陷：L0 增量机制断线（D-035 实证）+ print 模式 agent_end handler 被丢弃（D-037 实证）；已核实 pi-pair v1.0.10（commit 2c6a71d）：agents/decision-auditor.md:105-106 新增两维度、test/ 27 测试全过（vitest 独立复跑 27 pass 0 fail）、package.json version=1.0.10、git tag 对齐
- Decision: 不引入 PI_PAIR_AUDITOR_MODEL（D-036 Alternatives 的换模型方案被用户裁决搁置）；改从审计 prompt 层校准：五维度后追加维度⑥ 机制完整性（验证触发链路每环有实际调用点、防死代码/断线）与维度⑦ 运行时行为 vs 声明（阻塞/异步声明在 print/TUI/RPC 各模式成立或明确标注差异）；协议 + L1 任务文本同步 + 接线守卫断言（+3 asserts）防退化；随 v1.0.10 发布
- Rationale: 换模型成本高且非必要——两个实证盲区本质是协议检查项缺失（断线没查调用链、模式差异没查运行模式），prompt 维度校准直接堵洞、零新依赖；接线守卫静态断言防未来 prompt 优化把维度删丢
- Alternatives: 换不同模型审计（用户否决：先不考虑）；保持五维度不校准（否决：两个真实缺陷已被同模型审计者全部 passed 放过）
- Confidence: high（v1.0.10 已发布、27 测试独立复跑全过、两维度文本已核实存在）
- Date: 2026-08-10T13:37:25.000Z

## D-051: 工具收敛通解——两种操作（声明/检查），推断表全废 [Accepted]
- Context: 用户「其实得思考一件事，这种工具之前的'不内敛'，是否有'通解'」（convlog 2464 行，已核实）；主 agent 论证（convlog 2468 行）：工具互相漏水根源 = 都在做推断（要表格/阈值/校准，现实永远比表格多一个 case 而必然发散）；通解 = 接口收敛为两种操作——声明（declare：工具结果带出 hash/sha/测试通过 =「这个事实我刚验证过」）+ 检查（check：动作执行前，前置条件 vs 已声明事实，不一致就停）；闭包性质：任何新需求 = 新前置条件或新声明，语言不长新机制；判断标准「新 bug 靠加 if 分支解决 = 不内敛；靠加前置条件/声明解决 = 收敛」；补丁坍缩表：CRLF 归一 → edit 契约规则、window-coverage → 死（全文件哈希覆盖）、REDUNDANT RE-READ 守卫 → 精确声明（已读 = 哈希仍匹配）、verify-gate 乘子 → 检查免费不需算、m_a 突变率表 → 删（stale = 主体被写入后未再验证，全句号）、CVDM theta → 声明层失职不是压缩层的活
- Decision: 采纳通解原则作为工具设计准则：所有注入类/门控类工具收敛为「声明 + 检查」两种操作；推断类表格（m_a 突变率目录、verify-gate 乘子、CVDM theta 阈值）一律弃用，改为「写入后未再验证即 stale」的机械规则；pi 内置 edit 的 oldText 字节核对 = 该机制的既有雏形
- Rationale: 推断必然发散（每张表最终坍缩成声明/检查）；检查免费（哈希比对微秒级）→ verify-gate 的 VOI 计算失意义；热会话压缩 = 净亏损（D-041）→ 巨型输出不进上下文是声明层职责、压缩层不该补
- Alternatives: 继续打补丁/加阈值（否决：用户问的正是通解，补丁摞补丁因机制缺了）；维持各工具独立推断表（否决：必然发散）
- Supersedes: 修正 D-046 mathB 的 staleness 加权账本（m_a 突变率表删除，改机械规则）；部分修正 D-042 的压缩触发方向（theta 阈值属推断层、热会话下压缩净亏损——与 D-041 一致；冷/热测量与成本记账功能保留，测量/门控作用域见下轮确认）
- Confidence: medium（原则已论证并采纳，落地为 D-052 的 preconditions.ts 未实现、回放验证未跑，成立性待实证）
- Date: 2026-08-10T13:37:25.000Z

## D-052: 工具落地主攻——preconditions.ts 最小契约扩展 + 回放验证门槛 [Accepted]
- Context: 用户「好，那么接下来的工作推荐是什么」（convlog 2472 行，convlog 末条用户消息）；主 agent 推荐（convlog 2474 行）：① preconditions.ts 契约扩展（~120 行——tool_result → 声明：read/ctx_read/ctx_patch 结果带出的 hash/mtime 记入 path→版本；tool_call → 检查：edit/ctx_edit/ctx_patch 执行前 stat 目标文件，声明版本 ≠ 当前 → 拦「FILE CHANGED since read」；一个检查点盖住全部写工具、不 override 任何工具；fail-open：无记录/stat 失败 → 放行交 pi 内置守卫）② 回放验证（127 会话误报率必须 = 0 才启用拦截；同时量化 215 次 oldText-not-found 中有多少会被预拦）③ 顺手：buildAuditTask 路径修复 + D-044 补 Supersedes 注释；明确不做：CVDM / verify-gate / WM 分配器 / plan 外化器（全是推断类）
- Decision: 工具落地主线 = preconditions.ts 最小契约扩展（D-048 三级强制 L1 检查 + D-049 GATE 的统一落地）；验收门槛 = 回放 127 会话误报率 = 0 + 预拦率量化，不达标不启用拦截层（声明层照跑、零风险）；D-047 选型修正：pi-state-register 坍缩为声明/检查契约，不建独立推断表
- Rationale: 通解（D-051）下注册表/verify-gate 等全部坍缩为声明+检查；最小 diff（~120 行、单检查点）+ 零推断 + fail-open 风险可控；回放验证给「通解成立性」以实证（预拦率/误报率两个数字），与 D-039/D-045 先例「子代理自报不可信、主 agent 独立复跑」一致
- Alternatives: 继续独立实现 pi-state-register（否决：m_a 突变率推断违背 D-051）；做 CVDM 压缩工具（否决：声明层失职不该由压缩层补，D-041 热会话净亏损）；verify-gate 先行（否决：依赖真值事实，应在契约扩展之后）
- Supersedes: D-047 的具体形态修正（真值状态寄存器 → preconditions.ts 声明/检查契约；「先治错行动、再治注意力」排序意图保留）
- Confidence: medium（推荐为 convlog 末条、用户未明确拍板；方向与 D-048/D-049/D-051 一致，实现与回放验证未开始）
- Date: 2026-08-10T13:37:25.000Z

## D-053: 工具选型——只装社区最正确的 pi-lean-edit（弃自研 preconditions.ts，fail-open→fail-closed 反转） [Accepted]
- Context: 用户「不是应该只安装一个最正确的吗」（convlog 2496 行，已核实）；社区调研确认 8 个同类实现（pi-read-before-write / pi-lean-edit / pi-hash-anchored-edit / fresh-reads / since / pi-behavior-control / Qwen Code priorReadEnforcement / Hermes stale 检测），主流内核独立收敛到同一机制；主 agent 读 pi-lean-edit 源码三文件（snapshot-store/edit-tool/read-tool）后判定机制最对；已核实 node_modules/pi-lean-edit/ 存在、src/index.ts registerTool name="read"/"edit"（override 内置工具）、.pi/agent/settings.json packages 含 "npm:pi-lean-edit"；安装走 npm 手动装（pi 不在 allowlist）+ settings 注册
- Decision: 放弃 D-052 的自研 preconditions.ts，改为只装社区包 pi-lean-edit（模型用行号+newText 引用、不引 oldText → anchor-miss 失败类从构造上消失；写前逐行比对快照 vs 磁盘 → stale 即拒；直接 override read/edit/write 无绕过；快照在扩展内存、零上下文污染；纯逐行精确比对、无启发式阈值）；唯一偏差 = fail-closed（没读过就拒绝）——采纳并明确为哲学反转：通解不变量「只基于验证过的事实行动」优先于 D-048/D-049 的 fail-open（Qwen 内核同款哲学）；D-052 的回放验收门槛（误报率=0 才启用）意图延续为 lean-edit 自带 metrics（/lean-edit-stats failure rate + chars saved）观测
- Rationale: 通解（D-051）是判据不是实现——社区已独立收敛到同一机制（Qwen/Hermes 印证），自研 120 行 vs 装成熟包，装包更省且获社区维护；「测 2-3 个再定」是过度谨慎，读源码挑机制最对者即可；fail-closed 比 fail-open 更符合「验证过才行动」（fail-open 的放行 = 无守卫写路径）
- Alternatives: 自研 preconditions.ts（D-052 原案，否决：社区已有等价实现）；测 2-3 个再选（否决：过度谨慎）；保留 pi-diff 继续用（否决：hashline 哈希装饰读污染上下文）
- Supersedes: D-052 的自研实现路径（preconditions.ts → 装 pi-lean-edit；回放验收门槛改为 lean-edit 自带 metrics 观测）；修正 D-048/D-049 的 fail-open 原则（本工具作用域内 fail-closed）
- Confidence: high（settings.json + node_modules + registerTool 三处独立核实一致）
- Date: 2026-08-10T14:22:50.000Z

## D-054: 三向工具冲突裁决——移除 pi-diff + pi-di18n（215 次 oldText 失败根因翻转） [Accepted]
- Context: 冒烟测试实证 pi 对同名工具硬失败「Tool "edit" conflicts with pi-diff」（convlog 2568 行）；pi-diff = 社区 hash-anchored-edit（LINE#HASH 协议：edit-guard tool_call 拦截 + hashline 哈希装饰读），pi-di18n 是 read 本地化薄壳（createReadTool）——三者（含 lean-edit）override read/edit/write 三向冲突；关键根因翻转：215 次「oldText not found」= 已装 pi-diff 的 edit-guard 事后拦截逼模型重读形成重试循环，非 pi 内置 edit 失败（convlog 2538/2548 行，源码级分析）；依赖扫描：无任何已装包依赖 pi-diff/pi-di18n（包依赖空，唯一命中 pi-di18n 自引用）；apply_patch 由 pi-diff 提供（已核实 dist/core/apply-patch.js 存在）；用户「（pi-lean-edit vs pi-diff）是不是有冲突」「ok继续」（convlog 2564/2566 行）；已核实 settings.json packages 现含 npm:pi-lean-edit、不再含 @heyhuynhgiabuu/pi-diff 与 pi-di18n
- Decision: 移除 pi-diff + pi-di18n，保留 pi-lean-edit 为唯一 read/edit/write override 者；接受功能损失：apply_patch 工具消失（语料仅 3 次使用）+ read 工具标签本地化（纯 UI 中文化）让位；生效行为：edit 变范围引用（行号+newText）、写前快照逐行比对（stale → file stale, read again）、read 带行号+续读提示、编辑后快照自动失效
- Rationale: 同名工具硬失败 → 必须二选一；lean-edit 从构造上消灭 anchor-miss 失败类，pi-diff 的 guard/hashline/diff 渲染三样全被覆盖（替代度 3/4）；pi-di18n 是正交功能（中文化）因 read 名冲突让位，非替代；215 次失败根因翻转修正了 D-052 Context 的「反应式失败」诊断（实为 pi-diff 拦截所致）
- Alternatives: 保留 pi-diff 弃 lean-edit（否决：hashline 污染上下文 + edit-guard 正是 215 次重试循环来源）；保留 di18n 弃 lean-edit（否决：i18n 纯 UI 损失远小于编辑正确性收益）
- Confidence: high（settings.json 已核实；pi-diff 源码 apply-patch 已核实；215 次根因翻转为源码级分析）
- Date: 2026-08-10T14:22:50.000Z

## D-055: apply_patch 判定不必要——不装替代（净收益移除） [Accepted]
- Context: 用户「apply_patch 思考下是必要的吗」「apply_patch 作为单个原语，社区有没有更好的实现」（convlog 2592/2594 行，已核实）；主 agent 实证：2 天 127 会话 apply_patch 仅用 3 次；已核实 pi 内核无 apply_patch（全 dist 无注册）、apply_patch 由 pi-diff 提供（dist/core/apply-patch.js 存在）；其两个卖点已被覆盖：多文件一次改 → pi 并行工具调用（同 turn 可同时 edit/write 多文件）、跨文件原子性 → agent 不需要（git 兜底 + 单文件修复重试）；add/delete/move → shell mv/rm（走 allowlist）
- Decision: apply_patch 判定不必要，不装任何替代，接受其随 pi-diff 移除而消失；从通解（D-051）看它是唯一没有检查的写原语（oldText 可选、不锚定任何前置验证），移除 = 去掉一条无守卫的写路径；社区替代方向（unified diff + git apply / Codex 式 diff 文本）均不如已装的 per-file 结构化范围编辑（lean-edit edits[]、lean-ctx ctx_patch）
- Rationale: 使用率极低（3 次/127 会话）+ 功能被并行调用与 shell 覆盖 + 无守卫写路径违背「所有写路径都有检查」原则；模型少一个选择 = 更少分叉（行为更收敛）
- Alternatives: 保留 apply_patch（否决：3 次使用 + 无检查 + 卖点已被覆盖）；装 unified diff + git apply 替代（否决：模型生成 diff 再 apply 多一跳，笨重）
- Confidence: high（pi 内核无 apply_patch + pi-diff 有 apply_patch 均代码级核实；3 次使用为语料统计自报）
- Date: 2026-08-10T14:22:50.000Z

## D-056: lean 家族下一步优先级——ctx_knowledge > allow_paths > 工具表面积治理 [Accepted]
- Context: 用户「lean家族还有什么很值得弄的」（convlog 2598 行，已核实）；主 agent 实测（convlog 2602-2608 行）：① ctx_knowledge 永久记忆工具存在但完全没用过（「No knowledge stored for this project yet」）——thinking 分类 recall-context 仅 1.0%（跨会话零记忆，审计实证）、mathC 热事实缺持久化侧、旧 plan 每轮重读不被采纳；② config.toml 只有 allowlist、无 allow_paths/extra_roots——跨根操作全被拦（冒烟实测 path escapes project root → bridge 回退，ctx_find 42% 错误率的一部分来源）；③ 工具 schema 固定成本 5675 tok/会话 + 3 个未用工具
- Decision: 按序推进：① ctx_knowledge(action=remember) 喂决策链（52 条）、已验证事实、项目约定、常错教训（如「edit 前必须 read」）——跨会话记忆 = 纯智能增益，模型不用每轮重建世界观，对应审计实证第二大瓶颈（第一陈旧信念已被 pi-lean-edit 解决）；② config.toml 加 allow_paths 列常用根（D:\goose / C:\Users\Nuctori / X:\Temp / D:\react / D:\node）——具体摩擦、零风险、马上可做；③ 工具表面积治理（移未用工具减固定 schema 成本，通解应用：少选择 = 少分叉）
- Rationale: 记忆缺失是审计实证的第二大智能瓶颈且零风险收益；allow_paths 修的是真实摩擦（跨根全被拦）；表面积治理省固定成本（5675 tok/会话 schema）
- Alternatives: 先做 allow_paths（否决：摩擦修复 vs 智能增益，ctx_knowledge 杠杆更大）；先做工具清理（否决：先填记忆再减面，顺序依赖）
- Confidence: medium（实测状态部分为自报；排序为工作推荐、用户未明确拍板「去做」——D-047/D-052 先例：推荐即入链，落地待下轮）
- Date: 2026-08-10T14:22:50.000Z

## D-057: TDD 修复批次——L-2 边计数 + rebuild 索引优化（GOOSE v0.1.1） [Accepted]
- Context: 用户「好，全部测试驱动的修复，验证发布」（convlog 2634 行，已核实）；跨领域审计遗留 4 项待修复（F-H 闭包 panic 后 pin/borrow 恢复、L-2 traced 边未计入 leak_report、F-E destroy 后 Root drop 安全、rebuild 索引无回收也重建）；bench 发现双重 ×1e3 换算 bug（collect 实测 2.8ms 非 5123ms）；已核实代码：`src/trace.rs:26,61` GcVisitor 加 `edges` 计数（注释标 L-2）、`src/scan.rs:67` `stats.edges += visitor.edges`、`src/scan.rs:144,195` rebuild_index 仅 sweep 时调用、`benches/gc.rs:7-8` 5 采样取中位数（median_of）、tests/p3.rs 含 `leak_report_counts_traced_edges`；GitHub Release v0.1.1 已创建（2026-08-10，Latest）
- Decision: 全部测试驱动（先写失败测试再修复）：L-2 在 GcVisitor 加 edges 计数使 traced 对象边计入 leak_report；rebuild_index 改为仅回收时重建（无回收 collect 不重建）；bench 修复双重 ×1e3 bug 并改 5 采样取中位；collect STW 从 17.5ms 降至 2.8ms（中位数）；发布 GOOSE v0.1.1（含 Release）
- Rationale: TDD 保证每个修复有回归护栏；edges 计数补齐 leak_report 对精确路径的统计盲区（与保守路径统计口径一致）；rebuild 只在需要时做避免无谓 O(n) 重建；bench bug 不修则性能数字失真（5123ms 是 ×1e3 假象）；用户明确要求验证后发布
- Alternatives: 直接修不写测试（否决：无回归护栏，正是审计方法论要求的反面）；bench 保留单样本（否决：单样本统计弱，审计已建议多采样）
- Confidence: high（trace.rs/scan.rs/benches/gc.rs/p3.rs 四处代码级核实 + gh release list 确认 v0.1.1 存在）
- Date: 2026-08-10T14:51:00.000Z

## D-058: pi-pair 超时协商扩展——阻塞 180s + 协商窗口 720s（v1.0.12） [Accepted]
- Context: 用户「调高超时，但180s的阻塞等待时间是宽容的，调高的是协商关闭的时间，就是180秒开始协商关闭，协商关闭可以到720秒，尽可能都走协商关闭（确保审计真能审出点东西）」（convlog 2686 行，已核实）；用户同时追问「现在是不是还是出现（end后依旧审计）的问题」；已核实代码：`extensions/decision-chain.ts:242` `timeoutMs = 180_000`、`:294` `NEGOTIATE_WINDOW_MS = 720_000`、`:292` 注释「总阻塞预算 180+720=900s < IN_FLIGHT_TTL(960s)」、`:164` IN_FLIGHT_TTL_MS 16min；pi-pair package.json version=1.0.12 已核实
- Decision: 阻塞等待上限 120s→180s（到点开始协商），协商关闭窗口 30s→720s（尽可能走协商关闭不轻易 kill，给审计者充分时间收尾签名出结论）；总阻塞预算 900s < IN_FLIGHT_TTL 960s；发布 pi-pair@1.0.12；print 模式「end 后依旧审计」为 pi 机制限制（spawn await 处丢弃扩展 handler），插件不改、仅文档化接受
- Rationale: 精度优先于等待时间——用户明确取舍：宁可等也要让审计真正审出东西；协商窗口防「审计者超时被快速 kill 丢工作」；预算不冲突保证 inFlight 锁语义不被破坏；print 模式限制是 pi 行为（D-044 已记录），插件无法修，交互模式有协商+stop 双兜底
- Alternatives: 维持 120s/30s（否决：慢模型下七维度重审计不够用）；协商直接 kill（否决：丢审计成果）；总预算超 TTL（否决：破坏 inFlight 防重入）
- Confidence: high（decision-chain.ts 三处常量 + package.json 版本代码级核实）
- Date: 2026-08-10T14:51:00.000Z

## D-059: 结对语义归并——双 state 单树 + L0/L1 合一（回"一个结对审计者"） [Accepted]
- Context: 用户「这很奇怪，不应该分两个吧，这不就不是结对了吗？而且成本成了两个agent, 有类似完全违背语义的设计吗」（convlog 2752 行，已核实）；已核实双 state 树分裂：C:\Users\Nuctori/.pi/decision-auditor/state.json（lastAuditedId=D-058）与 D:\goose/.pi/decision-auditor/state.json（lastAuditedId=D-052）各自记账；已核实代码（pi-pair extensions/decision-chain.ts）：L0 链维护 = agent_settled 触发 spawnL0Audit（line 434/935，独立锁 l0AuditsInFlight line 389，任务文本 line 398 明确"禁止签名、签名是 L1 职责"），L1 产物门禁 = agent_end 阻塞等签名（line 816，独立锁 inFlightAudits line 831）；两路径均每事件 resolveProjectRoot(ctx.cwd)（line 594/639/649/650）——D-028 只修"向上找仓库根"（Cargo.toml/package.json/go.mod/.git 探测），C:\Users\Nuctori 无仓库标记 → 退化 cwd → 单树归属未根治（D-028 Context 已记录同源问题）；主 agent 承认（convlog 2762）：L0/L1 两次独立 spawn 互不相通 = 语义上两个 agent，违背用户"一个持灯人连续在场"愿景；根因 = 1.1 L0 → 1.4 L1 → 1.6 分层时把"一个审计者"拆成"两个任务"
- Decision: 落地收敛方案回"一个结对审计者"（用户「好，落地并且测试覆盖」convlog 2772 行拍板）：① state 单树归属——修 resolveProjectRoot/cwd 解析使一个结对关系只有单一权威 state 树；② L0/L1 合一——审计者角色连续在场（复用常驻 run 带 L1 过程上下文），不再两个互不相通的独立 spawn；③ 落地必须测试覆盖
- Rationale: 结对语义 = 单一权威状态 + 一个持灯人连续在场（用户原始愿景）；双 state 让审计者每次判断"哪个是权威"（浪费路径排查）；L0/L1 分离丢失 L1 过程上下文、语义上成本成双 agent；用户明确批评（2752）并批准落地（2772）
- Alternatives: 保持双 state 现状（上一轮 L0 审计者 finding 2 建议"统一归属或显式标注"、主 agent 初始建议"不动"——convlog 2748，被用户质疑否决）；仅修 state 不合并 L0/L1（否决：语义分裂依旧）
- Supersedes: 修正 convlog 2748 主 agent"双 state 不动"收尾建议（finding 2 改为落地归并）
- Confidence: medium（用户批评/批准 + 双 state 文件 + 代码双 spawn 均已独立核实；收敛方案实现细节在 convlog 2762 行表格截断、未实现未验证——落地待下轮，落地后需按机制完整性维度复审实现与声明一致）
- Date: 2026-08-10T15:18:44.000Z

## D-060: ctx_knowledge 定位纠正——真相在文件、ctx_knowledge 只是投影（不形成工具依赖） [Accepted]
- Context: 用户「我觉得不应该"形成对其他工具依赖"」（convlog 2888 行，已核实）；主 agent 上一版设计（convlog 2866 行）把存储耦合到 ctx_knowledge（decision_add 钩子同时写 ctx_knowledge remember、session_start 自动 wakeup 注入），违背 D-051 通解原则（工具是真相的视图，不是真相的容器）；lean-ctx 自带 `knowledge import <path> --merge` 可从文件重建；chain.md / convlog / 审计报告均为 git 版本化纯文件、已存在
- Decision: 依赖方向反转：真相源 = 文件（chain.md / convlog / 审计报告），写入路径**不新增任何对 ctx_knowledge 的写入依赖**；ctx_knowledge 仅作派生投影（一条 import 命令从文件重建，幂等、可随时重跑，坏了/被换/被删零丢失）；模型直接读文件也可，ctx_knowledge 只是让召回更便宜的加速器（wakeup 注入），不是必需
- Rationale: 通解又一次应用（工具是真相的视图）；避免单点依赖——ctx_knowledge 消失唯一损失是跨会话召回变慢，数据零丢失；同源原则也覆盖"双 state 分裂"finding：真相只有一处（D:\goose\docs\decisions\chain.md）
- Alternatives: 焊钩子自动写 ctx_knowledge（convlog 2866 行原设计，被用户 2888 质疑后否决：形成对其他工具依赖，违背自定原则）
- Confidence: high（用户明确反对 + 主 agent 明确纠正 + 文件真相源已存在可核实；lean-ctx import 能力为自报未实测）
- Date: 2026-08-10T15:31:00.000Z

## D-061: 交叉审计独立性来源——机械地面真相优先于异模型（审计报告=可机械验证的声明列表） [Accepted]
- Context: 用户「交叉审计，最小最收敛的引入做法是什么」（convlog 2898 行，已核实）；审计翻车两次实证（L0 断线、print handler 丢弃，同模型审计者全部 passed）的共同点 = 都是**可机械验证**的（查 wiring 调用点、跑 print 模式看输出）却因审计者把"自己相信"当"验证过"而放过；D-036 已否决异模型全量成本（共享大部分先验）；本次 L0 任务注入的审计协议已含独立核实（0.7 步）+ 实证盲区维度（机制完整性/运行时行为）——原则已实际生效
- Decision: 审计报告 = 声明列表，每条必须携带机械证据（file:line / 命令 / exit code）；验证 = 机械执行（git log / grep / 跑脚本，零新基建）；通过标准 = 可验证声明 100% 机械通过 + 无证据/不可验证的声明显式标 UNVERIFIED（不当作通过）；异模型/异视角仅**按条**用于机械验证覆盖不了的设计判断（按需计费，不进主流程）
- Rationale: 独立性 = checker ≠ claimer，最强的 checker 不是异模型而是地面真相（确定性命令无盲区）；两次翻车都可被机械验证拦截（查调用链、跑 print 模式）；异模型共享先验、全量使用是重武器（D-045 4 视角先例），只在机械验证碰壁的残留子集上开
- Alternatives: 异模型/异视角全量交叉审计（否决：D-036 成本否决；D-045 重武器按条窄用）；保持同模型纯评审（否决：两次翻车证明"自己相信≠验证过"）
- Confidence: high（两次翻车实证 + 用户要求最小收敛 + 审计协议已含此原则并生效）
- Date: 2026-08-10T15:31:00.000Z

## D-062: Q-A-D 事件驱动写入——Q/A 节点 harness 自动、D 节点可选工具、关系边自动维护 [Accepted]
- Context: 用户「我想法是，直接在用户Q事件和END事件的时候触发写入，并且维护关系边，ai决策d，则作为'工具提供'，哪怕d一直ai不做，也不影响起效？」（convlog 2914 行，已核实）；前轮已确认 Q-A-D 数据形状（convlog 2872/2882：Q←convlog、D←decision_add→chain.md、A←审计五维复审/CI 验证证据，且 A 必须带验证证据而非自述）
- Decision: 三路分工：Q 节点 = input 事件（harness 自动写，不依赖 AI）；A 节点 = agent_end 事件（harness 自动写，内容 = 自动可收集的机械证据：本轮文件变更/工具错误数/最终消息摘要/关键 toolResult 验证输出，从 agent_end 事件的 toolResults/usage 提取，零模型开销）；D 节点 = record_decision 工具（AI 主动调用，可选不阻塞——AI 从不调用也不影响 Q→A 落盘和图谱可用）；关系边写入时自动维护（Q→A、D→Q、D supersede D'）；防膨胀：连续多轮无 D 无文件变更的 Q-A 自动合并为一个节点
- Rationale: 事件驱动强制 vs 工具可选的分置正确——Q/A 是 harness 强制（AI 不配合也形成），D 是工具提供（用不用都不影响图谱成立）；A 带机械证据延续 D-061 纪律（声称≠事实，A 不能是"本轮完成"空壳）；防膨胀规则控制图谱规模（无物化副作用的 Q-A 合并）
- Alternatives: 依赖 AI 主动写 Q/A（否决：AI 不调用则图谱断裂，违背"AI 不配合也形成"）；A 只写"本轮完成了"（否决：空壳声称，正是 D-061 要消灭的）；每条 Q 独立成对（否决：无副作用的连续轮次膨胀图谱）
- Confidence: medium（用户明确提出设计 + 主 agent 确认成立 + 与 D-060/D-061 自洽；未落地未实现——设计确认阶段）
- Date: 2026-08-10T15:31:00.000Z

## D-063: 生产运维防护——可逆性门禁三档（AI YOLO 自由度 = 操作可逆性） [Accepted]
- Context: 用户「简单的说，因为减少工作量需要ai yolo, 又因为ai本身的不稳定性，可能搞坏生产环境需要某种可回滚门禁。这是最矛盾的」（convlog 2922 行，已核实）；主 agent（convlog 2928 行）回答：矛盾是假象——「过程门禁」（每步都要人审批）才与 YOLO 冲突，换成「结果门禁」即不冲突；按不可逆性分三档：完全可逆（改配置/部署/DB 有 dump）→ 直接 YOLO 零人工、半可逆（迁移/扩容/发版+清缓存）→ 自动预检+失败自动回滚、不可逆（删数据/删机器/改 schema 丢列）→ 结构性锁死（第二人确认/根本执行不了）；回滚自动化程度 = AI 可以大胆多少；真正的矛盾是「回滚的完整度 vs 操作覆盖范围」；用户 2938「所以社区有方案吗」→ 2942 行社区调研：agent-control-plane（审批门禁+预检+熔断+风险累积+事件存储）、boundflow（Go）、XFusion-Agent、GitOps（ArgoCD/Flux self-heal）——方向全部命中可逆性门禁模型
- Decision: 生产运维防护采用「结果门禁」模型：AI 的 YOLO 自由度 = 操作的可逆性（而非信任度）；人从「批准每次操作」移到「批准不可逆动作」（一单几十次/年）；反向兜底 = 健康探针失败 30 秒内自动还原，人只在自动兜不住时才被叫醒；省下的工作量投在「把更多操作变成可回滚」（正循环）
- Rationale: 过程门禁每步消耗人 = 与 YOLO 目标直接冲突（用户指出的核心矛盾）；可逆性门禁把破坏代价从「事故」降级为「一次自动回滚」；只在真正的红线处消耗人 = 真正的省人；社区三类方案独立收敛到同一模型佐证方向
- Alternatives: 过程门禁（否决：每步审批消耗工作量，与 YOLO 冲突）；沙箱强制隔离（否决：防恶意≠防手滑，违背轻量原则）；无门禁裸奔（否决：AI 不稳定性现实存在）
- Confidence: medium（用户明确提出矛盾 + 主 agent 方案成型 + 社区调研佐证；未落地未实现——设计确认阶段，落地待下轮）
- Date: 2026-08-10T15:44:00.000Z

## D-064: Q-A-D 落地形式——零依赖扩展 + 纯文件账本（选项 C，否决 ctx_knowledge 配置/插件依赖） [Accepted]
- Context: 用户「所以这形式，是直接下载ctx_knowledge配置，还是做一个依赖ctx_knowledge的插件」（convlog 2930 行，已核实）；主 agent（convlog 2934 行）回答：都不是——选项 C：零依赖扩展 + 纯文件账本（.pi/qad/ledger.jsonl），ctx_knowledge 只是可选的读侧投影；选项对比：A 直接下载 ctx_knowledge 配置（账本=工具内部，工具挂了账本全丢）、B 依赖 ctx_knowledge 的插件（写入失败/换工具数据锁死）、C 独立扩展写文件（零依赖、事件钩子自动写不依赖 AI、关系边 id 引用自维护）；与 D-060「真相在文件、不形成对其他工具依赖」原则一致；D-062 已定 Q/A 事件驱动 + D 可选工具；主 agent 自述（convlog 2936 行）Q-A-D 扩展未开工、D-062 落地断言（agent_end toolResults 可提取性）待落地验证
- Decision: Q-A-D 落地选选项 C：零依赖扩展 + 纯文件账本（.pi/qad/ledger.jsonl）；Q=input 事件、A=agent_end 事件（harness 自动写，不依赖 AI）、D=record_decision 工具（AI 可选调用，不影响图谱成立）；关系边写入时自动维护（Q→A、D→Q、D supersede D'）；ctx_knowledge 仅作可选跨会话召回投影（wakeup 注入，lean-ctx knowledge import 可重建，非必需）；落地顺序：先独立跑通扩展（~150 行）再决定是否接 ctx_knowledge 投影；落地时第一个要验证的点 = agent_end 的 toolResults 是否真带够写 A 节点的机械证据字段
- Rationale: A/B 共同病根 = 把真相（账本）放进工具的肚子里，工具升级/被换/被删数据跟着没——正是 D-060 反对的「形成依赖」换马甲；C 符合 D-051 通解（工具是真相的视图，不是容器）+ D-060 原则；文件可搬可读可 git 版本化；事件钩子自动写不依赖 AI 自觉
- Alternatives: A 直接下载 ctx_knowledge 配置（否决：账本=工具内部，工具挂了全丢）；B 依赖 ctx_knowledge 的插件（否决：写入失败/数据锁死，形成工具依赖）
- Confidence: medium（用户提问驱动 + 主 agent 明确选 C + 与 D-060/D-062 自洽；未落地——扩展未开工，toolResults 可提取性为设计断言待验证）
- Date: 2026-08-10T15:44:00.000Z

## D-065: convlog 会话隔离——行尾 runId 标记 + 审计者按会话过滤（治"审错会话"根因） [Accepted]
- Context: 用户「这个结对审计是不是审错了」「审错会话了」（convlog 2980/2982 行，已核实）；主 agent（2992）定位根因：convlog.md 混了两个对话流（本会话 + pi-pair 开发会话并发 append 同一文件、行序交错）；已代码核实：convlogPath(cwd) = <cwd>/.pi/decision-auditor/convlog.md（pi-pair lib/chain-store.ts:424-426）、appendConv（:429-445）行格式 `## 👤 用户: <text>` 无 run/session 标识、写入点 decision-chain.ts:1010 pi.on("message_end")——任何 cwd 解析到 C:\Users\Nuctori 的 pi 实例都触发写同一文件；后果：D-060/D-061/D-062/D-064 的触发用户消息（2888/2898/2914/2930 行等）来自另一 pi-pair 开发会话而非本会话，本会话真正归属仅 D-063——审计者跨会话入链，决策溯源失真；用户「pi-pair 的项目地址是哪，现在这个bug修了吗」（2996）→ 主 agent（3000）：项目 C:\Users\Nuctori\pi-pair（remote github.com/Nuctori/pi-pair.git、v1.0.13 6c39d23，git log 已核实）、bug 未修、提出最小修复方案（~30 行全在 pi-pair 内）；用户「开修」（3002）批准；主 agent（3004）确认工作区 2 个未提交改动仅为 prettier 格式化；设计定稿（3018）：行尾 runId 标记 + 审计者 prompt 注入过滤规则（多实例边缘场景、最小改动，不采用按会话分文件）；实现进行中（3020/3026/3030：chain-store.ts 已完成、decision-chain.ts 加 RUN_ID 常量 + 调用点 + 三处 prompt 规则，edit 快照失效改用 ctx_edit）——日志窗口结束时未完成未验证
- Decision: convlog 会话隔离修复：appendConv 行尾附带 run/session 标识（RUN_ID 标记），审计者任务注入过滤规则按标识只读本会话行；执行时顺带标注 D-060~D-062/D-064 的来源会话（pi-pair 开发会话，非本会话）
- Rationale: 根因 = 共享 convlog 无会话隔离（多实例同 cwd 并发 append 同一文件）；审错会话 = 审计者基于他会话消息入链（D-060/61/62/64 触发均来自 pi-pair 开发会话），损害决策链溯源与"本会话"语义；写入端标识 + 读取端过滤 = 治本且最小（~30 行、pi-pair 内、零新依赖）；不按会话分文件 = 避免破坏既有行号引用与审计状态机
- Alternatives: 按会话分文件（否决：改动面大、既有 convlog 行号引用全断）；保持现状（否决：串扰持续，用户已两次质疑）；审计者侧猜测过滤（否决：无标识无从可靠区分）
- Confidence: medium（根因代码级核实 + 用户批准 + 设计定稿均已核实；实现未完成未验证——落地后需按机制完整性复审 runId 写入与过滤规则可达性）
- Date: 2026-08-10T16:13:05.000Z

## D-066: 来源会话标注——D-060~D-062/D-064 触发来自 pi-pair 开发会话（补 D-065 遗漏决策项） [Accepted]
- Context: D-065 决策含「执行时顺带标注 D-060~D-062/D-064 的来源会话」但落地遗漏（三次独立 reviewer + L0 审计者一致确认：链上仅 D-065 自身 Context 提及"开发会话"）；触发用户消息（convlog 2888/2898/2914/2930 行）经 D-065 根因分析（convlog 多实例共享追加、行序交错）确认来自 pi-pair 开发会话（另一 pi 实例的 ctx_knowledge/Q-A-D 讨论），非 C:\Users\Nuctori 会话；本会话真正归属仅 D-063（YOLO/可回滚门禁，convlog 2922 行）
- Decision: 标注 D-060/D-061/D-062/D-064 的决策触发来源 = pi-pair 开发会话（另一 pi 实例，ctx_knowledge/Q-A-D 设计讨论），非本会话；D-063 为唯一确认归属本会话的条目；该 4 条本身有效（设计讨论真实发生），但溯源语境需按此修正
- Rationale: append-only 链不修改历史条目，补标注条目保持溯源诚实；与 D-065 隔离修复配套（新 runId 标记止损未来数据，本条目追溯旧数据）；四条的决策内容不因来源会话而失效，仅"本会话提出"的隐含语境需修正
- Alternatives: 删除/回退该 4 条（否决：设计讨论真实有效、D-060/D-062 与后续决策自洽）；改写历史条目加注（否决：违反 append-only）
- Confidence: high（三次独立 reviewer + L0 审计者交叉核实同一结论）
- Date: 2026-08-10T17:00:00.000Z
