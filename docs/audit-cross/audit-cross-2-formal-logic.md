# GOOSE 形式逻辑 / 分离逻辑 / Hoare 逻辑正确性审计（audit-cross-2）

- 对象：`D:/goose`（GOOSE：Rust 保守式区域化 GC，Nest 隔离堆 + scope GC<'a,T> + Handle 弱引用 + pins 引用计数 + 对象级借用 + destroy 幂等 + 混合精确路径）
- 方法：只读审计。证据文件：`src/nest.rs`、`src/gc.rs`、`src/scan.rs`、`src/header.rs`、`src/handle.rs`、`src/scope.rs`、`src/trace.rs`、`src/c_api.rs`、`src/ffi.rs`、`derive/src/lib.rs`、`docs/GOOSE-PDR.md`（§5 机制 / §10 审计记录）、`docs/decisions/chain.md`（D-001..D-016）、`tests/*.rs`
- 说明：任务要求的 `C:\Users\Nuctori\plan.md` / `progress.md` 不存在（ENOENT），任务正文自足，直接执行。

记号约定：设 Nest N 的状态为
`S = (O, AI, II, R, P, B, F, D, H)`，其中
O = 存活户籍表（`objects`，保序）、AI = payload 起始 → 索引（`addr_index`）、II = id → 索引（`id_index`）、R = Root 集（`roots`）、P = pin 计数（`pins: HashMap<id, usize>`）、B = 借用标志（`borrows: HashMap<id, u8>`）、F = 空闲块表、D = destroyed 标志、H = 堆区间 `[base, base+cap)`。
对象 o 的头 `hdr(o)` 位于 `o.addr − Header::SIZE`。`hdr(o).gen` = generation，`hdr(o).mark ∈ {0,1}`。

---

## 1. 核心不变量（逻辑命题）

**I1 注册一致性（Registration）** — nest.rs:78-96, 308-326, 445-461
```
∀o ∈ O: AI[o.addr] = idx(o) ∧ II[o.id] = idx(o) ∧ hdr(o).magic = MAGIC
        ∧ hdr(o).gen = o.gen ∧ hdr(o).size = 块 payload 尺寸
AI 单射：∀o≠o' ∈ O: o.addr ≠ o'.addr（存活表中地址唯一 → 候选校验无歧义）
```

**I2 根集合包含（Root Inclusion）** — gc.rs:77-82, nest.rs:314-315, scope.rs:47-59
```
∀ 存活的 GC<'a,T> 值 g（Rust 栈上/经导出路径持有）: g.id ∈ R
GC::drop(g) ⟹ g.id ∉ R（drop_root_id，nest.rs:525-530）
ScopeGuard::drop ⟹ 本 scope 全部 id 从 R 移除（unregister_roots）
```
注意：R 只增不减的例外 = sweep/destroy 期间 GC 字段 drop 时 `try_borrow_mut` 跳过（见 §4.1 论证，语义无害）。

**I3 pin 计数守恒（Pin Conservation）** — nest.rs:403-441, 509-522, 536-537, c_api.rs:285-309
```
P[id] ≥ 0 恒成立；P[id] = 0 ⟺ id ∉ P
每次获得：with 校验通过 +1（nest.rs:424）、Root::new +1（nest.rs:536）、gn_import +1（c_api.rs:299）
每次释放：with 闭包结束（含 panic 路径）−1（nest.rs:436）、Root::drop −1、gn_scope_exit 对 scope.pins 逐一 −1
守恒：∀ 获得路径 ∃ 恰好一次释放路径（panic 由 catch_unwind 保证执行）
```

**I4 借用互斥（Borrow Mutex）** — nest.rs:115-136, gc.rs:44-67
```
B[id] ∈ {0,1,2}；B[id]=2 ⟹ 无其他借用；B[id]=1 ⟹ 只有读借用
begin_borrow(write) 前提 B[id]=0，效果 B[id]:=2（否则 panic，不创建 &mut）
begin_borrow(read)  前提 B[id]≠2，效果 B[id]+=1（否则 panic）
每次 begin 恰好配对一次 end（with/with_mut 的 catch_unwind 保证 panic 路径也 end）
```
注意：borrows 表**不在 sweep 清理**（scan.rs 无 borrows 操作）→ 被回收对象的条目残留（值 0），语义无害、内存有界累积（见 F-D）。

