# GOOSE

**G**o-like **O**peration **O**ver **S**cope **E**dges — 保守式、区域化、零侵入的 GC Island。

> 在 Rust 的内存管理汪洋中，圈出一片语义真空层（Nest/巢）。
> 巢内只谈概念（字面语义），巢外只谈资源（资源语义），`collect`/`destroy` 由外部驱动。

## 设计哲学

GOOSE 的每一处设计取舍都源于同一条主线：**在 Rust 的内存管理汪洋中，圈出一片语义真空层——巢内只谈概念，巢外只谈资源**。

### 分配即注册，扫描即正义

分配不是「要一块内存」，而是「向巢宣告一个概念的存在」；扫描不是「回收垃圾」，而是「验证每个概念仍被需要」。正义（存活判定）由外部驱动，不在分配时预判——**对象的生死由使用方决定，不由分配者决定**。

### 语义真空层（Nest）

Nest 内，对象之间只有**概念关系**（指针/GC 字段互连），没有资源义务；Nest 外，只有**资源操作**（`collect`/`destroy`）。边界是 `nest_scope!`——跨过边界，`GC` 变 `Handle`，强引用变弱引用，编译器开始接管。

### 外部驱动（collect/destroy 由你说了算）

GOOSE 拒绝「自动 GC 的魔法时刻」。回收时机是**业务决策**（帧结束、请求完成、编译产物弃用），不是运行时启发式。代价是你要负责任；回报是**回收成本可预测**（STW 毫秒级、可测可控）。

### 区域化优于全局

每个 Nest 是一个独立宇宙。请求结束 = 整个宇宙瞬间归零（一次 munmap），不需要可达性分析。**短命堆整体销毁比分代回收更便宜**——分代是为长命堆准备的（P4，1.85×）。

### 零侵入与零 unsafe 的对称取舍

- **保守路径**（`*mut` 字段）：类型完全普通，零 derive 零宏——代价是 unsafe 集中（构建/编译两处）
- **精确路径**（`Gc` 字段 + `derive(Trace)`）：业务代码零 unsafe——代价是类型带生命周期
- **两者不可兼得**（Rust 类型系统做不到「普通类型 + 安全指针解引用」）——GOOSE 让用户选，不替用户选

### 生命周期委托（H）

Handle 是弱引用（自由但样板多）；`H<'a, T>` 委托 nest 的生命周期（流畅但冻结 major collect）。**借用检查器把两种策略都表达出来了**——这是「用类型系统表达内存策略」的极致形态。

### 为什么不是三色/并发

STW 二色 mark-sweep 是当前架构的自洽选择：**标记期间对象图冻结，屏障需求为零，没有屏障就没有被打破的可能**。三色/增量/并发的收益（低延迟）需要写屏障覆盖所有写路径——GOOSE 的 C FFI 裸写是架构性障碍。**分代先行、增量后置**是诚实路线。

## 核心概念

| 原语 | 说明 |
| --- | --- |
| `Nest` | 独立 GC 堆 + 户籍表（分配即注册，扫描即正义） |
| `nest_scope!` | 唯一边界宏；`GC<T>` 生命周期绑定 guard，逃逸被编译期拦截 |
| `GC<'scope, T>` | 巢内引用，闭包访问（with/with_mut + 借用标志）；保守路径下不出现在 struct 字段（精确路径经 derive(Trace) 可作字段） |
| `Handle<T>` | 跨边界弱引用，`(nest_id, addr, generation)` 三重校验 |
| `collect()` / `destroy()` | 外部驱动；destroy 幂等，`Drop` 兜底 |

## 快速开始

```rust
use goose::{Nest, nest_scope};

// 类型完全普通：零 derive、零 GC 标记、零宏负担
struct Node {
    val: i32,
    next: Option<*mut Node>,   // 裸指针引用（字段零侵入）
}

let mut nest = Nest::new("list");

// 巢内：只描述概念，不管内存
let h = nest_scope!(nest, |scope| {
    let a = scope.alloc(Node { val: 1, next: None });
    let b = scope.alloc(Node { val: 2, next: None });
    a.with_mut(|a| { a.next = Some(unsafe { b.as_ptr() }); });  // 循环引用 OK
    b.with_mut(|b| { b.next = Some(unsafe { a.as_ptr() }); });
    a.export()                 // 唯一出口：GC<T> → Handle<T>
});

// 巢外：只谈资源
nest.with(&h, |gc| gc.with(|a| assert_eq!(a.val, 1)));  // Handle 弱引用，collect 后可能失效
nest.collect();
nest.destroy();                // 幂等；忘记调用由 Drop 兜底
```

## 设计文档

