# GOOSE 系统工程/大规模性能工程审计（audit-cross-4）

- 审计对象：`D:/goose`（GOOSE 保守式区域化 GC，commit a3ced8c + 工作区）
- 视角：系统工程 / 大规模性能工程（退化模式、可观测性、性能预算、并发取舍、80/20 判断、发布风险）
- 方法：全源码逐读（src/ 9 文件 + derive + tests + benches + ctest + goose.h + CI）+ **3 个独立运行验证探针**（repo 外 `/tmp/goose-probe`，未改 repo 代码）+ bench 复跑
- 基线文件：`C:\Users\Nuctori\plan.md` / `progress.md` 均 **ENOENT**（与本轮 L0 提示一致：任务模板路径仍指向不存在的文件；`D:/goose/docs/decisions/chain.md` 存在且工作区已修改未提交——兜底逻辑在生效，模板注入路径文本仍未修）
- 前置审计：docs/audit-prod/（1-3）已覆盖正确性层；本审计聚焦**运行演化层**（什么使用模式会让它从好用变坏）

---

## 0. 执行摘要

主干设计（mmap 固定堆 + 户籍表 + 保守 mark + 代际 Handle + 外部驱动）工程上成立，两轮审计修复后正确性主干无 Critical。但存在 **1 个 P0（已实测：碎片化 → C 侧进程 abort，违反 goose.h 明示契约）、3 个 P1（borrows 表无界增长、Root 安全代码 UAF、derive(Trace) 静默漏报）**。性能声明（alloc 3M/s、STW 7-17ms/50K、churn 3.7M/s）复跑同量级成立，但 STW 与存活堆字节线性、单样本 bench 波动大（本机 7.4ms vs README 17.5ms），「游戏 16ms 帧 + 每帧 collect」场景在 ~100K 存活对象即超预算。可观测性只有 live_count/usage/leak_report，缺 STW 时长、碎片率、存活字节、pin 泄漏四项生产指标。

---

## 1. 退化模式：什么使用模式会让 GOOSE 从好用变坏

### D1【P0，已实测】碎片累积 → Rust panic / C 侧进程 abort（契约违反）

**机制**：`alloc_block`（nest.rs:214-254）两级分配——free-list first-fit，失败才 bump。bump 单调递增（nest.rs:246-250）**永不回退**（free 的对象只进 free-list，不降 bump）。碎片化的自由块无法合并（存活对象隔断），first-fit 找不到连续块 → 落到 bump → 若 bump 已到 cap → `assert!` panic（nest.rs:302-306）。

**C 侧放大**：`gn_alloc_dtor` 预检用 `size > nest.available()`（c_api.rs:260），而 `available()` = cap − bump + free-list 总量（nest.rs:164-169）——**碎片化时严重高估**：4MB 碎片自由空间被报为"可分配"，预检通过 → `alloc_raw` → bump panic → `gn_guard` catch_unwind → **`process::abort()`**（c_api.rs:31-38）。goose.h 明示契约「堆满/超限同样返回 NULL（不 abort）」（goose.h:22）被违反。

**触发条件**：混合尺寸/对齐 + 部分存活（交替存活/死亡）churn。探针实测（8MB 堆，50K 存活 + 50K×80B 非相邻自由块）：
- Rust 侧：单次 160B 分配 → `panicked at nest.rs:302: GOOSE: 堆容量耗尽`（尽管 free-list 有 4MB 自由空间）；
- C 侧：`gn_alloc(scope, 160)` → 进程 abort（Windows exit 0xc0000409 fast-fail）。

**二次伤害**：碎片态下每次 alloc 都要线性扫描全部自由块（first-fit O(free blocks)），alloc 吞吐从 316ns/obj 量级塌陷。现有 stress 测试（`stress_mixed_alignment_churn`）每轮全部对象死亡 → merge 每轮愈合并 → **零碎片积累**，恰好覆盖不到此路径（测试盲区）。

**修复方向**（任一即可解除 abort）：
1. 最小：bump 断言改 checked——C 侧返回 NULL（契约兑现）、Rust 侧返回 `Err`/文档化 panic 消息区分「碎片化」与「真满」；
2. 前导 pad ≥16B 回收入表 + 死碎片（<48B）统计入诊断（audit-prod-2 MD-3 已列，未落地）；
3. free-list 全空且碎片时允许 bump 尾与最高自由块合并。