**I5 mark 有效性与存活表权威（Live-Table Authority）** — scan.rs:31-127
```
collect 后：O = {o | o 可达于 R ∪ P（mark 种子）} 的恰好一次扫描结果
sweep：∀o ∉ 标记集 → o ∉ O（存活表权威，H-5）；hdr(o).mark 复位（存活者）；逆分配序 drop 恰好一次；块入 F 且 gen' = gen+1
AI/II 重建为仅含存活者（rebuild_index）
```

**I6 Handle 弱引用有效性与 ABA 防护** — nest.rs:403-433, handle.rs, scan.rs:113
```
H = (nest_id, addr, gen) 有效 ⟺ H.nest_id = N.nest_id ∧ addr ∈ AI ∧ hdr(addr).gen = H.gen
（校验序：nest_id → addr_index 命中 → magic → generation，任一失败 → None）
无效化：t 时刻有效；t' > t 时对象被 sweep ⟹ 在 t' 无效
  ∵ sweep 从 AI 移除（存活表权威）+ 块 gen 递增（wrapping_add(1)，scan.rs:113）
ABA：地址复用后新对象 gen = 旧 gen + k（k ≥ 1；合并取 max）≠ 旧 gen → 旧 Handle 必被拒
```

**I7 destroy 后状态（Post-Destroy）** — nest.rs:388-398, 251, scan.rs:129-149
```
D = true ⟹ （堆区已 munmap，base = null；O=AI=II=R=P=B=F=∅）
所有入口 fail-closed：with/collect/root 返回 None/no-op；alloc 走 assert（见 F-E）
再次 destroy / Nest::Drop 兜底 → no-op（幂等，CR-1）
```

**I8 字节级初始化（Byte-Level Initialization）** — nest.rs:336-345, 168-215
```
Init(b) := 字节 b 在抽象机中有确定值
∀o ∈ O: ∀b ∈ [o.addr, o.addr + r8(hdr(o).size)): Init(b)   （r8(x) = (x+7) & !7）
建立：init_block 整块 write_bytes(0, total)（含 pad/header/payload）；alloc_with 逐字段写
保持：块在 sweep 前只读；复用前重新零填充
例外（carve-out）：alloc(val)/alloc_traced(val) 的 ptr::write 整值拷贝传播源值 padding（见 F-B）
几何事实：header_off + 56 ≡ 0 (mod 16) ⟹ 扫描区间 [payload, payload+r8(size)) ⊆ 块内（扫描不越块）
```

**I9 隔离 / Frame（Isolation）** — ffi.rs（独立 mmap 区）、scan.rs:36-37（堆区间校验）、c_api.rs:34-41
```
N 的每个操作只读写 H(N) ∪ N 的元数据（R/P/B/O/AI/II/F）；从不读写其他 Nest 的区域或元数据
候选字/Handle 的跨巢引用被区间校验 / nest_id 校验拒绝
```

**L1 借用检查器级活保（关键 soundness 引擎，Rust 侧）** — gc.rs:22, 33
```
GC<'a,T> 持有 &'a Nest ⟹ 任何 GC 值存活期间，collect/destroy（&mut self）被借用检查器拦截
⟹ GC 值存在 ⟹ 其对象不可能被 sweep/destroy（对象必存活）
```
C 侧无此保证，由 R∪P（scope roots + import/root pins）替代。

---

## 2. Frame 规则分析

### 2.1 岛间隔离满足 frame 性质

**命题（Island Frame）**：对不相交的两个 Nest A、B 与任意只作用于 A 的操作 op_A：
```
{H_A ∗ H_B}  op_A  {H'_A ∗ H_B}
```
其中 H_N 为 N 的堆 + 元数据描述（含 R/P/B 等资源断言）。

