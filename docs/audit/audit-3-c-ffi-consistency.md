# GOOSE-PDR.md 对抗性审计 #3：C FFI 设计与整体文档一致性

- 审计对象：`C:/Users/Nuctori/goose/GOOSE-PDR.md`（Draft v0.2，单文件，无配套代码）
- 审计范围：(1) C API 可用性与安全性（零宏承诺、dtor/root 注册、逃逸面、线程模型）；(2) PDR 内部一致性（G1-G8 验收口径、§10 审计记录残留）；(3) 命名/概念体系自洽性与 Rust 生态术语冲突
- 上下文文件缺失说明：任务指定的 `C:\Users\Nuctori\plan.md` 与 `C:\Users\Nuctori\progress.md` 均不存在（ENOENT），无法对照；本报告仅基于文档全文与任务背景核对
- 结论摘要：**1 Critical + 5 High + 4 Medium + 5 Low**；4 组「通过」

---

## 一、通过项（明确确认）

| # | 检查点 | 结论与证据 |
| --- | --- | --- |
| P1 | **零宏承诺（形式成立）** | §6.2 C 示例全为函数调用，无宏；§5.3 的 `__attribute__((cleanup))` 是 GCC/Clang 编译器扩展而非宏；§9 R3 的未来加固（灰名单 abort / 句柄间接化）亦不含宏。G1 验收口径「C 侧零宏、纯函数 API」在文档层面成立。附注：cleanup 属性仅 GCC/Clang，MSVC 不可移植（见 ME-3/LO-4） |
| P2 | **G2/G3/G4(Rust)/G5/G8 目标-验收口径自洽** | G2「独立堆/可命名/可隔离/一键销毁」↔ §5.1 mmap 堆 + `Nest::new("game")`/`gn_nest_new("parser",0)` + 地址区间隔离 + destroy；G3 零侵入 ↔ §6.1 普通 struct 无 derive；G5 外部驱动 ↔ §4.1/§5.4/§5.5 + M4（Drop=destroy 仍由用户代码触发）；G8 ↔ §5.4/5.5 drop_fn + H1 显式 dtor |
| P3 | **§10 审计记录与正文的处置映射基本一致** | C1↔§5.2、C2↔§6.1、H1↔§6.2、H2↔§6.2/§9 R5、H3↔§5.6（slot→(addr,generation)）、M1↔§5.1/5.4（保序 Vec）、M2↔§8.3（分代）、M3↔§8.3（小对象池）、M4↔§5.5（Drop=destroy）、M5↔§5.1（元数据进对象头）。H3 闭环方向正确：Handle `(addr,generation)` 与「按地址定位」的保守 GC 语义自洽 |
| P4 | **命名/概念体系自洽** | GOOSE 双语义（字面层 G-O-S/E 缩写 = 语法；意象层 鹅/Nest/巢沿/离巢/拆巢）自洽；Nest 家族（Nest/nest_scope!/nest.alloc/collect/destroy）一致；`gn_` 前缀区分度好；「语义真空层」「户籍表」隐喻全文一致；§7 诚实边界表与 §9 风险表映射正确（R5↔H2、R6↔H1） |

---

## 二、分级发现表

### Critical

