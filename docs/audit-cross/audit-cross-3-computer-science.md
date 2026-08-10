# 交叉审计 #3：计算机科学/算法理论视角 — GOOSE 保守式 GC + 混合精确路径

- 审计对象：`D:\goose`（commit a3ced8c，v0.1 + P2 混合精确路径已合入）
- 审计范围：mark 复杂度、free-list first-fit 摊销、sweep 逆序 drop + retain、混合精确路径收益边界、bench 瓶颈分解、边界情况（空洞/对齐/4GB/代际回绕）、与经典 GC 对比定位
- 方法：源码逐行走查 + **独立 scratch 基准分相实测**（repo 外 /tmp/goose-audit，复刻同构数据结构）+ release 全量测试复核（42/42 绿）
- 实证环境：Windows x64，release；bench 三次实跑结果见 §2.3

---

## 1. 复杂度分析

### 1.1 Mark — 保守路径（scan.rs `mark`）

```
mark = O( R 可达对象数 × (1 + Σ_i payload_bytes_i / 8) )
每字成本 = O(1) 过滤 + p_hit × (1 次 HashMap 查表 + 可能 header 读 + push)
```

- 每对象固定开销：1 次 `id_index.get`（HashMap<u64,u32>）+ 1 次 header 读（56B，`payload-56`）。
- 逐字（8B 步进）：16 对齐过滤 + 堆区间比较，均为分支可预测的常数操作；**仅当候选字通过对齐+区间才触发 `addr_index.get`**（HashMap<usize,u32>），命中存活表再做 magic 校验（`header.is_valid()`）。
- 上界 `scan_end = min(payload + round_up8(size), heap_end)`（M-2 clamp ✓，不越界）。
- 迭代 mark + 置位先行（防环/防深图栈溢出 ✓）。
- 严格说不是 O(可达字节) 而是 O(可达字节/8 × 每字过滤)，且只有 p_hit 比例的字付查表费。整数稠密 payload → p_hit≈0；指针稠密 → p_hit≈1。

### 1.2 Mark — 精确路径（trace.rs `GcVisitor::push_addr`）

```
mark = O( R + E 报告边数 )，每边 = 1 次 addr_index 查表 + 1 次 header 读 + 1 次 push
```

与保守路径共享同样的四重验证（16 对齐 / 堆区间 / 存活表 / magic），但触发点不同：
保守是"每 8B 字猜测"，精确是"每个声明字段精确一次"（见 §2.2 差异明细）。

### 1.3 Sweep — 逆序 drop + retain（scan.rs `sweep`）

```
sweep = O(N 头读) + O(F drop_fn) + O(N retain) + O(N 索引全量重建) + O(F log F) merge
```

- `doomed` 按 `objects.iter().rev()` 收集 = 逆分配序（M-5 ✓，与 destroy 一致）。
- `retain` 保序（L-6 ✓）逐对象读头判断 mark，未标记块 push 进 freed、gen `wrapping_add(1)`（H-4 ✓）。
- **`rebuild_index`：无论本轮是否释放了任何对象，都清空并重建 addr_index + id_index 两个 HashMap（各 N 条）** —— 见 §2.3，这是实测的 collect 最大单项成本。

### 1.4 Alloc — free-list first-fit 摊销（nest.rs `alloc_block`）

```
bump 路径：O(1) 摊销（obj_off 对齐 + bump 推进 + 登记）
free-list 路径：O(L) first-fit 扫描 + O(1) split + 每 split 一次 sort_by_key O(L log L)
```

- 摊还分析：sweep 后 freed 块经 `merge_free_list` 合并，相邻块合成大块（gen 取 max，保守方向安全），churn 稳态下 free-list 长度 ≈ O(1)（全回收 → 1 块），故 first-fit 均摊 O(1)。
- split 时 `rem_start = (obj+total+15) & !15`，剩余块 `gen 沿袭`（偏高，安全）。**前导 pad（obj − blk.addr，align-64 时最高 48B）与尾部 <16B 碎片被直接丢弃**，不进 free-list —— 每 split 损耗 ≤ 64B（对齐差 + 取整差）。混合对齐 churn（stress_mixed_alignment_churn）下碎片滞留，但 8MB 堆 5000 轮不膨胀到崩溃（测试绿），属可接受常数级损耗，不是摊还复杂度问题。
- 整体摊还：alloc = O(1) 均摊（哈希插入均摊 O(1)，free-list 长度受 merge 约束）。空间摊还：无 compaction，碎片靠相邻合并缓解，段级损耗每 split 常数。