论证：
1. **内存不相交**：每个 Nest 有独立匿名 mmap/VirtualAlloc 区域（ffi.rs:1-23），B 的区域与 A 的区域逐字节不相交；A 的操作写内存只发生在 A 的区域内（alloc 块 / init_block / header 均在 A 的堆区间内）。
2. **读也受限**：保守扫描对候选字做 `word < heap_base || word >= heap_end` 区间过滤（scan.rs:36-37, 70-72）→ 即使 A 内某字碰巧等于 B 的地址，也不会产生指向 B 的边（不会 mark B 的对象、不会影响 B 的存活判定）。`GcVisitor::push_addr` 同样四重校验（trace.rs:33-44）。
3. **元数据按巢隔离**：R/P/B/O/AI/II/F 都是 N 的 RefCell 私有字段；op_A 不可能触碰 B 的任一集合。
4. **唯一共享状态**：全局注册表 `NESTS`（c_api.rs:34-41）是 Mutex 保护的 id→指针映射，只做解析，不承载语义状态；加锁不构成对 B 的语义干扰（解析结果只依赖 A 自己的状态）。
5. **外部世界的 frame**：op_A 唯一能影响外部的是 drop_fn/trace_fn（用户代码）——按契约它们只写外部自有内存或 abort；扫描本身只读。

结论：**Frame 性质成立**。推论：A 的 collect 不会回收 B 的对象、不会使 B 的 Handle 失效、不会改变 B 的 pin/borrow 计数。

### 2.2 pins / roots 作为可 frame 的资源

- **pin 是巢内资源**：`P[id]` 为计数型资源断言。`with` 的操作语义是
  ```
  {H_N ∗ P[id] = c}  with(h, f)  {H'_N ∗ P[id] = c}          （h 有效为前提）
  ```
  内部：先 `P[id] := c+1`，再运行 f，再 `P[id] := c`；`catch_unwind` 保证 panic 路径同样恢复资源（nest.rs:432-437，MD-3）。f 期间可再入其他 with/alloc（HI-A，nest.rs:401），因内部借用在校验后已释放——这正是把 pin 当作可 frame 资源而非全局锁的依据。
- **Root guard 是外部 frame 中的资源**：`Root` 持有 `*const Nest`（不借用，nest.rs:568-586），语义为外部断言 `Root(id)` 且不变量 `Root(id) ⟹ P[id] ≥ 1`。`collect`（作用于 N 的操作）不破坏该不变量：mark 以 `R ∪ P` 为种子（scan.rs:39-40），被 pin 的对象必然被标记、必然存活。
- **frame 规则的外部形式**：
  ```
  {H_N ∗ Root(id)}  collect / with / alloc(作用于 N)  {H'_N ∗ Root(id)}
  ```
  对 collect 成立（pins 被包含在种子集）；对 with 成立（pin 计数恢复）；对 Root::drop 成立（unpin 是显式释放）。
- **前提失败点**：Root 资源要求「Nest 存活期 ⊇ Root 存活期」，类型层**未强制**——`Root` 无生命周期参数，`root()` 是 safe fn。若用户先 drop Nest 再 drop Root → `Root::drop` 解引用已释放的 `*const Nest`（§4 F-C）。这是 frame 规则的**未证明前提**，不是规则本身失效。

---

## 3. Soundness 证明草图

### S1：mark 不回收存活对象（可达性完备）

定义：collect 开始时刻，对象 o 存活 ⟺ o 从种子集 `R ∪ P` 经「边」可达。边 = 某个已标记对象 payload 中 8 对齐的字 w，满足 w = 某存活对象 payload 起始（16 对齐 + 堆区间 + 存活表命中 + magic）。

**引理 1（种子完备）**：∀g ∈ 存活 GC 值：g.id ∈ R（I2）⟹ 被 push；∀P[id] ≥ 1：被 push（scan.rs:39-40）。✓