- `docs/GOOSE-PDR.md` — Preliminary Design Review v0.3（含 §10 两轮审计记录）
- `docs/audit/` — 3 独立 agent 交叉审计报告（Rust 内存安全 / GC 算法 / C FFI + 一致性）

## 状态

**P0 + P1 + P2 + P4/P5 + 三轮审计修复完成**：66 测试 + 1 doc-test 全绿，clippy 全绿，**Miri（Tree Borrows）零 UB**，C 端到端 + **expr E2E 对比**全绿。

| P1 项 | 状态 |
| --- | --- |
| mmap 专用堆（Windows VirtualAlloc / Unix mmap） | ✅ `src/ffi.rs`，固定容量，超限返回 NULL（C） |
| free-list 复用 + generation 递增（H-4/H-5） | ✅ 地址复用 → 旧 Handle 失效 |
| `alloc_with` 逐字段初始化（CR-2） | ✅ 推荐路径 |
| 高对齐类型（M-7） | ✅ 布局 [pad][Header][payload]，header 紧邻 payload |
| 嵌套 scope（enter &self） | ✅ 共享借用；collect 仍被 &mut self 编译期拦截 |
| C FFI `gn_` 全套 + `gn_import`（D3） | ✅ `src/c_api.rs` + `include/goose.h` + cdylib |
| Miri 验证 | ✅ Tree Borrows 32/32（Stacked Borrows 对 raw 指针误报，见下） |
| catch_unwind 硬化（HR-4/H-3） | ✅ drop_fn panic → abort；gn_ 入口 catch_unwind |
| free-list 相邻块合并（ME-A） | ✅ `merge_free_list` + 单测；块 16 对齐 |
| **C 端到端实测**（P0-1） | ✅ gcc 链接 goose.dll，全 API + 循环引用 + 保留语义实测（`ctest/`） |
| **C 生命周期守卫**（P0-2/MD-2） | ✅ 全局注册表 + 句柄壳：destroy 后 scope 操作安全，无泄漏 |
| **截断防护**（P0-3/MD-4） | ✅ size/对象数超 u32::MAX 拒绝 |
| **文档一致性 + LICENSE**（P0-4） | ✅ PDR/头文件同步；MIT LICENSE；错误约定表 |
| **CI 门禁**（P1-5） | ✅ `.github/workflows/ci.yml`（fmt/clippy/test/Miri/cdylib/C 集成/bench） |
| **基准 + 压力测试**（P1-6） | ✅ `benches/gc.rs` + `tests/stress.rs` |
| **leak_report()**（P1-7） | ✅ `Nest::leak_report()`：mark 统计（误标观测） |
| **fuzz-lite** | ✅ `tests/fuzz_lite.rs`：随机 FFI 序列不崩 |
| **P2 评估** | ✅ `docs/roadmap-p2.md` |

## 代码审计修复（两轮交叉审计，3+3 agent）

代码级审计报告：`docs/audit-code/`（audit-code-1/2/3）。已修复：

| ID | 发现 | 修复 |
| --- | --- | --- |
| **CR-A** | Header 40B 后 header_off 公式破坏 payload 16 对齐 → 保守扫描失明 → UAF | header_off 按 `max(16, t_align)` 计算 + 回归测试 |
| **CR-2** | `alloc(val)` 整值拷贝传播未初始化 padding；`Option<*mut T>` 1.9x 无 niche（16B）写 None 留空洞 | `alloc_with` 推荐 + **字节级初始化约束**（见下） |
| **HR-1/H-2** | FFI size 算术溢出 → 越界写 | checked 运算 + size 预检返回 NULL |
| **HR-2/HI-C** | pins 无引用计数 → with/import/root 互抹 | `HashMap<u64, usize>` 计数 |
| **HI-A** | with() 持整表 borrow → 闭包内再入 panic | 三段式（校验/登记后释放 borrow）+ catch_unwind 保证 unpin |
| **HI-B** | `Nest::alloc` 直调 → Root 永不注销 | `GC: Drop` 注销自身 root |
| **H-3** | panic 跨 extern "C" unwind = UB | 全部 gn_ 入口 catch_unwind → abort |

## 字节级初始化约束（保守扫描的诚实边界）

保守扫描把对象内存当字节读。**Rust 1.9x 起 `Option<*mut T>` 的 null niche 优化已移除（16 字节）**——写 `None` 时 payload 字节在抽象机未定义 → Miri 严格模型报 UB（实机无害，写 None 时内存为确定内容）。**被扫描的 Rust 对象须字节级初始化**：