| ID | 发现（证据） | 影响 | 修复建议 |
| --- | --- | --- | --- |
| CR-1 | **C 侧 Handle 无消费路径 + 跨 collect 存活性契约缺失**。全文 C API 无 `gn_import`/handle 解引用函数（§6.2 示例 `gn_handle_t h = gn_export(...)` 之后 h 从未被使用；§8.2 P1「gn_ 前缀全套」未含 import；任务给定的 API 清单同样无）。§4.2/§5.5 声称 Nest 含「Handle 表」，但 §5.3 的 Root 定义只有「scope 内 GC<T> 局部变量 + Handle 导入」——表既不参与 mark 也无插入/删除 API，是死组件。§5.6 的 ABA 防复用论证（「对象被 sweep 回收后地址复用，generation 递增 → 旧 Handle 自动失效」）暗示 handle 预期跨 collect 使用，但没有任何机制让导出对象跨 collect 存活（Handle 不 pin、C 侧无 import 故无法再入根、cleanup 属性不适用于全局/静态变量故全局根无注销路径）。C 示例中 scope exit 后 doc/node 失去唯一根，下一次 `gn_nest_collect` 即回收，h 永久失效 | G1「Rust + C 双端可用」与 G7「只有 Handle<T> 能跨出边界」在 C 侧无法成立；Handle 要么永久 pin 对象（若把表当根，则无失效 API → 泄漏），要么必在下次 collect 失效（C 侧无任何用途）。C 侧 Handle 是单向死票 | ① 定义 C 侧导入函数 `gn_import(nest, h) -> gn_ptr_t`（带 magic+generation 双重验证，镜像 Rust `nest.with`）；② 显式裁定 Handle 表是否参与 mark：若参与，必须配套 `gn_handle_invalidate`/`Handle::invalidate` 防永久 pin；若不参与，需明文规定「导出对象跨 collect 存活条件」（如：对象须在 scope 外重新 root）；③ §5.3 的 Root 定义应写明导入期再入根语义 |
| HI-1 | **Rust 侧生命周期保证与示例自相矛盾**。§6.1 示例调用 `nest.alloc(...)`（alloc 挂在 Nest 上），而 §5.7 宏围绕 `$nest.enter()` 返回的 guard 构建。若 `alloc(&self)` 的 `'scope` 借用 `&nest`，其生命周期覆盖整个函数体而非宏块——§6.3 首行「GC<T> 逃逸出 nest_scope! → ❌ 编译错误（生命周期不足）」不成立，GC 可被宏返回值带出；若 alloc 挂在 guard 上（`__scope.alloc`），则 §6.1 示例写法错误。两种读法无法同时自洽 | G4 验收「GC 引用只能在 scope 内使用（生命周期保证）」是否成立取决于 alloc 的接收者，文档未定；按 §6.1 字面实现则 G4 的类型保证落空 | 明确 alloc 的接收者：推荐挂在 scope guard 上（示例改为 `__scope.alloc`），使 `'scope` 借用 guard、随宏块结束而终结；或在 §5.7 说明宏如何把 guard 生命周期绑定到 body 返回值上 |
| HI-2 | **G7 验收口径与 §9 R3 矛盾**。G7 验收「只有 Handle<T> 能跨出边界，代际验证防 ABA」；但 §9 R3 明言 C 侧「gc_alloc 返回指针在 scope 外逻辑失效」且防护（灰名单 abort / 句柄间接化）为「后续加固」、不在 MVP。§6.3 也承认 Rust 侧 `as_ptr()` 可绕过 | C 侧裸指针（`gn_ptr_t.ptr`）可任意跨边界且无运行时防护，G7 的「只有 Handle 能跨界」对 C 侧为假；验收口径与设计现状不符 | 将 G7 验收口径限定为「Rust 侧类型保证 + C 侧命名约定/句柄间接化（P1/P2）」；或把 C 逃逸防护（至少灰名单 abort）提入 MVP |
| HI-3 | **C 侧 Root 生命周期 API 不完整**。§5.3 只给 `gn_root_register` + `__attribute__((cleanup))` 自动注销；§6.2 示例中 `gn_root_t tmp = gn_root_register(&doc)` 没有对应注销（cleanup 属性在示例中未出现，且 GCC cleanup 仅适用于自动存储期变量——全局根无注销路径）。未定义：(a) `gn_alloc` 结果是否自动入根（若自动，tmp 登记 doc 即冗余；若不自动，C 用户必须为每个对象显式登记，示例仅登记了 doc）；(b) 根槽是注册时快照还是 mark 时活读（若快照，C 变量被改写后旧对象永久 pin）；(c) `gn_scope_exit` 是否批量注销本 scope 内注册的根 | 按文档字面实现，示例中的 tmp 根永久悬挂 → doc/node 永久保留（泄漏）或语义随实现漂移；C 用户无法写出可预测的 root 生命周期 | ① 补齐 `gn_root_unregister`（与 register 成对），并把 cleanup 用法示例写入 §6.2；② 明文规定「gn_alloc 是否入根」与「根槽活读语义」；③ 定义全局/静态根的显式注册-注销模式 |
| HI-4 | **C1 修复机制未完全闭环（T 内部 padding 仍是 UB 面）**。§5.1/§5.2 声称「先 `write_bytes(0)` 零填充整个分配块、再 `ptr::write` 写入 T ⇒ padding 为确定值」。但 `ptr::write` 是整值按位拷贝（等价 memcpy size_of::<T>() 字节），会把**源结构体值内部的 padding**（`Player { name, hp, weapon }` 中 hp 与 weapon 之间的字节，来源不确定/未初始化）拷入堆，覆盖掉刚才的零填充——即 T 内部 padding 并非确定值。保守扫描（§5.3 逐字读 payload）仍会读到未初始化字节，恰是 C1 声称消除的 Rust UB（Miri 报错、优化器可静默利用） | 唯一 Critical 修复（C1）按文档描述不能兑现其保证；扫描路径重新暴露 UB | ① ptr::write 后按已知 size/align 对 T 的 padding 区重新清零；② 或改为零化目的区后逐字段写入；③ 或将「T 内部 padding」明确列入 §7 风险面并接受（保留误标上界分析） |
| HI-5 | **§5.3 mark 伪代码缺「已标记则跳过」且递归深度无界**。伪代码「验证通过 → 递归 Mark」无 visited/mark 位检查（mark(u8) 位只在 sweep「重置」被提及，mark 时是否 set-and-check 未写明）；G6 验收「mark 正确识别环」依赖该检查。且递归实现无显式 mark 栈（Boehm 用显式栈）：深对象图（长链表/深树）在 8MB 栈上约几万层即栈溢出 | 按伪代码字面实现：环 → 无限递归；深图 → 栈溢出 abort。G6 验收悬空 | 伪代码补「已标记则返回」；实现用显式 mark 栈（或用迭代 + 自管理栈）替代递归，深度无界 |