**引理 2（边发现完备，保守路径）**：对每个被 pop 的对象，扫描 `[payload, payload + r8(size))` 内每个 8 对齐字（scan.rs:61-82）——由 I8 这些字已初始化、读取合法；任何满足边定义的引用都出现在某个 8 对齐字中（前提 WP：引用以全字、8 对齐存储，见 F-G 边界）。命中则 push 子 id。

**引理 3（边发现完备，精确路径）**：`hdr.trace_fn` 存在时调用 `trace_fn`（scan.rs:54-59）；Trace 契约要求报告全部 GC 引用字段（trace.rs:8-16），derive 实现覆盖 `GC/Option<GC>/Vec<GC>/*mut`（derive/src/lib.rs:10-17）。visit 与保守路径共享四重校验（trace.rs:33-44）。

**引理 4（标记终止且防环）**：置位先行 `hdr.mark = 1` 后再扫描、已标记跳过（scan.rs:41-45），迭代工作栈（HI-5/M-1）→ 有限步终止，环不无限递归。

**归纳**：按可达距离归纳，从种子可达的每个对象都被 push 且被标记；sweep 只回收 `mark == 0`（scan.rs:95）→ **存活对象不被回收**。□

边界（非完备面，均文档化）：内部指针（R1）、非 8 对齐存储（F-G）、隐藏编码（XOR 等，§7 诚实边界）、trace_fn 违约（漏报字段 → 子对象被回收，等价于 WP 违约，见 F-A 的另一面）。

### S2：with 期间 pin 保证对象存活

`with` 在闭包执行**前**完成校验并 `P[id] += 1`（nest.rs:424，与校验同在一个 RefMut 临界区 → 无 TOCTOU）；collect 无法在闭包内插入（Rust：&mut 拦截；C：pin 持续到 scope exit）。由 S1 的种子集含 P，任何 collect 都不会回收被 pin 对象。panic 路径由 catch_unwind 保证 unpin 后重抛（MD-3）。□

推论：`get` = with + gc.with 双 catch_unwind 嵌套（nest.rs:443-445, gc.rs:44-67），panic 时 pin 与借用计数均守恒。

### S3：Handle generation 防 ABA

**命题**：若 t₁ 时刻对象 o 在地址 a 存活且 `hdr(o).gen = g`，Handle H=(nest_id, a, g) 有效；t₂ > t₁ 时 o 被 sweep 且地址 a 被新对象 o' 复用，则 H 在 t₂ 无效。