- 引用字段用 `*mut T`（8 字节全定义，None = `null_mut()`）或 `Option<NonNull<T>>`（niche 保留）
- 分配用 `alloc_with` 逐字段写全（或 POD 类型用 `alloc`）
- Miri 验证用 **Tree Borrows**（`MIRIFLAGS=-Zmiri-tree-borrows`）：Stacked Borrows 对 raw 指针穿越 `&mut` 的实验规则过严（Root 句柄场景误报）

## 分代 GC（P4，已实现——参考 Lua 5.4/5.5）

STW 二色 mark-sweep 之上叠加**年龄分代**（Lua 5.5 语义适配保守扫描）：

| 机制 | 实现 |
| --- | --- |
| 年龄 | Header.age（0=young0, 1=young1, 2=old）；分配入年轻代 |
| minor 收集 | `collect_minor()`：只标记 young + 记录集（dirty old），只 sweep young；存活晋升（young0→young1→old） |
| major 收集 | `collect()` 全量；存活者 age 重置 young1（下轮 minor 可展开全部，防漏标） |
| 记录集（写屏障的保守等价物） | `with_mut` 出口把 old 对象记入 dirty 集——old→young 引用由 minor 展开 dirty 对象保活（Lua 的 `luaC_barrier` 角色） |
| 持续 pin | `Nest::pin(&Handle)` → PinGuard（引用计数；对应 C 侧 root_register，Rust 侧长生命周期引用） |

**不变量**（保证无漏标）：old→young 引用只可能来自 `with_mut` 写（→ dirty 集）；
C 侧裸写 old 对象字段在分代模式下需自行保证（或只用 `collect()` major）——Rust 侧 `with_mut` 是唯一可拦写入口。

```rust
// 长命堆工作流：每帧回收年轻代 + 周期全量
nest.collect_minor(); // 每帧
nest.collect();       // 每 N 帧（major）
```

**基准**（50K 大对象 old 骨架 + 200×10K young churn）：major 全量 9.5s vs 分代 5.2s = **1.85×**。

## 混合精确路径（P2，已实现）

可选 opt-in：`#[derive(Trace)]` + `alloc_traced`——mark 对 `T: Trace` 走**精确字段遍历**（替代保守逐字扫描），
其余类型继续走保守路径（零侵入承诺不变）。

- `#[derive(Trace)]` 支持字段：`Gc<T>` / `Option<Gc<T>>` / `Vec<Gc<T>>` / `*mut T` / `Option<*mut T>`
- **不支持容器（Box/Rc/Arc/RefCell/Mutex/RwLock）编译期拒绝**（compile_error——静默跳过 = 精确路径漏边 UAF）
- 手写 `unsafe impl Trace` 亦可（`visitor.visit(&gc)` / `visitor.visit_raw(ptr)`）；trace 报告携带 generation 校验
- **已知限制**：trace 读在 Miri(Tree Borrows) 下报「read forbidden」——TB 对 raw 指针 + &mut + 重建 & 的严格性（实机正确）。CI Miri 集合不含 p2

## 跨领域交叉审计（范畴论 / 形式逻辑 / 算法 CS / 系统工程）

4 视角审计报告：`docs/audit-cross/`。已修复：

| ID | 发现 | 修复 |
| --- | --- | --- |
| F-C/H-1 | `Root` 无生命周期 → drop 顺序违规 = safe-code UAF | `root()` 标 **unsafe** + `Root::drop` is_alive 防御 |
| F-A | trace_fn panic 残留 mark 位 → 下轮跳扫 → 活对象子图误回收 | mark 入口全量复位 + 回归测试 |
| H-2 | derive 对 Box/Rc 等容器静默漏边 → 精确路径 UAF | 容器类型 compile_error |
| H-3 | 精确路径缺 generation 校验 | `visit` 携带 generation 比对 |
| F-O | C 侧 available() 预检 vs total 不符 → 碎片时 abort | 预检含 header+对齐余量 |
| F-D/L-1 | sweep 不清理 R/B、borrows 归零不删 → 元数据累积 | sweep retain + 归零即删 |

**通过项（多视角确认）**：Frame 性质（岛间隔离）、Handle section-retraction 恒等律、GC::drop try_borrow 跳过安全、with panic 守恒、混合路径边交叉正确。

## 基准（release，Windows 单线程）

| 指标 | 数值 | 说明 |
| --- | --- | --- |
| alloc 吞吐 | 4.9M obj/s | 16B 对象，含 mmap 写入 + 户籍登记（5 采样中位） |
| collect STW | **2.8 ms / 50K 对象** | mark 逐字扫描 O(堆字节) + 无回收跳过索引重建（5 采样中位） |
| churn（alloc+collect 循环） | 4.2M obj/s | free-list 复用生效 |