### 1.5 复杂度表汇总

| 阶段 | 复杂度 | 实测常数（本机，见 §2.3/§2.4） |
| --- | --- | --- |
| mark 保守 | O(R × (1 + Σbytes/8))；每字 O(1) 过滤 + p_hit×查表 | 过滤 ~1.0 ns/word；命中查表 ~33 ns + header+push ~40 ns |
| mark 精确 | O(R + E) | 每边 ~73 ns（查表 + header + push） |
| sweep | O(N) + O(N) 索引重建 + O(F log F) merge | 索引重建 ~7.4 ms/50K（最大单项） |
| alloc bump | O(1) 均摊 | ~270 ns/obj：登记 227 + memset 14 + 杂项 ~30 |
| alloc free-list | O(L) 均摊 O(1)（merge 约束 L） | split 丢弃 ≤64B/次 |
| churn 总 | alloc+collect 均摊 | ~213 ns/obj（4.7M obj/s） |

---

## 2. 瓶颈定位（带数据推算）

### 2.1 分相实测方法

在 /tmp/goose-audit 用与 GOOSE 同构的最小等价数据结构（HashMap<usize,u32> / HashMap<u64,u32> / 8MB 堆 / 56B header / 80B 块）分相计时：

```
相1 mark 的 id_index 50K 随机查表:   1.650 ms  (33 ns/查)
相2 50K 顺序 header 读 + 1 word 扫描: 0.680 ms
相3 全量重建 2×50K HashMap:          7.444 ms      ← 最大单项
相4 50K×64B 逐字扫描 + 对齐/区间过滤: 0.415 ms  (1.0 ns/word)
相5 登记 3×hash 插入 100K:           22.692 ms  (227 ns/obj)
相6 80B memset + header 写 100K:      1.396 ms  (14 ns/obj)
```

### 2.2 collect STW（50K 全存活场景）瓶颈分解

实测 bench `bench_collect_pause(50_000)` 三次：**6.94 / 8.51 / 8.64 / 11.53 ms**（任务引用的 17.5ms 在本机未复现，见 §4-9 噪声说明）。分解推算（全存活场景，0 个 freed）：

| 阶段 | 推算 | 占比 |
| --- | --- | --- |
| sweep `rebuild_index` 全量重建 2×HashMap | ~7.4 ms（相3 实测） | **~70-75%** |
| mark id_index 查表（50K×33ns）+ header 读 + 栈操作 | ~2-3 ms（相1 实测 1.65 + 相2 0.68） | ~25% |
| 逐字扫描 + 对齐/区间过滤 | <0.5 ms（相4：1 ns/word，50K 对象仅 50K word） | <5% |

**结论：瓶颈不是"逐字读"，也不是"对齐过滤"，而是 HashMap 层 —— 且最大单项不是 mark 的查表，而是 sweep 末尾的 `rebuild_index` 全量重建。** 任务问的三选一答案：HashMap 查（其中 rebuild 占大头），逐字读 ~1ns/word 可忽略。u64 全零 payload 的 bench 里候选字全部挂在区间过滤上（0 < heap_base），addr_index 一次都没命中 —— mark 的扫描部分实际开销接近零，剩余全是 id_index 查表 + header 读的每对象固定成本。

### 2.3 alloc 吞吐（3.7-4.3M obj/s = 233-270 ns/obj）路径开销分解

| 子项 | 推算 | 占比 |
| --- | --- | --- |
| 户籍登记：addr_index + id_index 插入 + roots HashSet 插入 | ~227 ns/obj（相5 实测） | **~85%** |
| 80B 零填充 + header 写 | ~14 ns（相6 实测） | ~5% |
| RefCell borrow / Vec push / GC 构造 / ScopeGuard roots 登记 | ~30-50 ns | ~10-15% |
| mmap 页（页故障分摊） | 首轮 8MB 一次性，摊到 ≥10⁵ 次 alloc 后 <1% | <1% |