证明：sweep 将 o 的块入 F 时 `gen' = hdr.gen + 1`（wrapping_add，scan.rs:113）；o' 经 free-list 分配时 `init_block` 写入 `hdr.gen = 块携带 gen`（nest.rs:336-345，沿袭或合并取 max，scan.rs:156-158 保守偏高）。故 `hdr(o').gen ≥ g+1 ≠ g`；`with` 的 generation 校验（nest.rs:424-427）必失败 → 返回 None。u64 回绕需 2⁶⁴ 次复用周期，可忽略（H-4）。□

### S4：drop-once（无 double-free / 无漏 drop）

- sweep：doomed 收集自 O（scan.rs:89-99）→ drop 一次 → `retain` 移出 O；此后 destroy 不再见该对象。✓
- destroy：`destroyed` 标志 + 幂等检查（nest.rs:391-394）+ `Drop = destroy`（nest.rs:407-409）→ 恰好执行一次。✓
- drop_fn panic → catch_unwind + `process::abort()`（scan.rs:180-191，HR-4）→ 不会出现半清状态下的二次 drop。✓
- GC::drop 只注销 root，不 drop 对象（对象由 sweep/destroy 统一处理）→ 与 drop_in_place 无双重释放路径。✓

### S5：无 UAF（存活表权威 + 校验序）

- sweep 先移除不可达条目再重建 AI/II（scan.rs:100-127）→ 陈旧地址对 AI miss。
- `resolve_addr`/`with` 严格「先存活表命中，再读头」（nest.rs:488-497, 412-417，LW-3）：被回收块即使仍映射（destroy 前）也不会被读头校验 → 无 freed-memory 读取。
- destroy 后所有入口先查 `destroyed`（collect nest.rs:393-394；with nest.rs:409；alloc assert nest.rs:251）→ 不触碰已 munmap 区域。✓
- C 侧 destroy 后：注册表 miss → 返回 NULL/no-op（MD-2，c_api.rs:120-136）；shell 指针二次 destroy 为文档违约（free 后 use）。✓

---

## 4. 反例 / 漏洞 / 隐藏依赖（分级）

### F-A【P1】collect 非 panic-safe：trace_fn panic 残留 mark 位 → 下轮 collect 跳扫 → 活对象子图被回收

- 位置：scan.rs:54-59（`trace_fn` 调用无 catch_unwind）；scan.rs:41-45（mark 位作 visited 标志）；scan.rs:95（sweep 以 mark==0 判死）。
- 反例：手写 `unsafe impl Trace` 在 `trace(&self, v)` 内 panic（契约只约束「只读 &self、经 visitor 报告」，**未禁止 panic**）。collect → mark 中该对象已 `mark=1`，panic 前未 push 子对象 → 沿 RefMut unwind 出 collect。残留 `mark=1`。
  第二次 collect：同一对象从种子集 pop → `hdr.mark != 0 → continue`（scan.rs:42）→ **跳过了扫描** → 其子对象从未被标记 → sweep 判死回收 → 存活父对象持有悬垂 GC 字段（地址复用后经 `with_mut` 读取 → 类型混淆；未复用则 Handle 层由 generation 拦截为 None，但内嵌 GC 的 `ptr` 直接解引用）。
- 隐藏依赖：mark 位兼任「visited」与「本轮存活」双重职责；sweep 的正确性（mark==0 ⇒ 死）依赖上一轮 mark 的完整性。正常路径 sweep 会复位存活者 mark（scan.rs:108-110），panic 路径破坏该闭环。
- 触发面：derive 生成代码无 panic 源（仅 `visit`/`visit_raw`，trace.rs）；保守路径无用户代码。仅手写 Trace 实现可触发——但该类型路径正是本任务的审计重点（混合精确路径）。
- 建议：mark 入口先全量复位 mark 位（O(n) 一次），或将 trace_fn 调用包 catch_unwind（panic → 复位全部 mark 后重抛），或把「不得 panic」写入 Trace 契约并文档化「panic 后状态未定义」。

### F-B【P1，已文档化 carve-out】`alloc(val)`/`alloc_traced(val)` 整值拷贝传播源值 padding → 破坏 I8

- 位置：nest.rs:170-178（`alloc` 的 `ptr::write`）、nest.rs:202-213（`alloc_traced` 的 `ptr::write`）、nest.rs:336（零填充被随后的整值写覆盖）。
- 反例：`nest.alloc(Player { name: String::new(), hp: 100 })`——`Player` 有 padding（如 `name: String`(24B) 前有 4B 字段时 4..8 空洞）。`ptr::write` 按位拷贝含 padding 的源值 → 堆上 padding 字节为毒值（源临时变量的未初始化字节）。保守扫描 `ptr::read_unaligned` 读该字（scan.rs:65-67）→ **读未初始化内存 = UB（safe code 可达）**。D-013/CR-2 已实证（Miri），定案为「文档化 carve-out」。
- 分级依据：默认 API 破坏 I8（扫描合法性前提），而 I8 是 S1 引理 2 的前提——即「mark 读取合法」定理对默认 API 分配的有 padding 类型**不成立**。`alloc_traced` 同类拷贝但 trace 路径不读 padding → 良性（但脆弱：若未来该对象被保守扫描即爆雷）。
- 缓解现状：`alloc_with` 逐字段路径完全满足 I8（零填充保留 padding=0）；测试已强制使用 alloc_with（tests/p1.rs:119-131 注释）。

### F-C【P1】safe-code UAF：`Root` 早于 `Nest` drop → `Root::drop` 解引用已释放 `*const Nest`

- 位置：nest.rs:536-537（`root()` 返回无生命周期参数的 Root）、nest.rs:568-586（`Root::drop` 中 `unsafe { (&*self.nest).unpin_id(...) }`）。
- 反例（纯 safe code，可编译）：
  ```rust
  let root;
  {
      let mut nest = Nest::new("x");
      let gc = nest.alloc(1i32);      // GC<'a,T> 借 nest（&self 路径，非 scope 亦可）
      root = nest.root(&gc);          // Root 无生命周期参数，不借 nest
      drop(gc);                       // 释放 &'a Nest 借用
  }                                   // nest 在此 drop（结构体释放）
  drop(root);                         // Root::drop → 解引用已释放内存 → UB
  ```
  约束「drop 顺序：先 Root 后 Nest」仅文档化（nest.rs:535），类型层未强制（`Root` 无 `'a`，`*const` 不借）。