### D2【P1，代码证实】borrows 表无界增长 → 长运行静默内存泄漏

`begin_borrow` 用 `entry(id).or_insert(0)`（nest.rs:117），`end_borrow` 只置 0（nest.rs:128-136）**从不删除条目**；sweep（scan.rs:90-129）不触碰 borrows，仅 destroy_all 清空（scan.rs:151）。对象 id 单调递增（u64）→ **borrows 表随「历史上被 with/with_mut 访问过的对象总数」增长，与存活对象数无关**。服务端场景（10M 对象/天 churn）→ 千万级 `HashMap<u64,u8>` 条目常驻（~40B/条 → 数百 MB），无任何诊断可观测。

**触发条件**：任何长运行 + 对象经 with/with_mut 访问后被回收的负载。bench 的 alloc/churn 路径不用 with → 基准测不出来。

**修复**：sweep 收集 doomed 时顺带 `borrows.remove(id)`（一行，O(doomed)）。

### D3【P2】误标累积 → 静默保留 → 堆提前耗尽（与 D1 同汇）

保守扫描的误标面（整数恰为存活对象 payload 地址）被 magic + 16 对齐压到工程可忽略，但 **leak_report 不暴露给 C FFI**，且 `edges` 计数无法区分真引用与巧合（magic 只挡"命中表但 magic 失败"，不挡"恰好命中真对象地址"）。误标对象被多保留 → 堆容量消耗加速 → 最终与 D1 汇合为 OOM。观测手段（D7）比修复重要。

### D4【P1】Handle 失效风暴 + 生命周期悬崖

Handle 弱引用（D2 定案）：**任何一次 collect 都可能批量杀死全部 Handle**。服务端模式「export → 周期 collect → 复用 handle」在第一次 collect 后集体失效；要保活就得 `nest.root()` pin——但 pin 意味着永不回收 → 从"GC 堆"变成"泄漏堆"。设计自洽但用法悬崖陡峭：Handle 只在被引用对象**另有一条可达路径**时才成立。另：`Handle::raw()`（handle.rs:25-27）把 addr 截断到低 32 位（64 位平台 mmap 基址通常在 4GB 之上）——目前**零调用者**（死代码），一旦有人拿去序列化即错。

### D5【P1，已实测】destroy 语义误用 → 安全代码 UB（Root 无生命周期）

`Root`（nest.rs:498-524）持 `*const Nest`、无生命周期参数，`drop(nest)` 先于 `drop(r)` **可编译**，`Root::drop` 对已释放的 NestInner 调 `unpin_id` → UAF。探针实测：`Box<Nest>` + scope 内 `nest.root(&a)` 逃逸 + `drop(nest)` + `drop(r)` → `RefCell already borrowed` panic（nest.rs:515，读取已 free 内存；allocator 复用后即静默破坏）。audit-prod-1 曾标 High（HR-2），f6fab05 修复批次**未落地此条**，仍靠文档约束（"drop 顺序：先 r 后 nest"）。C 侧 destroy 后调 `collect/live_count/usage/scope_enter/root_*` 同样是文档约束的 UAF（HD-1 以改文档方式收口，可接受但脆弱）。

**修复方向**：Root 改经全局注册表解析（nest_id → 存活 Nest，与 C 侧 MD-2 同构）——destroy 后解析 miss → no-op，安全代码 UB 消除，且不破坏「Root 跨 collect 保活」的 API 目的（生命周期绑定方案会禁止 collect(&mut self)，不可行）。

### D6【P1】混合精确路径的静默漏报

`#[derive(Trace)]`（derive/src/lib.rs）只识别 `Gc/Option<Gc>/Vec<Gc>/*mut/Option<*mut>` 字段，**其余字段静默跳过**（`_ => {}`）。用户给结构体加一个不支持形态的引用字段（如 `Box<Gc<T>>`、tuple、数组、嵌套自定义包装）→ **编译通过、运行时漏掉引用边 → 被引对象提前回收 → UAF**。且 Header 因 P2 增 `type_tag + trace_fn` 到 **56B**（header.rs:17-25）——**所有对象**（含未 trace 的保守对象）每个多付 16B 头开销。混合路径本身的 STW 收益（热点类型 10-100× 降）成立，但漏报是安全属性破坏，比收益优先级高。