### Medium

| ID | 发现（证据） | 影响 | 修复建议 |
| --- | --- | --- | --- |
| ME-1 | **§10 审计计数与表不符**。文档头部「审计 | v0.2 经对抗性审计：1 Critical + **2 High** + 5 Medium 全部闭环（§10）」；但 §10 表列出 C2/H1/H2/H3 共 **4 个 High**。表内各 ID 处置映射均正确，唯独汇总计数错误 | 审计记录可信度受损（宣称的审计结论与自身表格矛盾） | 头部计数改为「1 Critical + 4 High + 5 Medium」 |
| ME-2 | **残留旧设计术语与「最终命名表」矛盾**（修订遗漏，正是 §10 未清扫的部分）：「岛堆/Island」——§5.3「落在**岛堆**地址区间」、§6.1 注释「**Island** 扫描时会扫到其内部指针」、§8.4「Phase 1：**GC Island** 核心」；旧 API 名——§9 R3「**gc_alloc** 返回指针」（应为 gn_alloc）；风格不一致——§8.2「**GcStr**」（小写 c，与全文档 `GC<'scope,T>` 大写风格冲突） | 与 §3.2「最终命名表」、文档头「命名体系 | 最终命名表」冲突；读者易混淆新旧设计 | 统一替换为 Nest/gn_ 体系；GcStr 改 `GCStr` 或说明与 GC 的关系 |
| ME-3 | **C 侧线程契约缺失**。§7 仅一行「MVP 单线程，每线程独立 Nest；多线程延后」；§6.2 C API 层无任何线程约束声明。Rust 侧靠 `RefCell`（!Sync）编译期强制单线程，C 侧无对应编译期保护，gn_nest/gn_scope 跨线程使用即数据竞争（TLS ScopeStack vs 显式 gn_scope_t* 的语义也未对齐） | C 用户无从得知「一个 Nest 只能被一个线程使用」的硬约束；跨线程 = 未定义行为 | 在 §6.2 开头加「Nest/Scope 非线程安全，一个 Nest 限单线程」的显式契约；文档化 TLS 与显式 scope 的关系 |
| ME-4 | **C API 错误约定与签名细节缺失**：无错误返回约定（gn_export/导入失败/分配失败是 NULL 还是 abort？Rust 侧 `import()` 返回 None，C 侧对应物未定义）；`gn_nest_new("parser", 0)` 第二参数无定义；`document_dtor` 签名（`void(*)(void*)`?）未定义；`gn_alloc` 无对齐参数（`_Alignas(64)` 类型会破坏 16 字节对齐假设）；`gn_export` 是否要求活动 scope 未说明 | C 用户无法写出健壮代码；对齐假设（§5.3「对齐 16 字节」）与 C 类型需求可能冲突 | 在 §6.2 补错误约定表、参数/返回类型签名、对齐策略说明 |
| ME-5 | **C 侧逃逸面仅在风险表认账，无任何可用缓解**（与 HI-2 互补）：§9 R3 的「灰名单 abort / 句柄间接化」未进 §8 路线图任何 Phase；§6.3「靠命名约定」的表述表明 C 侧安全完全依赖用户自律 | C 侧 UAF 高发面无工程缓解，且无时间表 | 在 §8.2 P1 的 C FFI 条目下挂 R3 的灰名单/间接化实施项，给出优先级 |