- 关系：这是 §2.2 frame 规则「Root 资源」的**未证明前提**。destroy 后 drop Root 是安全的（pins 已清空，unpin_id no-op，nest.rs:516-521）；Nest 结构体 drop 后才危险。
- 建议：`root()` 标 unsafe 并注明前提，或 `Root` 持 `&'a Nest`（代价：存活期间 collect 被拦截——需权衡）。

### F-O【P2】C 侧预检口径不符：`size` vs `total` → 理论可达的 abort 而非 NULL

- 位置：c_api.rs:260-264（`if size > nest.available() { return NULL }`）vs nest.rs:230-247（alloc_block 实际需要 `header_off + Header::SIZE + size` 上取整 16 ≈ size + 64+；bump 路径 assert panic）。
- 反例：堆接近满且 free-list 碎片化：`available() ≥ size`（预检通过），但无单个 free 块容纳 total，且 `cap − bump < total` → bump assert「堆容量耗尽」panic → gn_guard abort。契约宣称「堆满返回 NULL」（c_api.rs:255-257），实际为 abort。
- 影响：fail-closed（无 UB），但 fail 模式与文档不符，且 C 调用方无法优雅降级。修复：预检改为 `size + Header::SIZE + 16`（或让 alloc_raw 返回 None 路径）。

### F-D【P2】sweep 不清理 R / B → 陈旧条目无界累积（语义无害）

- 位置：scan.rs:100-127（sweep 不碰 `roots`/`borrows`）；nest.rs:525-530（sweep 期间 GC::drop 的 `try_borrow_mut` 跳过 → 内嵌 GC 的 id 滞留 R）。
- 论证：陈旧 id 在下一轮 mark 中 `id_index` miss → `continue`（scan.rs:40-42），不产生错误边；borrows 残留值为 0。正确性无影响；R 每轮 collect 可增长（P2 内嵌 GC 场景），borrows 随 with 历史增长。内存/遍历开销随生命周期无界。
- 隐藏依赖：mark 的「跳过缺失 id」行为是 R 允许陈旧的先决条件——已有实现满足。

### F-E【P3】destroy 后行为不一致：Rust `alloc` panic vs 文档「返回 Err/None」

- 位置：nest.rs:251（`assert!(!inner.destroyed, "GOOSE: Nest 已销毁")`）vs PDR §5.5「destroy 后任何方法返回 Err/None」。
- 反例：`nest.destroy(); nest_scope!(nest, |s| s.alloc(1));` → assert panic（安全：assert 在触碰堆内存之前，nest.rs:250-251）。C 侧同路径返回 NULL。fail-closed 语义一致，但 Rust 侧是 panic 而非文档所述 None，且 `enter()` 不报错、`alloc` 才爆——API 层无统一守卫。
- 建议：文档改述为「panic 或 None 二选一」，或 alloc_block 返回 Result。

### F-G【P3】非 8 对齐存储的引用漏检（保守路径完备性 WP 违约）