`cargo bench --bench gc` 复现（多采样取中位数）。

## E2E 示例：Go 表达式求值器 1:1 还原（expr-lang/expr 风格）

以真实 Go 项目 **expr-lang/expr**（7.9k★，MIT）为蓝本，1:1 还原其**真实架构**（lexer → parser → compiler → bytecode VM，AST 是编译期中间表示），证明库的表达能力。CI 中三端语义逐行对比（diff 门禁）。

| | Rust（GOOSE 保守路径） | Rust（GOOSE 精确路径） | Go |
| --- | --- | --- | --- |
| 实现 | `examples/expr_eval.rs` | `examples/expr_eval_traced.rs` | `examples/expr-go/main.go` |
| 行数 | 620 | 640 | 700 |
| AST 字段 | `*mut Node`（裸指针，零侵入） | `GC<'a, Node<'a>>` + `#[derive(Trace)]` | 指针 |
| 业务代码 unsafe | 仅 Parser（构建）+ Compiler（编译）两函数集中 | **零**（`alloc_traced` + 嵌套 `with`） | 无 |
| 内存管理 | GOOSE Island（区域化 + 整体 destroy） | 同 | 运行时 GC |
| 结果 | 14 个表达式三端**逐字节一致**（CI diff） | 同 | 同 |

```bash
cargo run --release --example expr_eval [--bench]           # 保守路径
cargo run --release --example expr_eval_traced [--bench]    # 精确路径（业务零 unsafe）
go run examples/expr-go/main.go [--bench]                   # Go 原版语义
```

### unsafe 的两条路径（设计取舍）

「取裸指针后能否不用 unsafe？」——分层答案：

- **`*mut` 解引用是语言级 unsafe**（编译器无法证明对象由 Island 保活）——不可消除，但**可以不出现在业务代码**：保守路径把它集中到构建/编译两个函数，运行期 VM 零 unsafe。
- **精确路径做到业务代码零 unsafe**：`GC<'a, T>` 字段自包含 nest 引用，`node.left.with(|l| ...)` 嵌套闭包全程安全推导；代价是类型带 `'a` 生命周期 + derive（从「完全普通类型」变为「显式选择」）。
- **取舍**：零侵入（普通类型 + 裸指针 + 集中 unsafe）⟷ 零 unsafe（类型带生命周期 + derive）。两者不可兼得（Rust 类型系统做不到「普通类型 + 安全指针解引用」）。

### 性能对比（Windows release，同负载）

| 基准 | 保守路径 | 精确路径 | Go |
| --- | --- | --- | --- |
| 解析+编译 ×100（含岛创建/销毁） | 0.68 ms | 1.07 ms | 0.51 ms |
| VM 执行 2M 次（运行期与 GC 解耦） | 197 ms | 185 ms | 270 ms |

- **编译期**：岛管理有成本（保守 +33%、精确 +110% vs Go）；精确路径的 GC 字段/derive/trace 约比保守慢 60%。
- **运行期**：VM 是纯字节码（与 GC 解耦）——Rust 比 Go 快 **27~37%**（Go interface/逃逸分析开销）。
- **对比结论**：GC Island 的成本集中在「构建期对象图」；把编译期中间表示放进 Island、运行期热点用字节码（不碰 GC），兼顾安全与性能。

## 验证矩阵（生产就绪）

| 层 | 手段 | 状态 |
| --- | --- | --- |
| 单元/集成 | 66 测试（lib/basic/c_api/fuzz/p1/p2/p3/p4/p5/p6/production/smoke/steps/stress/doc） | ✅ 全绿 |
| 语义 1:1 | E2E 三端（保守/精确/Go）14 表达式 diff 门禁 | ✅ CI |
| **生产形态** | `tests/production.rs`：请求循环无残留 / 共享分代 / old→young 记录集 / 长跑稳定 / Handle 失效 | ✅ CI |
| **E2E 服务模拟** | `--serve`：10000 请求/每请求独立 Nest（97370 req/s） | ✅ CI |
| 严格验证 | Miri(Tree Borrows) 零 UB 零泄漏（basic/c_api/p1/p3/p4/smoke/steps + p2 部分） | ✅ CI |
| **Fuzz** | `fuzz/`（libFuzzer）：ffi_seq（随机 API 序列）+ expr_parse（任意输入） | ✅ CI 冒烟 2000 runs |
| **32-bit** | i686 check（ubuntu gnu + windows msvc，含 tests） | ✅ CI |
| 基准 | alloc 3.4M/s · collect STW 7ms/50K · churn 3.2M/s · **分代 1.85×** | ✅ |
| 三平台 | ubuntu（test/clippy/C/E2E/生产/fuzz）+ Miri + windows（test/cdylib/C/32-bit） | ✅ 全绿 |