**修复**：derive 对已知 GC 容器形态（Box/Rc/array/tuple 包裹 GC 类型）生成 compile_error；文档显著标注「未列出形态必须手写 Trace」。

### D7【P1】可观测性缺口（详见 §2）

无 STW 计时、无碎片率、无存活字节、无 pin 泄漏、无 Handle 失效计数；C 侧只有 live_count + usage（高水位，**collect 后不下降**，误导）。

---

## 2. 可观测性：现有诊断够吗？

| 现有 | 语义 | 缺口 |
| --- | --- | --- |
| `live_count()`（nest.rs:543） | 存活对象数（非字节） | 无存活字节 |
| `heap_usage()`（nest.rs:553） | **bump 高水位，永不下降** | collect 后报满值，误当"当前占用"；C 侧 `gn_nest_usage` 同语义 |
| `leak_report()`（nest.rs:548） | MarkStats：scanned/words/candidates/**magic_rejected**/edges（仅保守路径） | ① 无 STW 时长；② 无累计计数（仅上次 collect）；③ **C FFI 无对应入口**——C 消费端完全无法观测误标 |
| — | — | 无碎片率（free 总量 / 最大连续块 / 死碎片数） |
| — | — | 无 pins 泄漏诊断（C 用户忘 `gn_root_unregister` → 对象永驻，不可见） |
| — | — | 无 Handle 失效计数（每次 collect 杀死多少 Handle） |
| — | — | borrows 表无界增长（D2）无指标 |

**建议（80/20）**：一个 `Nest::stats()` 返回 `{ live_bytes, live_count, free_bytes, free_blocks, largest_free_block, last_collect_ms, pins, roots, magic_rejected, edges }`——全部 O(1)/O(free_blocks)，一次 collect 内顺手记 `last_collect_ms`（`Instant` 差值，一行）。C 侧加 `gn_nest_stats` 透出。这是全部观测需求的最小集合。

---

## 3. 性能：STW 影响与 alloc 路径

### 3.1 STW（实测复跑，单样本，本机 release）

| 指标 | README 声称 | 本机实测 | 说明 |
| --- | --- | --- | --- |
| alloc 吞吐 | 3.0M obj/s | 3.16M obj/s | ✓ 同量级 |
| collect STW | 17.5ms/50K | **7.37ms/50K** | 机器/状态差异 2.4×，单样本不可比 |
| churn | 3.7M obj/s | 4.74M obj/s | ✓ 同量级 |

**线性外推（STW ∝ 存活堆字节，mark 逐字扫）**：50K→~7ms；100K→~15ms；200K→~30ms；1M→~150ms。

- **游戏 16ms 帧**：50K 存活堆的 collect ≈ 半帧；100K 即超帧预算；且 alloc 50K 对象本身 ≈ 16ms（316ns/obj）。**结论：每帧 collect 在现设计下不可行**——PDR 自定位「阶段性任务堆」（关卡加载/场景切换时 collect）是正确的使用形态；帧循环场景必须等 P2 分代/精确 mark，或接受每帧零回收、阶段末一次性清。
- **服务 p99**：collect 是同步全停。任何跨 collect 的在途请求 +17ms（本机 7ms）。p99 < 50ms 的服务，17ms 级停顿直接吃掉预算。缓解：请求间隙批处理 collect、单 Nest 存活上界 ~50K、或按请求建 Nest（destroy = 免费）。
- **churn 3.7-4.7M/s 的前提**：每轮全部对象死亡 → free-list 每轮完全合并——**这是最优情形**；部分存活 + 碎片（D1）下 alloc 塌陷为 O(free blocks)。

### 3.2 alloc 路径成本分解（316ns/obj）

| 成本项 | 占比估计 | 优化空间 |
| --- | --- | --- |
| 整块零填充 80B（C1 硬前提） | ~30% | 不可省（Miri 契约） |
| addr_index + id_index 两次 HashMap 插入（nest.rs:437-439） | ~40% | 大块换 bitmap（M-3 已备）；或 free-list 尺寸分桶索引（仅碎片触发时） |
| roots HashSet 插入 + `GC::drop` 立删（`let _ = s.alloc()` 模式 = 每 alloc 一次 insert+remove） | ~20% | 语义必需（scope 内 GC 即 Root）；可改为 guard 批量登记（GC 存活期间统一登记）——收益有限 |
| free-list first-fit 扫描 | 0%（无碎片时）→ 100%（碎片时） | 见 D1 |