### Low

| ID | 发现（证据） | 影响 | 修复建议 |
| --- | --- | --- | --- |
| LO-1 | §9 R4「量化上限见 §8.3 分代」——§8.3 只有「缓解 mark STW 停顿」无任何量化；§9 编号乱序（R1,R2,R3,R4,**R6,R5**） | 引用落空；编号轻微混乱 | 改为「缓解见 §8.3」；R5/R6 对调序号 |
| LO-2 | M4（`Nest: Drop = destroy`）仅覆盖 Rust；C 侧忘记 `gn_nest_destroy` 无任何兜底（§5.5 未提 C 侧） | C 侧静默泄漏路径未被文档承认 | 在 §5.5 或 §7 补一行「C 侧无 RAII 兜底，gn_nest_destroy 为用户责任」 |
| LO-3 | 引用精度：§5.1「解决 String/Vec 泄漏的关键（见 §5.5）」——drop_fn 同样用于 §5.4 sweep；§4.1 图例对象头写「magic + drop_fn + gen」省略 size/mark | 轻微引用不全（图例可视为简化，可接受） | §5.1 改为「（见 §5.4/§5.5）」 |
| LO-4 | C 侧无 RAII：忘 `gn_scope_exit` / 函数早退 → scope 泄漏；`gn_nest_destroy` 时仍有活动 scope 的行为未定义 | 靠用户纪律；与「零宏」附带 GCC/CLang 扩展依赖同属 C 侧工具链负担 | 文档化 scope 泄漏后果与销毁前必须 exit 的约束；注明 MSVC 无 cleanup 支持 |
| LO-5 | 命名与生态冲突（Note 级）：`GC<'scope,T>` 与 `gc-arena` 的 `Gc<'gc, T>` 形状雷同（生命周期标签 + Gc 名），用户易混；`Handle<T>` 为生态泛用名（tokio/wasmtime 等均有）；`GcStr` 与全文档 GC 风格不一致 | 认知混淆风险，不构成设计错误 | §4.1 分界表补一句与 gc-arena 的对照；术语表统一 GcStr |

---

## 三、残留风险（本审计未覆盖/无法验证）

1. **无代码实现**：C FFI（P1）尚未落地，「零宏、纯函数」与 API 完整性只能在头文件实现后实测；C1 的 padding 问题需 Miri/测试验证（文档级审计只能论证机制）。
2. **C 侧 Handle 存活性为开放性设计问题**：若最终裁定 Handle 表参与 mark，必须同时引入句柄失效/数量上限策略，否则泄漏——本报告建议两条路线，需设计者拍板。
3. **线程模型**：若未来做「每线程独立 Nest + 跨线程 Handle」，需重新设计 Handle 的 nest_id 校验与 Send/Sync 标记；当前 PDR 的 MVP 单线程立场与之兼容但不覆盖该演化路径。
4. **文档为 Draft v0.2**：§9 的 R3/R4 表述显示 C 侧加固与性能量化均未收敛，属正常 PDR 状态，但 G1/G7 的验收口径应按 HI-2 修正后再进入下一版。

---

## 四、总评

文档在「保守扫描 + 零填充 + drop_fn + (addr,generation) Handle」主线上自洽度高，§10 与正文的映射基本干净，命名体系（除 Island/gc_alloc 残留）统一。主要问题集中在 **C 侧边界故事的完整性**：Handle 无消费路径、Root 生命周期无闭环、存活性契约缺失——三者叠加使「Rust + C 双端可用」目前只是名义承诺。Rust 侧则有 alloc 接收者未定导致 G4 生命周期保证存疑、C1 机制描述与实际拷贝语义不符两个实质缺口。建议下一版（v0.3）优先裁决：alloc 接收者、Handle 表角色、C 侧 import/unregister API 三件事。