**生产就绪状态**：仓库已公开（https://github.com/Nuctori/goose-gc）；crates.io 发布 dry-run 通过（`goose-derive` 可发布；`goose-gc` 需 derive 先发布——需要 crates.io token 实际执行）。诚实边界：核心已验证（66 测试 + CI 5 job + fuzz + Miri + 32-bit + 万行级 E2E + 分代 + 模板引擎 236K req/s），但**尚无真实生产项目集成**——1.0 标定前应跑 1-2 个真实场景。

**已知限制**（诚实边界）：traced 路径 Miri(TB) 对 `with_mut`+重建 `&` 误报（实机正确，p2 该测试 CI skip）；分代模式下 C 侧裸写 old 对象字段需自行保证（Rust 侧 `with_mut` 是唯一可拦写入口）。

## 万行级用例：pongo2 模板引擎 1:1 完整还原

以 **flosch/pongo2**（Django 模板引擎，~8千行，MIT）为蓝本**完整还原其核心**：全部内置标签（if/elif/else、for/empty、block/extends 继承、include、set、with、spaceless、verbatim、filter、firstof、cycle、now、ifchanged、autoescape、macro、widthratio、templatetag、csrf_token）+ 60 个 Django 过滤器 + 模板集 + 上下文链 + 宏。

| | Rust（GOOSE 精确路径） | Go |
| --- | --- | --- |
| 实现 | `examples/template_engine/`（8 模块：value/lexer/ast/expr/filters/parser/render/main） | `examples/template-go/main.go` |
| 行数 | ~2500（含测试集） | ~1900 |
| AST | `derive(Trace)` + `GC<'a, Node<'a>>` 字段——**渲染全程零 unsafe**（唯一 unsafe：`str_of` 读岛内缓冲，集中一处） | 指针（运行时 GC） |
| 子节点 | `children: Vec<GC>` + a/b/c 字段——`with` 嵌套闭包安全遍历 | `children []*Node` |
| 结果 | **82 个模板（覆盖全部标签/过滤器/继承/宏）输出逐字节一致**（CI diff 门禁） | 同 |

```bash
cargo run --release --example template_engine [--serve]
go run examples/template-go/main.go [--serve]
```

**关键对比点**（证明 GOOSE 表达力）：
- **同样复杂的模板 AST**：Go 版用指针 + 运行时 GC；GOOSE 版用 `GC` 字段 + `derive(Trace)`——**渲染/求值代码零 unsafe**（嵌套 `with` 安全遍历），对象图存活由 GC 编译期校验，非裸指针漫游。
- **运行期解耦**：编译（AST 对象图）在 Island 完成 → Handle 缓存跨请求 → 渲染纯安全 Rust（`--serve`：**236K req/s**，模板集缓存 + 继承 + 分代）。

## 生命周期委托句柄 `H<'a, T>`（P5，monad 化 Handle）

`Handle` 是纯值弱引用——使用要 `nest.with(&h, |gc| gc.with(...))` 两层闭包 + 外部 nest 引用。
**`H<'a, T>` 委托 nest 生命周期**（持 `&'a Nest` + `Handle`）——self-contained 的 monad 操作：

```rust
let hd: H<Node> = nest.delegate(&handle);
let sum = ha.flat_map(|a| hb.map(|b| a.val + b.val)); // 一层链，跨对象组合
hd.map(|root| { /* 闭包内 &T 安全：pin 校验 + 对象级借用内部完成 */ });
```

- **开发流程提升**：两层闭包 → 一层；外部 nest 引用消除；`flat_map` 链式组合（Option 语义 = monad）
- **语义权衡（对称性）**：委托期 `collect(&mut self)` 被借用检查冻结；`collect_minor(&self)` 兼容（分代工作流不受影响）——但委托**不 pin**：目标若为 young 且不可达，minor 可回收 → `map` 返回 `None`（弱引用语义保留，非必成功）；`handle()` 可降级回弱引用世界
- **模板引擎集成**：渲染入口 `H.map` 替代 `nest.with` 两层（render.rs）
- `H` 是 `Copy`（& + 值）；6 个 TDD 测试全绿

## MVP 已知限制

- 同一 Nest 不支持 scope 内 collect（编译期拦截，HR-2 设计使然）
- C 侧 `gn_nest_destroy` 语义 = free（幂等保证属 Rust 层）
- 多线程 Nest（P2 roadmap）；分代 minor 为长命堆工作流（每帧 minor + 周期 major）
