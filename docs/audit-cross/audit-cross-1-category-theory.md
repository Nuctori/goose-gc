# GOOSE 抽象结构审计（范畴论框架）— audit-cross-1

- 范围：D:/goose 全仓（src/ 8 文件、derive/、tests/ 8 文件、benches/、docs/GOOSE-PDR.md）
- 方法：只读审计。逐文件读源码 + 复跑 `cargo test`（全绿）+ Miri(Tree Borrows) 复测 basic（8/8 通过，仅 strict-provenance 警告）与 p2（复现 README 声明的「read forbidden」）+ 临时 crate 编译验证 safe-code UB 可达性
- 视角：范畴论结构映射 + 抽象泄漏扫描。问题：函子/单子性、forgetful functor、Island 组合性、trace vs 保守扫描、抽象泄漏
- 结论：**无 Critical**；High ×2、Medium ×4、Low ×6；12 项通过

---

## 1. 范畴论结构图（组件 ↔ 数学对象）

```
┌─ 外部世界（资源语义范畴 Res：谁分配、谁释放、何时回收）──────────────┐
│  Nest (nest.rs)        ← 对象：范畴 Isl 的对象（Isl 是离散范畴：      │
│                          nest_id 校验拒绝跨岛 Handle → 岛间无态射）   │
│  collect()/destroy()   ← 外部驱动态射 Res→Res（IO 效果；&mut self     │
│                          编译期禁止巢内触发 = 态射不可从内部合成）     │
│  Handle<T>             ← U∘F 的边界对象：forgetful 输出（类型 T）+    │
│                          资源坐标 (nest_id, addr, generation)        │
│                          = 「概念 × 资源」混合体（地址泄漏，见 §6 H-4）│
│  Root / pins           ← Res→Isl 的额外根注入（Γ 的种子扩充）         │
├─ 真空层（字面语义范畴 Lit：只谈概念）───────────────────────────────┤
│  ScopeGuard (scope.rs) ← 自由代数的生成上下文（词法边界；guard drop   │
│                          注销 Root = 上下文出栈）                     │
│  alloc: T → GC<'a,T>   ← 自由构造的 unit η（free object over T）      │
│  GC<'a,T> (gc.rs)      ← 恒等函子的 Church 编码：                      │
│                          with: GC→∀R.(T→R)→R（codensity；无 map，     │
│                          刻意非 Functor 实例，见 §2）                  │
│  对象图                ← 后继函子 Γ 的 coalgebra（对象生成引用边）     │
│  mark (scan.rs)        ← lfix Γ（最小不动点 / 初始代数；迭代栈实现）   │
│  sweep                 ← 补集消除（最大不动点对偶；存活表权威）         │
│  Trace / trace_fn      ← 精确边函子 F_exact；保守逐字扫描 = F_cons；    │
│                          α: F_exact ⇒ F_cons 自然单态射（包含）；      │
│                          混合 mark = 按对象取截面（§5）                │
└──────────────────────────────────────────────────────────────────────┘
核心关系：export: GC→Handle（总态射，split mono）与 with: Handle⇀GC
（部分态射，部分左逆）构成 Set_⊥（偏映射范畴）中的 section-retraction 对
（§2 详析）。
```

## 2. (1) GC 的函子性/单子性；export/import 构成什么关系

**答案：GC 不是（也不需要是）monad；export/with 是偏映射范畴中的 section-retraction 对，Handle 是 GC 的 retract（=「弱引用+验证」的标准范畴形态）。**