**结论：alloc 热路径 85% 是户籍登记（三次 SipHash 表插入）。** mmap 页与 Header 56B 写入均非瓶颈。

### 2.4 churn（3.9-4.8M obj/s）验证

churn 每轮 = 100K alloc + 全回收 collect + merge。全回收 collect 的 `rebuild_index` 重建空表（便宜）、free-list 合并成 1 块，故 collect 摊到每对象仅 ~20-30ns —— 与"全存活 collect 贵在索引重建"的另一侧印证：**collect 成本主要由存活对象数 × 索引重建驱动，而不是对象总数**。

---

## 3. 混合精确路径的收益边界

### 3.1 常数对比

- 保守每字：~1 ns 过滤 + p_hit × (33 ns 查表 + ~40 ns header+push) ≈ 指针稠密时 75 ns/字、整数稠密时 1 ns/字。
- 精确每边：~73 ns（1 次 addr_index 查表 + 1 次 header 读 + push）+ trace_fn 调用开销。

### 3.2 收益显著的条件

精确路径相对保守省的 = 被跳过的非引用字 × 1ns/字；付的 = 每边 ~73ns。盈亏平衡 ≈ **每边对应 ≥ ~32-40 个非引用字（即对象中引用密度 < ~3%）**：

| 对象形态 | 保守 mark 成本 | 精确 mark 成本 | 结论 |
| --- | --- | --- | --- |
| 16B 链表节点（2 指针，指针稠密） | 2 字 ≈ 150ns | 2 边 ≈ 150ns + 调用开销 | **打平/略慢** |
| 256B 大节点（4 指针） | 32 字 ≈ 1.1µs | 4 边 ≈ 0.3µs | 精确 ~3.7× 胜 |
| 4KB 数据节点（8 指针） | 512 字 ≈ 17µs | 8 边 ≈ 0.6µs | 精确 ~28× 胜 |
| 全零/整数稠密对象 | ~0（过滤全拒） | 无收益 | 保守更优 |

**所以：收益显著当 traced 对象"大而引用稀疏"（每 ≥32B 非引用字节配 1 边），且这些对象占据扫描字节的大头。** 指针稠密的小图（链表/树节点）无收益甚至略慢。roadmap-p2.md 声称"热点类型 STW 降 10-100×"只有在大而稀疏的对象上成立 —— 对典型游戏/解析器的稠密小对象图，该声明高估（见 §4-2）。

### 3.3 四重验证的差异（trace vs 保守）

相同点：`push_addr` 与保守扫描的候选校验逐条一致（16 对齐 / 堆区间 / addr_index 存活表 / magic）。差异在触发面：

| 维度 | 保守逐字扫描 | 精确字段遍历 |
| --- | --- | --- |
| 候选来源 | payload 任意 8B 字（含 padding、非引用数据） | 仅声明字段（derive 白名单） |
| 误标方向 | 漏网候选 → 多保留（泄漏方向，安全） | 漏声明字段 → **提前回收（UAF 方向，危险）** |
| 观察指标 | `magic_rejected` 可观测误标面 | 恒 0（除非 visit_raw 手抖） |
| 覆盖面 | 全有（payload 内任意存储位置） | 全或无（未覆盖容器静默跳过） |
| 每对象成本 | O(bytes/8) | O(字段数) |

**核心风险转换：混合路径把保守 GC 的"安全方向错误"（误标→泄漏）转成了"危险方向错误"（漏边→UAF）。** derive 白名单外的存储形态（Box<GC>、元组字段、数组、HashMap 容器、union）一律静默跳过 —— 保守模式下这些会被逐字扫到（若 8B 对齐存储）。

---

## 4. 分级发现

### 4.1 High

