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