**80/20 判断**：alloc 路径不值得优化——316ns/obj 对绝大多数消费场景足够；**真正该优化的是 D1（碎片 → alloc 塌陷）与 STW 的线性增长**，两者都指向「别让堆进入碎片态 / 别让存活堆长大」，属使用形态问题而非分配器微优化。

---

## 4. 并发/扩展

**现状**：`NestInner` 含 `*mut u8` → `Nest: !Send + !Sync`（类型层封锁跨线程，Rust 侧安全）。`Handle<T>`（T: Send）可跨线程移动，但**无任何安全方式在异线程消费**（Nest 不可引用）→ Handle 实为「线程内弱引用」。C 侧无类型封锁：全局注册表 Mutex（c_api.rs:42-47）+ `unsafe impl Send for NestPtr` + `resolve_nest` 锁外返回 `&'static Nest`（c_api.rs:54-58）——**Mutex 只串行化查表，不保护 Nest 本体**；两线程共享同一 nest 指针调 gn_ API = 数据竞争（RefCell borrow 无锁），goose.h 已声明「单 Nest 限单线程」（文档约束，无强制）。

**工程后果**：
- 服务端线程池场景 → 每线程独立 Nest + 每请求 destroy——这其实是**正确的使用形态**（线程本地 arena 是成熟模式），不构成缺陷；
- 跨线程对象传递（工作线程消费主线程产物）→ 安全 Rust 内**不可行**，必须值拷贝/序列化——这是 Handle 跨边界叙事的硬边界，roadmap 的「跨线程 Handle 注册表」是唯一出路，且代价是 Nest 全局锁（mark STW × 锁竞争，双倍停顿时长）；
- 分代/并行 mark 在 !Sync + STW 语义下改造面大。

**取舍判断**：单线程是**正确的 MVP 决策**，不要为不存在的工作负载做共享 Nest。多线程需求出现时，第一版答案应该是「每线程 Nest + 线程间值拷贝」，而不是共享 GC。roadmap 第 4 项（跨线程 Handle 解析）降为「有真实消费方再做」。

---

## 5. 工程判断：哪些是过早优化，哪些是真坑（80/20）

### 不该做（过早优化，YAGNI）
| 项 | 判断依据 |
| --- | --- |
| 分代/半空间（roadmap #2） | 需要「每帧 collect + >50K 存活」的真实负载才成立；现阶段 PDR 定位（阶段性堆）不需要。等一个消费场景再动。 |
| 小对象池（roadmap #3） | 56B 头放大只在超高对象数敏感；先量后做（D7 stats 的 live_bytes 就是量化工具）。 |
| 多线程 Nest（roadmap #4） | 无消费方；每线程 Nest 覆盖 95% 用例（§4）。 |
| 32 位目标（roadmap #5） | 无嵌入式需求信号前不做。 |
| alloc 微优化（§3.2） | 316ns/obj 不是瓶颈；碎片才是。 |
| `Handle::raw()` | 零调用者死代码——删掉或改 64 位打包，不要留一个会截断地址的公开 API。 |

### 必须做（真坑，按 P0/P1）
| 优先级 | 项 | 一句话理由 |
| --- | --- | --- |
| **P0** | D1 碎片化 OOM/abort | 已实测 C 侧进程死亡，违反头文件契约；且碎片态是**正常使用**（混合尺寸 + 部分存活）的自然结果，不是滥用。 |
| **P1** | D2 borrows 表无界增长 | 一行修复，消除长运行静默泄漏。 |
| **P1** | D5 Root 安全代码 UAF | 已实测；"生产就绪"声明的 Rust 安全面被此击穿。注册表方案与现有 C 侧架构同构，成本低。 |
| **P1** | D6 derive 静默漏报 | 安全属性破坏（提前回收 UAF），比收益优先级高。 |
| **P1** | D7 观测四件套（STW/碎片/存活字节/pin） | 所有退化模式（D1-D4）都是"看不见的恶化"，四件套是让它们可见的最小成本。 |
| **P2** | D3 误标观测（C 侧 leak_report）、D4 文档/失效计数、C 侧 destroy 契约表 | 文档 + 指标，无代码风险。 |