- 位置：scan.rs:61-67（只读 8 对齐字）。
- 反例：`#[repr(packed)] struct P { a: u8, next: *mut P }`（next 在偏移 1）→ 扫描读不到该字 → 活对象无根 → 被回收 → UAF。C 侧同风险（gn_alloc 按 16 对齐分配，C 结构体内指针若在非 8 对齐偏移即漏检）。
- 归属：R1（内部指针）同族文档化限制；C 侧为最现实暴露面（C 结构体布局不受 Rust 对齐保证约束）。建议 C 文档显式声明「指针字段须 8 对齐」。
- 另注意：保守路径扫描区间 `[payload, payload+r8(size))` 恒在块内（§1 I8 几何事实），不存在越块读取；C 侧 `size` 必须如实反映写入范围（否则漏边，C 契约）。

### F-H【P3】with panic 路径无测试覆盖；`end_borrow` saturating_sub 掩盖不平衡

- 位置：tests 无 catch_unwind 用例（仅 borrow 冲突 panic，tests/basic.rs:163-171）；nest.rs:134（`saturating_sub`）。
- 论证：代码层守恒已人工验证（with/gc.with 双 catch_unwind；begin 失败不产生借用，无需 end）。但 panic 路径是 I3/I4 的关键前提（MD-3/HR-1），建议补测试：`nest.with(&h, |_| panic!())` 后再次 with 同一 handle 应成功（pin 计数已恢复）。

### F-I【P3】C 侧 import pin 持续到 scope exit —— 长生命周期 scope 的滞留保留（设计如此）

- 位置：c_api.rs:285-309。gn_import 的 pin 在 `gn_scope_exit` 才释放；若 C 代码在长命 scope 内反复 import 不 exit，对象被永久保留（泄漏性保留，非 UAF）。与 D2 弱引用语义一致（with 临时 pin），文档已注明「返回指针在 scope exit 后失效」。

### 4.1 重点追问的积极验证（未发现破坏）

**Q1：GC::drop try_borrow_mut 跳过是否破坏 root 不变量？——否。**
反证：若被跳过移除的 id 对应**存活**对象，则该对象在本轮被标记（id ∈ R → 种子 → mark）→ 不被 sweep → 其内嵌 GC 字段不会被 drop_in_place → GC::drop 不会在 sweep 期间触发——矛盾。即：sweep 期间被 drop 的 GC 字段只可能位于**将被回收**的对象内，其 id 的 root 移除与否对本轮/后续正确性无影响（后续 mark 对缺失 id 直接 continue；destroy 路径 roots 整体清空）。✓（nest.rs:525-530 + scan.rs:39-42 联合论证）

**Q2：destroy 后 _root / Root drop？——destroy 后 drop Root 安全。**
destroy 清空 pins（scan.rs:142-146），`unpin_id` 对缺失 id no-op（nest.rs:516-521）；Nest 结构体仍存活（destroy 只释放 mmap 区）。仅 Nest 结构体先 drop 才构成 F-C。✓

**Q3：with 闭包 panic 路径？——守恒。**
外 with 的 catch_unwind（nest.rs:432-437）+ 内 gc.with/gc.with_mut 的 catch_unwind（gc.rs:44-67）逐层 end_borrow / unpin 后重抛；begin_borrow 自身 panic 发生在引用创建前、无状态需清理。✓（缺口：无测试，F-H）

**Q4：混合精确路径的 trace 读？——字段读合法；panic 见 F-A。**
trace 读 `&*(p as *const T)` 仅访问字段（derive 只生成 visit 调用）；被 trace 对象**永不**被保守扫描（分支互斥，scan.rs:54-63），故其 padding 毒值（F-B 的 alloc_traced 拷贝）不被读取；`&T` 创建对未初始化 padding 合法（引用不覆盖 padding）。跨路径边（保守父 → traced 子 / traced 父 → 保守子）由共同四重校验覆盖（trace.rs:33-44）。✓