- **对象层函子性成立**：`GC<'a, ·>` 在 T 上协变（`ptr: NonNull<T>` 提供协变，gc.rs:20）、'a 上协变（`PhantomData<&'scope ()>`）。`Handle<T>` 同样协变（`PhantomData<T>`，handle.rs:10）。
- **态射层刻意缺失**：全库**无 map**。访问接口 `with: &GC<T> → ∀R. (FnOnce(&T)→R)→R`（gc.rs:30-38）是恒等函子的 Church 编码（codensity monad of identity）。因此「GC 是 monad 吗」的诚实答案是：**在 Church 编码下是平凡的恒等 monad，结构内容为零；真正的 monad 性在外部驱动端**——外部程序对 collect/destroy 的顺序组合才是（IO 式）单子序列。若强行要求 `map`，会破坏「GC 唯一身份/零 Copy」不变量（LW-2），故缺失是设计使然，不是缺陷。
- **export: GC→Handle 与 with/import: Handle⇀GC（部分态射）**：
  - `export` 总（GC 活则导出必成，gc.rs:74-80）；`with` 部分（collect 后返回 None，nest.rs:401-407）。
  - `export ∘ with = id_Handle`：with 重建的 GC 携带相同 (nest_id, addr, generation)，再 export 得相同 Handle 值（Handle 是 Copy 数据）——**精确恒等**（数据层）。
  - `with ∘ export ≈ id_GC`：仅在对象存活域上成立，且只到身份数据 (id, addr, gen) 的观测等价（返回的是新 Rust 值，pin 语义不同）。
  - ⇒ 在范畴 **Set_⊥**（类型与偏函数）中：export 是 **split mono**（右逆 = with 在定义域上），with 是**部分 split epi**；`Handle ≅ im(export)`。即 **Handle 是 GC 的 retract**，而弱引用的「验证」协议（nest_id/存活表/magic/generation 四重校验，nest.rs:397-414）就是这个 retraction 的**幂等核**。它同时是偏序意义下的 **Galois connection**（Handle 验证偏序 ⊑ GC 活对象子集）。
  - 实证：`free_list_reuse_invalidates_old_handle`（p1.rs:9-26）验证幂等核——地址复用+generation 递增后旧 Handle 失效、新 Handle 有效；`with_reentrant_two_handles`（p1.rs:160-175）验证 with∘export 在存活域上可再复合。

## 3. (2) 语义真空层 = forgetful functor？

**答案：是。U: HeapGraph → TypeWorld 忘掉引用图/分配策略/生命周期，保留身份与类型；但边界对象 Handle 泄漏资源坐标，真空不是真空（刻意泄漏，见 H-4）。**

- **忘掉的**：引用图（外部看不见边，只能嵌套 with 访问）、分配策略（bump/free-list）、生命周期（Handle 弱引用）。
- **保持的**：对象身份 (id, generation) —— Handle 验证的锚；类型 T；payload 字面语义（字节级，见下）。
- **结构**：`alloc: T→GC` 是自由构造 unit（Lit 范畴的 free object over T）；mark/sweep 是后继函子 Γ(X) = roots ∪ edges(X) 的**最小不动点**（mark = lfix，初始代数）与补集消除（sweep = 最大不动点的对偶补，存活表权威 H-5）。对象图是 Γ-coalgebra。
- **Island 内外结构保持/丢失的精确表述**：`U∘F = GC ≠ id`（GC 带运行期身份）且 `F∘U = with∘export` 只在存活域为恒等 ⇒ 这不是 equivalence，是**coreflection/部分伴随**——正是「弱引用+验证」的范畴论位置。**无 compaction**（对象不可移动）使 U 的像（地址）稳定，这是保持结构的必要条件（PDR §7）。
- **泄漏（本问题的关键抽象泄漏）**：Handle 携带 `addr`（内存地址 = 资源语义坐标）。「巢内只谈概念，巢外只谈资源」在 Handle 上真假参半：Handle 是概念（T）×资源（addr, gen）的**混合体**。地址泄漏是弱引用验证的必然代价（H-5 需要 addr 定位），属**刻意泄漏**——但「真空」的营销叙述应明确：边界对象不是纯概念，而是带资源指纹的概念（见 H-4 建议）。

## 4. (3) 组合性：Island 的 product/coproduct；Handle 复合

**答案：Isl 是离散范畴（coproduct = 平凡不相交并，product 不存在）；Handle 岛内顺序复合正确保持（结合的部分幺半群，非交换），跨岛复合被禁用且因此安全。**

- **Product/coproduct**：两 Island 不相交独立（各自 mmap 堆），外部驱动持有两者 = 平凡的 **coproduct**（不相交并）。**product 不存在**：无跨岛共享对象、无跨岛引用边——`with` 首条校验 `handle.nest_id != self.nest_id → None`（nest.rs:401，HR-3 强制）。Isl 离散 ⇒ 余积=积=不相交并，范畴结构平凡。
- **Handle 复合的正确性**：
  - 岛内顺序复合 `with(h1); with(h2)`：三段式（校验/登记后释放内部借用，nest.rs:397-431，HI-A）+ 引用计数 pin ⇒ **结合**（测试 `with_reentrant_two_handles` 实证嵌套三层）。
  - **非交换**：同对象 with+with_mut 顺序反了 → 运行期借用标志 panic（`concurrent_access_panics` 实证）。复合是**部分幺半群**：定义域由借用状态（borrows map）运行期决定。
  - 跨岛复合 `nestA.with(&hB)` → None。**组合正确性平凡成立**——因为没有任何共享状态、没有任何跨岛全局不变量需要维持。这是设计的优点（无需全局 GC）也是结构性选择（无跨岛引用 = 不能表达「两岛共享子图」，README 以「阶段性任务堆」承认）。
- **结论**：组合正确性**保持**（每个 with 独立验证，复合 = 独立验证的串接，无增量不变量），代价是无跨岛 morphism。合成两个 Handle 访问「不破坏正确性」是**结构性保证**（离散范畴无需复合律），而非巧合。

## 5. (4) trace（精确遍历）与保守扫描：同一结构上的两种 transform

**答案：两个边发现函子 F_exact（Trace impl）与 F_cons（逐字扫描）之间存在自然单态射 α: F_exact ⇒ F_cons（包含）；混合 mark 是扫描函子的按对象截面。关键：α 的单射性（精确 ⊆ 保守）机器可验证，但「精确 = 真引用」不可验证——两路径失败方向对偶。**

- **α 的存在**：`GC` 的 `addr` 字段（gc.rs:19）是 16 对齐、位于堆区间、命中存活表的地址 ⇒ 保守扫描的候选字三验证（scan.rs:52-72）必报。精确边 ⊆ 保守边。α 是**包含**（monic），精确路径是保守路径的**子函子**。
- **混合路径 = 截面**：`hdr.trace_fn` 存在则走 F_exact，否则 F_cons（scan.rs:45-50）——按对象选择的两个函子的分片。`traced_and_conservative_coexist`（p2.rs:33-56）实证两路径同一次 collect 内各自生效且交叉可达正确（保守对象经裸指针指向 traced 对象）。
- **忠实性条件（本结构的命门）**：`unsafe impl Trace` 是用户义务。α: F_exact ⇒ F_cons 的 monic 性自动成立，但 **F_exact = 真引用函子**（free theorem / naturality）只在 Trace impl 忠实时成立——用户写错/漏写字段，α 的等式断在 F_exact 一侧（保守一侧自动保持超集）。**失败方向对偶**：
  - 保守路径：过保留（误标 → 泄漏，安全侧；leak_report 观测）
  - 精确路径：过回收（漏边 → 存活对象被 sweep → UAF/堆损坏，危险侧）
  - 保守路径的证明义务在算法（构造性超集）；精确路径的证明义务在用户（unsafe impl，无线性/穷尽检查）。这是本系统唯一的「证明义务从算法迁移到用户」的点，也是 §6 H-2/H-3 的根。

## 6. (5) 抽象泄漏分级发现

### Critical
无。保守路径 + C 侧注册表守卫 + destroy 幂等构成的多层防护经测试/Miri 实证健壮。

### High

- **H-1｜Rust 侧 `Root` 破坏 destroy 守卫定律 → safe-code UAF**（nest.rs:536-541, 582-586）
  - `Root` 持 `*const Nest` 裸指针，`Drop` 直接 `(&*self.nest).unpin_id()`——**无 alive 检查、无注册表**。安全代码可写出：`let r = nest_scope!(..., |s| { let gc = s.alloc(1u64); nest.root(&gc) }); drop(nest); drop(r);`——`Root::new` 不借用（root() 返回无生命周期类型），`drop(nest)` 合法，`drop(r)` 解引用已释放内存 = **safe-code UB**。已用临时 crate `cargo check` 实证可编译（仅 unused_mut 警告）。
  - 结构性断裂：系统其余所有边界（with/collect/alloc/import/C 侧 gn_root_register）都有 `is_alive`/注册表守卫（MD-2），**唯独 Rust Root 无**——C 侧 `gn_root_unregister` 尚检查 `is_alive`（c_api.rs:340-348），Rust 侧反而裸解引用，**守卫不对称**。文档注释写明约束（「r 存活期间 Nest 必须存活」），但 safe code 无任何强制。
  - 建议：`Root` 改持 `&Nest` 生命周期（与 GC 同级），或 `unpin_id` 前 `is_alive()` 检查 + `try_borrow`（destroy 路径下 skip 合法——对象已亡，pin 表已清）。

- **H-2｜`#[derive(Trace)]` 静默漏边 → 精确路径 UAF 级**（derive/src/lib.rs:48-52, 68-70）
  - `collect_visits` 对不认识的字段类型 `_ => {}` **静默跳过**，无编译错误、无警告。支持清单（GC/Option<GC>/Vec<GC>/*mut）之外的一切 GC 容器——`Box<GC<T>>`、`HashMap<_, GC<T>>`、`Rc<GC<T>>`、元组字段等——边被丢弃。结果：父对象（traced）存活、子对象被 sweep、父内 `Box<GC<C>>` 成为陈旧引用；用户 `gc.with_mut` 会写已回收/已复用的内存 → **堆损坏**（保守路径下同样场景由逐字扫描自动兜底）。
  - 结构性缺陷：精确函子 F_exact 只在「derive 支持的字法」子范畴上有定义，**定义域外静默退化为空函子**（比「保守」更差：保守至少是超集）。README 列了支持清单，但 derive 无任何拒收机制。
  - 建议（择一）：(a) derive 对未识别类型 emit `compile_error!`（宁可拒绝，不可静默）；(b) 至少对 `Box`/`Rc`/`HashMap` 等已知容器生成警告；(c) 文档把「不支持类型 = 边丢失 = 用户责任」从角落提升为显式契约。

### Medium

- **H-3｜精确路径缺 generation 校验，验证强度弱于 Handle**（trace.rs:38-58）
  - `GcVisitor::push_addr` 只验 16 对齐 + 堆区间 + 存活表 + magic，**不看 generation**（GC 结构体里有 generation，visit 只传 addr）。陈旧 GC 字段（子对象已 sweep、地址被新对象复用）会把**新对象**误报为边 → 保留错误对象（泄漏方向，不 UAF，但与 Handle 的 (addr+gen) 校验不一致）。「精确遍历」名不副实：是字段级精确、身份级保守（退化为 α 的保守侧）。
  - 建议：`visit` 传 `(addr, generation)`，`push_addr` 增 generation 比对（GC 字段自带的 gen 与 hdr.generation 一致才压栈）——一行级改动，把精确路径的身份语义补齐。

- **H-4｜字节级初始化约束需外部知识维持；README 头部示例自走风险路径**
  - `alloc` 整值拷贝（nest.rs:281-287）传播源值未初始化 padding；`alloc_with`（零填充+逐字段）是推荐路径。但 README 头号示例 `Node { val, next: Option<*mut Node> }` 用 `scope.alloc(...)`（整值路径），tests/basic.rs、p1.rs `cycle_then_reuse` 同款——即**文档示范与文档约束（「须字节级初始化」）自相矛盾**。本机实测：`Option<*mut T>` = 16B（niche 已移除，README 声称属实），`Node{val,next}` = 24B 含 4B padding；Miri 复测 basic 8/8 通过（padding 拷贝未触发报错，约束目前是前瞻性护栏而非现行违规）。无编译期/运行期强制——forgetful functor 的字节级良定义完全依赖用户纪律。
  - 建议：README 示例改 `alloc_with`；`alloc` 文档标注 `#[deprecated]` 或至少在文档显著位给出 padding 类型检查清单。

- **H-5｜destroy 后 Rust 侧行为与 MD-2 契约不一致**（nest.rs:251）
  - PDR §5.5/README 承诺「destroy 后任何方法返回 Err/None」；实际 `Nest::alloc*` 在 destroyed 后 **panic**（`assert!(!inner.destroyed)`）；`root()` 无 alive 检查（会登记幽灵 pin）；`live_count/leak_report` 正常返回（无害）。C 侧（c_api.rs:227-236 等）全部 `is_alive` 守卫返回 NULL，Rust 侧不一致。Rust 侧可用 safe 序列 `destroy(); nest_scope!(nest, |s| s.alloc(1))` 触达（&mut destroy 结束、&self enter 合法）。
  - 建议：统一为「destroyed ⇒ 所有入口 no-op 或返回 None」；alloc 无返回值可用时至少把 assert 换成文档化的 panic 类型并同步 PDR。

- **H-6｜`GC::drop` 的 try_borrow 静默跳过编码了未类型化的全局不变量**（nest.rs:526-530）
  - `drop_root_id` 用 `try_borrow_mut`，失败（sweep/destroy 的 drop_fn 内嵌 GC 字段被 drop）时静默跳过 root 注销。**当前正确**：RefMut 仅在 collect/destroy 全周期持有（nest.rs:382-384），此时被 drop 的对象必然不可达，跳过无害；且 scope 借用检查保证 sweep 时无 scope root 存活。但正确性依赖「RefMut 永不被用户代码路径持有」这一**非类型化**全局事实——未来若 with 闭包在 RefMut 下执行（如为支持 while 内 collect 改动三段式），跳过会静默破坏 Root 集。
  - 建议：在跳过分支加 `debug_assert!(inner.destroyed || 正在 sweep)` 式可观测断言，把不变量至少钉到调试层。

### Low

- **L-1｜borrows map 条目永不删除 → 元数据单调增长**（nest.rs:106-127）：`end_borrow` 递减到 0 不移除条目；id 单调递增不复用 ⇒ 每 churn 周期累积。destroy 才清。元数据级泄漏，无内存安全影响。建议归零即删。
- **L-2｜leak_report 对 traced 对象不计数**（scan.rs:45-50）：混合路径下 words/candidates/edges 统计只反映保守对象，误标观测对精确对象失明。
- **L-3｜文档漂移（PDR vs 实现）**：PDR §5.7 写 `enter(&mut self)` 排他 + TLS ScopeStack，实现是 `enter(&self)` 共享借用 + guard 内 Vec（scope.rs:13-17，嵌套 scope 是 P1 特性，PDR 未同步）；README/PDR 标「Header 40B」，代码 56B（header.rs:26-30 注释自述，nest.rs:26 仍写 40）。README 说「Miri 32/32」，实测 basic 8/8 + 全仓 32 项自洽，但 p2 明确排除——措辞可加「（不含 p2 traced 路径）」。
- **L-4｜`Handle::raw()` 截断碰撞**（handle.rs:15-21）：addr 高 32 位被截断，64 位地址空间下（mmap/VirtualAlloc 高位地址）不同对象可产出相同 raw；跨巢同 (gen, low32) 亦碰撞。诊断用途已注明（P1 定案二进制格式），MVP 可接受。
- **L-5｜Miri strict-provenance 警告**：`header_of`/`header_of_mut` 的 int-to-pointer 转换（header.rs:59-69）在 Miri 下产生 provenance 警告（复测实证）。保守 GC 的地址定位本质与 strict provenance 相悖——文档化即可，但「零 UB」叙述应注明是 TB 模型下、含 provenance 警告。
- **L-6｜精确路径零抽象机覆盖**：CI Miri 明确排除 `--test p2`（.github/workflows/ci.yml miri job），复测确认 p2 在 TB 下 `read forbidden`。README 已如实声明，但「精确路径正确」目前**无任何 Miri 背书**——H-2/H-3 的修复建议同时就是补 Miri 覆盖的前置。

## 7. 通过项（明确）

| 项 | 证据 |
| --- | --- |
| section-retraction 恒等律（with∘export、export∘with 幂等核） | p1.rs:9-26 free_list_reuse / with_reentrant_two_handles（p1.rs:160-175） |
| 弱引用验证四重校验（nest_id/存活表/magic/generation）完整且顺序正确 | nest.rs:397-414（先存活表后读头，LW-3） |
| mark = lfix Γ 正确（环、根集、pin 集、防环置位先行） | scan.rs:29-43；cycle_survives_collect / cycle_alive_while_rooted（basic.rs） |
| sweep 存活表权威 + generation 递增防 ABA | scan.rs:94-123；p1.rs:9-26 |
| with 三段式 + 引用计数 pin（HI-A 再入、HI-C 互不抹除） | nest.rs:397-431；c_api.rs c_root_survives_import_scope_exit |
| 混合路径截面共存正确（保守→traced 边交叉可达） | p2.rs:33-56 traced_and_conservative_coexist |
| 保守路径 Miri(TB) 洁净 | 本审计复测：`--test basic` 8/8 通过（仅 provenance 警告） |
| C 侧 destroy 后守卫（注册表 miss → 安全 no-op，MD-2） | c_api.rs c_scope_ops_after_destroy_safe |
| destroy 幂等 + Drop 兜底 + drop_fn panic→abort（HR-4） | nest.rs:385-398, 562-575；scan.rs:196-208 |
| 对象级借用（HR-1）运行期互斥 | basic.rs concurrent_access_panics |
| 组合律：岛内 Handle 顺序复合结合、非交换由借用状态定义 | p1.rs:160-175；basic.rs concurrent_access_panics |
| 分配尺寸/对象数 checked + u32::MAX 拒绝（HR-1/MD-4） | nest.rs:246-252；c_api.rs c_alloc_oversize_returns_null |

## 8. 残余风险

- H-1/H-2 是 safe-code 可触达的 UB/堆损坏面，修复前不建议对精确路径做生产承诺。
- 精确路径无 Miri 覆盖 + H-3 身份校验缺失，其「精确」声明目前是工程近似而非定理。
- 范畴结论依赖实现细节（三段式借用、guard 生命周期），PDR 文档与实现漂移（L-3）可能误导后续维护者引入破坏 H-6 不变量的改动。
- L0 复审注记：bench 单样本确证（benches/gc.rs 无迭代采样，CI 仅冒烟）——README「3.0M obj/s」等数字统计支撑弱，与链级复审判断一致；任务模板路径硬编码问题不在本仓范围，留主 agent 确认。

## 9. 范畴论结论一句话版

GOOSE 的抽象结构是「离散岛范畴 + 偏映射范畴中的 section-retraction（Handle = GC 的 retract）+ Γ 的最小不动点代数 + 精确/保守边函子间的自然单态射」；结构健康，唯二的结构性断裂是 Root 的守卫缺失（H-1）与精确函子定义域外的静默退化（H-2）——两者都是「证明义务外移但无检查」的抽象泄漏。