### 80/20 结论
**80% 的生产风险集中在 D1（碎片）与 D5（Root UAF）两个缺陷 + D7 观测缺失**；三者修复成本合计 < 300 行。其余（分代、多线程、小对象池、32 位）全部是需求驱动项，不预先做。

---

## 6. 发布/采用风险

1. **"生产就绪"声明与证据错位**：版本 0.1.0、7 个 commit、MVP 已知限制仍列出「多线程未实现」；README 状态表把 P0-P2 全部 ✅。已知未闭环：Root UAF（audit-prod-1 HR-2 标 High 未修）、碎片 abort、Miri 证据力高估（audit-prod-1 HR-4：14 处 int→ptr cast 在 Tree Borrows 检查域之外，堆指针流未被 TB 验证）。建议：README 状态表逐项标注「已修/文档化约束/待修」，或直接标注 0.2.0 前堵住 P0。
2. **crates.io 采用障碍**：
   - 名 `goose-gc`（goose 被占）可接受；keyword 合理；但 **MSRV 未声明**（用 LazyLock，实际 ~1.80+），需 Cargo.toml `rust-version`；
   - **文档全中文**——crates.io 国际受众直接流失，README 至少给英文摘要 + 安全契约表（English safety contract 是 unsafe crate 的 adoption 前提）；
   - 与 rust-gc/shifgrethor（精确、类型辅助）和 bumpalo（区域、无环）相比，**定位真实且独特**：零侵入 + 环形回收 + C FFI 三合一没有现成替代。但「安全代码可触发 UB 的文档化 footgun」（Root、C destroy 契约）在 Rust 生态是劝退项——Audit 社区对「unsafe 库靠文档免责」容忍度极低。
3. **C 侧采用**：gn_ ABI 简单实用，但 D1 的碎片 abort 是 C 消费方的**硬阻断**（内存压力路径上承诺 NULL 却杀进程）；`gn_nest_usage` 高水位语义需改名/文档化（`gn_nest_high_water`）。
4. **基准可信度**：单样本 bench（harness=false，CI bench 冒烟每次一个样本）波动 2.4×（STW 7.4 vs 17.5ms），任何"+x% 性能提升"的断言都无统计支撑（与 L0 的 D-038 记录一致）。建议 CI bench 至少 3 样本取中位，或明确标注 single-sample 局限。
5. **CI "三平台"**：实际 2 OS（ubuntu + windows）+ Miri 独立 job，无 macOS（`.github/workflows/ci.yml` 91 行）。宣称「三平台 CI」需修正为「双平台 + Miri」，或补 macOS job（mmap 路径在 macOS 的 MAP_ANONYMOUS=0x1000 分支目前**从未被 CI 编译验证**——ffi.rs:34-36 的 `#[cfg(not(target_os="linux"))]` 覆盖 macOS/BSD，属未验证代码路径）。

---

## 7. 生产风险清单（分级 + 触发条件）

| 级 | ID | 风险 | 触发条件 | 证据 |
| --- | --- | --- | --- | --- |
| **P0** | D1 | 碎片化 → Rust panic / **C 侧进程 abort**（违反 goose.h「堆满返回 NULL 不 abort」） | 混合尺寸/对齐 + 部分存活长运行；任何 C 消费端 | 探针实测：Rust panic nest.rs:302；C abort exit 0xc0000409；c_api.rs:260 预检失效；goose.h:22 契约 |
| **P1** | D2 | borrows 表无界增长（静默内存泄漏，随历史访问对象总数） | 长运行 + with/with_mut 访问后被回收 | nest.rs:117/130 只增不删；sweep 不清理（scan.rs:90-129）；仅 destroy_all 清（scan.rs:151） |
| **P1** | D5 | Root 安全代码 UAF（drop(nest) 先于 drop(r) 可编译） | 任意 Rust 用户按自然顺序 drop | 探针实测 panic nest.rs:515；Root 无生命周期（nest.rs:498-524）；audit-prod-1 HR-2 未修 |
| **P1** | D6 | derive(Trace) 静默漏报引用边 → 提前回收 UAF | 用户使用未支持字段形态（Box/Rc/array/tuple 包 GC） | derive/src/lib.rs `_ => {}` 静默跳过；Header 56B 全对象多付 16B（header.rs:17-25） |
| **P1** | D7 | 观测缺失：STW/碎片率/存活字节/pin 泄漏不可见；C 侧无误标观测 | 所有生产场景的退化早期 | nest.rs:548-557；c_api.rs 无 stats 入口；heap_usage 为高水位 |
| **P2** | D3 | 误标累积 → 静默保留 → 堆提前耗尽（与 D1 汇合） | 载荷含指针形态数据（hash/打包 id/基址） | leak_report 仅 Rust；edges 无法区分真假边 |
| **P2** | D4 | Handle 失效风暴 + 生命周期悬崖；raw() 截断地址 | collect 后复用 handle；有人用 raw() 序列化 | handle.rs:25-27 零调用者；D2 弱引用语义 |
| **P2** | C2 | C 侧 destroy 后 UAF 靠文档约束（HD-1 收口方式） | C 调用方误读契约 | goose.h 已列「不得再调用」清单；无运行时守卫 |
| **P2** | T1 | macOS mmap 分支从未被 CI 编译 | 用户在 macOS 构建 | ffi.rs:34-36 `cfg(not(target_os="linux"))`；CI 仅 ubuntu+windows |
| **P2** | B1 | 单样本 bench 波动 2.4×，性能断言无统计支撑 | CI 门禁/发布说明引用 bench 数值 | 本机 STW 7.37 vs README 17.5ms |