**Q5：L1 与 P2 内嵌 GC 的张力？——无。**
`a.next = Some(b)` 把 b（GC<'a>）移入堆对象，栈上不再存在 GC 值 → 该对象不再持有 &Nest 借用（堆内字节非 Rust 值）→ scope 结束后 collect 可运行（tests/p2.rs:12-23 实证）。scope 存活期间栈上 GC 值阻止 collect —— 这正是 L1。✓

---

## 5. 字节级初始化约束（任务项 5）的形式化

**定义**：`Init(b)`：字节 b 在抽象机中有确定值（非 poison）。`r8(x) := (x+7) & !7`。

**扫描合法性引理（保守路径）**：
```
∀o ∈ O: ∀w ∈ Words([o.addr, o.addr + r8(hdr(o).size))): Init(w)
```
其中 Words 为区间内 8 对齐字。该引理是 `ptr::read_unaligned`（scan.rs:65-67）无 UB 的充分条件，也是 S1 引理 2 的前提。

**建立规则（Hoare 风格）**：
```
{ 块 [obj, obj+total) 为匿名 mmap 零页（ffi 保证）}
init_block: write_bytes(0, total)           -- nest.rs:336-345
{ 整块 Init }

alloc_with: { Init([obj,obj+total)) } f(slot) { 用户按契约初始化 T 全部字段；未写字节保持 0 }
{ Init([payload, payload+r8(size))) }       -- 字段值确定 + padding 零
```
正确性依赖用户契约「闭包内必须初始化 T 的所有字段」——违约（字段留空洞）→ 扫描读毒 → 用户 UB（与 MaybeUninit 同级别，文档已声明 nest.rs:166-167）。

**carve-out 例外（alloc / alloc_traced）**：
```
alloc(val): { Init(块) } ptr::write(payload, val) { Init([payload,payload+size)) ∧ padding 区间 = val 的 padding（可能 poison）}
→ I8 对 padded T 不成立；保守扫描触发 UB（F-B）
alloc_traced(val): 同拷贝，但该对象后续只走 trace 路径，padding 永不读 → 形式化为「I8 对 traced 对象弱化为字段级」：
∀o ∈ O ∧ hdr(o).trace_fn ≠ None: 仅要求被 trace 读取的字段字节 Init（由 T 构造保证）
```

**几何不变量**：`header_off + Header::SIZE ≡ 0 (mod 16)`（header_off = (align − 56 mod align) mod align，align ≡ 0 mod 16）⟹ `payload + r8(size) ≤ obj + total`——扫描区间恒在块内，不越块读邻块/越界（M-2 的另一半）。C 侧同结论（gn_alloc size 之后的补齐字节为零填充，scan 读到 0 为确定值）。

**保持性**：块在 sweep 前只读；sweep 释放的块在复用前重新整块零填充（nest.rs:336-337）→ 无陈旧数据泄漏进新对象扫描区。✓

---

## 6. 结论

- **不变量体系健全**：I1-I9 + L1 全部有代码证据支持；S1-S5 证明草图成立（含文档化完备性前提 WP / Trace 契约 / alloc_with 契约）。
- **Frame 性质成立**（岛间隔离满足分离逻辑 frame；pins/roots 可 frame），唯一未证明前提是 Root 资源的存活期约束（F-C）。
- **主要风险排序**：F-A（collect panic 残留态，P1，混合精确路径特有）> F-B（默认 API 的 safe-code UB，P1，已文档化 carve-out）≈ F-C（Root 悬垂，P1，文档约束未类型化）> F-O（C 侧 abort 口径，P2）> F-D（陈旧条目累积，P2）> F-E/F-G/F-H/F-I（P3）。
- **GC::drop try_borrow 跳过、destroy 后 Root drop、with panic 路径均验证为安全**（§4.1 Q1-Q5）。
- 无 P0 阻断项；F-A 与 F-C 建议在 P2 前处理（一个改 mark 复位/catch_unwind，一个标 unsafe 或绑生命周期）。