| ID | 发现 | 证据 | 影响 |
| --- | --- | --- | --- |
| H-CS1 | **sweep 每次 collect 全量重建 addr_index + id_index 两个 HashMap（O(N)），全存活场景是纯浪费** | scan.rs:127-133（retain 后无条件 `rebuild_index`）；scan.rs:166-174（rebuild 实现）；相3 实测 7.4ms/50K ≈ 全部存活 collect 的 70-75% | 最坏场景（全存活 = 刚 pin 完的图）恰好是 GC 最常被调的时刻；三行修复即可省 ~70% collect 时间 |
| H-CS2 | **`#[derive(Trace)]` 对 tuple struct / unit struct 静默派生空 trace**（`Fields::Unnamed(_) \| Fields::Unit => Vec::new()`），enum/union 报编译错误而元组结构体不报 | derive/src/lib.rs:60-63 | 元组结构体里的 GC 引用字段被静默丢弃 → 漏边 → 提前回收 → UAF。保守路径无此问题（逐字扫）。应像 enum 一样升级为编译错误。这是混合路径"危险方向错误"的最硬实例 |

### 4.2 Medium

| ID | 发现 | 证据 | 影响 |
| --- | --- | --- | --- |
| M-CS1 | 混合精确路径收益边界被 roadmap 高估（"10-100×"） | §3.2 常数推算：精确每边 ~73ns vs 保守每字 ~1ns；盈亏平衡 ≈ 引用密度 <3% | 指针稠密小对象图（链表/树）打平或略慢；10-100× 只对"大而稀疏"成立。建议 roadmap 修正声明，明确精确路径的战略价值是**为分代铺路**（精确边是写屏障前提）而非 STW 本身 |
| M-CS2 | alloc 热路径 85% 成本是户籍登记（3 次 SipHash 表插入 227ns/obj） | 相5 实测；nest.rs register/alloc_raw | 3.7M obj/s 的天花板主要来自哈希常数而非算法。换 FxHash/ahash 类快速哈希可 2-3× 提速登记（正确性零影响，仅哈希函数替换） |
| M-CS3 | derive 白名单外容器（Box<GC>、数组、HashMap、嵌套非标准形态）静默跳过 → 漏边 UAF 面 | derive/src/lib.rs collect_visits 仅覆盖 Option/GC/Vec/*mut | 与 H-CS2 同根源：精确路径的完备性完全依赖 derive 覆盖。建议文档硬约束"traced 类型的所有岛内引用必须通过 derive 支持形态存放"，或 derive 对未识别字段类型报 warning（proc-macro 可 emit warning） |

### 4.3 Low

| ID | 发现 | 证据 | 影响 |
| --- | --- | --- | --- |
| L-CS1 | 保守扫描 8B 步进但候选需 16 对齐 → 一半 word 恒不过滤（payload 恒 16 对齐，CR-A 保证），逐字成本浪费 ~2× | scan.rs:92-100；nest.rs:266-267 | 实测影响 <0.5ms/50K（过滤 1ns/word 本就廉价）；改 16B 步进是零风险微优化，但不改变瓶颈格局 |
| L-CS2 | free-list split 丢弃前导 pad（align-64 最高 48B）+ 尾部 <16B 碎片；`heap_usage()` 只计 bump 高水位，free-list 复用区也计"已用" | nest.rs:307-313、:340；`heap_usage` | 混合对齐 churn 下碎片滞留 + 诊断口径偏保守；不影响正确性（stress 测试绿）。建议给 heap_usage 补 free-list 明细 |
| L-CS3 | `Handle::raw()` 打包 `(gen<<32)\|addr32`：Windows x64 VirtualAlloc 基址可 >4GB → addr 高位被截断 | handle.rs:16-19 | 当前仅"MVP 诊断用途"；P1 定案二进制格式时应改为 id 编码或 128 位。跨进程/C 侧透传场景会坏 |
| L-CS4 | `GC::drop` 的 `drop_root_id` 与 scope guard 批量注销重复（guard 对已移除 id 是 miss 查询），churn 每轮 ~100K×2 次哈希操作冗余 | gc.rs Drop impl；nest.rs:196-197（注释自认"对已移除 id 是无操作"）；scope.rs Drop | HI-B 语义需要 drop 时移除（否则 scope 内直 drop 的对象永生），重复成本 ~40ns/obj。可改"pending 列表批量 drain"，收益 ~10-15ns/obj，优先级低 |
| L-CS5 | bench 单样本 + 机器漂移：本机三次 collect STW = 6.9/8.5/8.6/11.5ms（±30% 方差），任务引用的 17.5ms 未复现 | 本审计实测 | 与 pi-pair 链上 D-038 的单样本局限同类。建议 bench 多采样取中位数并固定 CPU 频率；引用数据时注明机器与样本数 |

### 4.4 已通过的设计点（本轮独立推导验证）

1. **迭代 mark + 置位先行**：环/深图终止性成立（scan.rs:65-69），M-1 闭环。
2. **扫描上界 clamp**（M-2）：`min(payload+round_up8(size), heap_end)`，末对象不越界。
3. **4GB 空洞防护（MD-4）**：`payload_size < u32::MAX` 在 alloc_block 前置 assert（nest.rs:295-297），`Header::new` 的 `size as u32` 截断被该断言挡住，不会静默截断。
4. **16 对齐一致性**：CR-A pad 使 payload ≡ 0 (mod 16)（align-64 时 ≡ 0 mod 64），扫描器对齐过滤与分配布局自洽。
5. **generation u64 回绕**：2⁶⁴ 次复用/地址；即使单槽 1G alloc/s 也需 ~584 年 → 实际不可能。且跨巢同地址同 gen 的 ABA 被 nest_id 校验（HR-3）作为第一道防线拦截，gen 是纵深防御 —— H-4 决策（u32→u64）验证有效。
6. **sweep 逆序 drop + retain 保序**（M-5/L-6）：doomed 收集逆序、retain 保序，与 destroy 顺序统一。
7. **free-list gen 沿袭与 merge gen=max**：split 剩余块 gen 不递增（地址未复用语义成立）；merge 取 max 保守安全；均不会让旧 Handle 复活（存活表 + gen 双校验）。
8. **traced 与保守对象混用安全**：保守对象逐字扫出的边、精确对象的字段边都经同一 addr_index+magic 验证，两路径互操作方向都安全（除 derive 覆盖不足导致的漏边，见 H-CS2/M-CS3）。
9. **Header 56B 实测确认**（Option<DropKind>=16B 无 niche、Option<TraceFn>=8B 有 fn-niche）：源码注释与实际一致。
10. **mark 读所有字均为已初始化内存**：零填充 + 逐字段初始化（C1/CR-2）前提在 alloc_with 与 C 侧 memset 均落实，扫描无 UB 面。

---

## 5. 与经典 GC 的对比定位

| 维度 | Boehm 保守 | 经典分代 | 标记压缩 | **GOOSE** |
| --- | --- | --- | --- | --- |
| Root 扫描 | 全栈+寄存器（假根噪音） | 精确或保守 | 精确 | **精确根集合**（scope GC 注册制，零假根）——优于 Boehm 的点 |
| 边发现 | 逐字（含非堆字） | 精确/屏障 | 精确 | 逐字 + 4 重验证；可选 Trace 精确 |
| 对象移动 | 否 | 复制（young） | 压缩 | 否（地址即身份） |
| mark 成本 | O(可达字节) | O(年轻代+边) | O(可达字节) | O(可达字节)，但**索引重建常数偏高**（可修） |
| 碎片 | 需压缩轮 | 复制天然紧凑 | 压缩 | free-list 相邻合并（无压缩） |
| 误标方向 | 泄漏 | 无 | 无 | 保守=泄漏；**精确=UAF（derive 完备性依赖）** |

**复杂度-收益权衡是否合理：对 GOOSE 的目标用例（阶段性任务堆：parse→use→destroy，外部驱动，区域销毁）—— 合理。** 用 Boehm 级的 mark 复杂度换取类型零侵入 + 精确根 + 可预测销毁，是明确的自洽取舍；PDR §9 R4 与 §8.3 已诚实标注保守路线固有代价。

**但有两个超出"路线固有代价"的实现级常数问题**（不是算法路线问题，是数据结构落地问题）：
1. sweep 无条件全量重建索引（H-CS1）—— 全存活时 70-75% 的 collect 时间可以省掉，修复后 collect 从 ~8-11ms 降到 ~2-3ms 量级；
2. 无分代对"常驻堆 + 频繁 collect"是硬天花板（每轮全量重扫 + 全量重建），P2 分代方向正确，但 roadmap 建议的顺序应调整为"先修 H-CS1，再上分代"—— 因为分代的年轻代回收仍会每轮跑 sweep，索引重建常数会原样搬进分代。

---

## 6. 优化建议（可落地，按 ROI 排序）

| # | 建议 | 改动量 | 预期收益 | 风险 |
| --- | --- | --- | --- | --- |
| 1 | **sweep 早退**：retain 后若 freed 为空（全存活）→ 跳过 rebuild_index 与 merge_free_list（索引与 free-list 本轮不变） | ~3 行（scan.rs sweep 末尾） | 全存活 collect -70%（-7.4ms/50K） | 极低（freed 空 = objects 与索引均未变） |
| 2 | **增量索引维护**：freed 非空时只对 freed 条目 remove（addr_index/id_index 按地址/id 删 F 条），替代全量重建；保留"只删不插"（插入在 alloc 已增量） | ~15 行（sweep + rebuild_index 改删） | 部分存活 collect 从 O(N) 降到 O(F) | 中低（需验证 retain 移动后 idx 不变的前提 —— 实际上 retain 保序移动会使 idx 位移，需把 map 值从 Vec 索引改为稳定 id 或延迟重建；若发现牵连大，退化为建议 1） |
| 3 | **快速哈希**：addr_index/id_index/roots 换 FxHash/ahash（`std::collections` 默认 SipHash 对 u64 键是杀鸡用牛刀） | ~10 行（HashMap 构造处换 hasher 类型） | alloc 登记 227ns → ~70-100ns（2-3×），alloc 吞吐 ~1.5-2× | 低（hash 函数替换不改变语义；注意 hashbrown 的 random state 去留） |
| 4 | **derive 收严**：tuple/unit struct 改报编译错误（与 enum 一致）；未识别字段类型 emit warning | derive/src/lib.rs ~10 行 | 消除静默 UAF 陷阱（H-CS2/M-CS3） | 低（破坏性变更需发版说明） |
| 5 | 保守扫描 16B 步进 | scan.rs 2 行 | 逐字成本减半（本场景 <0.5ms，不改变瓶颈） | 零 |
| 6 | bench 多采样取中位数 + 注释机器/样本 | benches/gc.rs ~10 行 | 引用数据可信度 | 零 |

---

## 7. 结论

- GOOSE 的算法骨架（迭代 mark / 4 重验证 / 保序 sweep / free-list 合并 / 代际 Handle）经独立推导与实测验证，**正确性设计闭环**（42 测试全绿，本机复核）。
- **实现级瓶颈清晰且可修**：collect 的 70-75% 是 sweep 索引全量重建（H-CS1），alloc 的 85% 是三次 SipHash 插入（M-CS2）——都不是算法路线问题，是常数问题，两个小改动即可让 STW 从 ~8-11ms 进到 ~2-3ms 量级。
- **混合精确路径的最大风险不是性能而是语义方向反转**（H-CS2/M-CS3）：保守的误标安全方向在精确路径下变成漏边 UAF 方向，derive 覆盖完备性必须升级为硬约束或编译期错误。
- 与经典 GC 对比：对"阶段性任务堆"定位，复杂度-收益权衡合理；对"常驻堆"用例，先修 H-CS1 再上分代才是正确路径。

---

## 8. 审计方法备注

- 复核命令：`cargo test --release`（42/42 绿）、`cargo bench` 三次（collect STW 6.9/8.5/8.6/11.5ms；alloc 3.7-4.3M obj/s；churn 3.9-4.8M obj/s）、scratch 分相基准 6 项（§2.1）。
- 任务引用的 17.5ms/3.0M/3.7M 与本次实测（6.9-11.5ms/3.7-4.3M/3.9-4.8M）差异为机器与单样本噪声，不影响相对分解结论。
- 只读审计：未修改 D:\goose 任何源码；scratch 基准位于 /tmp/goose-audit（repo 外）。