---

## 8. 优先级排序（修复顺序建议）

**P0（发布/生产前必须）**
1. D1：bump 满改 checked——C 侧 NULL（契约兑现）、Rust 侧 `Err` 或明确 panic 文案；前导 pad ≥16B 回表；补「部分存活混合尺寸」碎片 stress 测试（现有 stress 全死 churn 覆盖不到）。

**P1（0.2.0 前）**
2. D2：sweep 对 doomed 对象 `borrows.remove(id)`（一行）。
3. D5：Root 改注册表解析（nest_id → 存活 Nest，destroy 后 no-op）。
4. D6：derive 对未支持 GC 形态 compile_error + 文档「未列出形态必须手写 Trace」。
5. D7：`Nest::stats()`（含 last_collect_ms）+ `gn_nest_stats`；`heap_usage` 改名或标注高水位。

**P2（按需）**
6. D3：C 侧 leak_report 透出。
7. D4：Handle 失效计数（Header 加 ever_exported 位，sweep 时累计）；删除或修复 `Handle::raw()`。
8. T1：CI 补 macOS job（或删 0x1000 分支声称）。
9. B1：bench 多采样取中位。
10. 分代/多线程/小对象池/32 位：**全部等真实消费场景**（§5）。

**明确不做**：alloc 微优化、共享 Nest 并发 GC（§5）。

---

## 9. 验证方法与残留风险

- 探针源码：`/tmp/goose-probe`（repo 外，未触碰 D:/goose 任何文件；`git status` 仅 docs/decisions/chain.md 有工作区改动，系既有未提交状态，与本审计无关）。
- bench 复跑为单样本（本机 Windows release），与 README 数值的差异在既有声明波动范围内。
- 残留风险：
  1. D5 修复方案（注册表）会引入一次全局 Mutex 查表/每次 Root drop——频率极低（外部 pin），可接受；未实测。
  2. D6 compile_error 检测需覆盖的形态清单（Box/Rc/array/tuple 包裹）未穷举，以「已知形态拦截」为底线即可。
  3. 碎片量化（D1 修复后）依赖真实分配序列，建议在补的 stress 测试中断言「碎片态下 alloc 返回 NULL/Err 而非 panic/abort」。
  4. 本审计未重跑 Miri（nightly 未装）；int→ptr cast 在 TB 检查域外的问题沿用 audit-prod-1 HR-4 结论。
  5. 任务模板路径问题（L0）：`C:/Users/Nuctori/.pi/decision-auditor/chain.md` 本轮仍 ENOENT，`D:/goose/docs/decisions/chain.md` 兜底生效且工作区已改未提交——**模板注入路径文本未修**，请主 agent 确认兜底即最终方案或排期修复。

---

## 10. 结论一句话

GOOSE 的**正确性主干**经两轮审计 + 43 测试 + 探针验证成立；**生产风险不在算法而在演化层**——碎片化会把「好用」变成「C 进程死亡」，观测缺失让所有退化都不可见；堵住 D1（P0）+ D2/D5/D6/D7（P1）约 300 行即可让"生产就绪"声明成立，其余（分代、多线程、小对象池）全部是过早优化，等消费场景再做。
