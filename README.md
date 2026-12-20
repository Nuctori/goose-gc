# GOOSE

**G**o-like **O**peration **O**ver **S**cope **E**dges — 保守式、区域化、零侵入的 GC Island。

> 在 Rust 的内存管理汪洋中，圈出一片语义真空层（Nest/巢）。
> 巢内只谈概念（字面语义），巢外只谈资源（资源语义），`collect`/`destroy` 由外部驱动。

MITNC-1.0 · [仓库](https://github.com/Nuctori/goose-gc) · [PDR](docs/GOOSE-PDR.md) · 66 测试 + CI 5 job 全绿

---

## 设计哲学

GOOSE 的全部取舍源于一条主线：**圈出语义真空层——巢内只谈概念，巢外只谈资源**。

- **分配即注册，扫描即正义** — 分配是「向巢宣告概念存在」，扫描是「验证概念仍被需要」；生死由使用方决定，不由分配者预判。
- **外部驱动** — 回收时机是业务决策（帧结束/请求完成），不是运行时启发式；回报是**回收成本可预测**（STW 毫秒级）。
- **区域化优于全局** — 每个 Nest 是独立宇宙；请求结束 = 一次 munmap 瞬间归零，不需要可达性分析。短命堆整体销毁比分代回收更便宜。
- **零侵入 ⟷ 零 unsafe 的对称取舍** — 保守路径（`*mut` 字段，类型完全普通）与精确路径（`Gc` 字段 + `derive(Trace)`，业务零 unsafe）不可兼得，GOOSE 让用户选。
- **生命周期委托** — `Handle` 弱引用（自由但样板多）；`H<'a, T>` 委托 nest 生命周期（流畅但冻结 major collect）——借用检查器把两种策略都表达出来。
- **为什么不是三色/并发** — STW 二色标记期间对象图冻结，屏障需求为零；增量/并发需写屏障覆盖全部写路径（C FFI 裸写是架构性障碍）。分代先行、增量后置。

## 核心概念

| 原语 | 说明 |
| --- | --- |
| `Nest` | 独立 GC 堆 + 户籍表（分配即注册，扫描即正义） |
| `nest_scope!` | 唯一边界宏；`Gc<T>` 生命周期绑定 guard，逃逸被编译期拦截 |
| `Gc<'scope, T>` | 巢内引用，闭包访问（with/with_mut + 借用标志） |
| `Handle<T>` | 跨边界弱引用，`(nest_id, addr, generation)` 三重校验 |
| `H<'a, T>` | 生命周期委托句柄（monad 化 Handle：map/flat_map 一层闭包） |
| `collect()` / `collect_minor()` / `destroy()` | 外部驱动；destroy 幂等，`Drop` 兜底 |

## 快速开始

```rust
use goose::{Nest, nest_scope};

// 保守路径：类型完全普通，零 derive 零宏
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
    a.export()                 // 唯一出口：Gc<T> → Handle<T>
});

// 巢外：只谈资源
nest.with(&h, |gc| gc.with(|a| assert_eq!(a.val, 1)));  // Handle 弱引用，collect 后可能失效
nest.collect();
nest.destroy();                // 幂等；忘记调用由 Drop 兜底
```

## 使用模式

```rust
// 生命周期委托（P5）：一层闭包替代 nest.with 两层样板
let hd: H<Node> = nest.delegate(&h);
let sum = ha.flat_map(|a| hb.map(|b| a.val + b.val));  // 跨对象组合（Option 语义）
hd.map(|root| { /* 闭包内 &T 安全 */ });

// 长命堆分代工作流：每帧回收年轻代 + 周期全量
nest.collect_minor();  // 每帧
nest.collect();        // 每 N 帧（major）

// 持续 pin（跨 collect 保活，对应 C 侧 root_register）
let _pin = unsafe { nest.pin(&h) };  // PinGuard drop 时解除（须先于 Nest drop）
```

## 两条路径：零侵入 vs 零 unsafe

「取裸指针后能否不用 unsafe？」——分层答案：

| | 保守路径 | 精确路径 |
| --- | --- | --- |
| 字段 | `*mut T`（类型完全普通） | `Gc<'a, T>` + `#[derive(Trace)]` |
| 业务代码 unsafe | 集中到构建/编译两函数 | **零**（`alloc_traced` + 嵌套 `with`） |
| 代价 | unsafe 集中 | 类型带 `'a` 生命周期 + derive |
| 适用 | 现有类型零改造 / FFI | 新类型 / 希望业务零 unsafe |

**`*mut` 解引用是语言级 unsafe**（编译器无法证明对象由 Island 保活）——不可消除，但可不出现在业务代码。
两者不可兼得：Rust 类型系统做不到「普通类型 + 安全指针解引用」。

**`Gc` 字段必须配 `Trace`**（实验实证）：`Gc.addr` 在 struct 里的偏移不保证 16 对齐——保守扫描的 16 对齐过滤会跳过它 → 活对象被回收（UAF）。`#[derive(Trace)]` 精确读取 Gc 字段（无关偏移）是硬性要求；手写 `unsafe impl Trace` 等价。

**字节级初始化约束**（保守扫描的诚实边界）：Rust 1.9x 起 `Option<*mut T>` 无 null niche（16 字节）——写 `None` 时 payload 字节抽象机未定义 → Miri 报 UB（实机无害）。被扫描对象须字节级初始化：引用字段用 `*mut T`（None = `null_mut()`）或 `Option<NonNull<T>>`；分配用 `alloc_with` 逐字段写全。

## 分代 GC（P4）

STW 二色 mark-sweep 之上叠加年龄分代（参考 Lua 5.4/5.5）：

| 机制 | 实现 |
| --- | --- |
| 年龄 | Header.age（0=young0, 1=young1, 2=old）；分配入年轻代 |
| minor 收集 | `collect_minor()`：只标记 young + 记录集（dirty old），只 sweep young；存活晋升 |
| major 收集 | `collect()` 全量；存活者 age 重置 young1（下轮 minor 可展开全部，防漏标） |
| 记录集（写屏障的保守等价物） | `with_mut` 出口把 old 记入 dirty——old→young 引用由 minor 展开保活（Lua `luaC_barrier` 角色） |

**不变量**（无漏标）：old→young 引用只可能来自 `with_mut` 写（→ dirty 集）；C 侧裸写 old 字段在分代模式下需自行保证（或只用 major）。
**基准**：50K 大对象骨架 + churn —— major 9.5s vs 分代 5.2s = **1.85×**。

## C FFI

`include/goose.h` + cdylib（`goose.dll`/`libgoose.so`）：`gn_nest_new/alloc/collect/destroy/import/root_register/...` 全套。约定：失败返回 NULL/0（不 abort）；`destroy` 后 scope 操作安全返回 NULL/no-op；所有入口 catch_unwind → abort（panic 跨 FFI = UB）。

## 示例：expr 求值器（expr-lang/expr 1:1）

真实架构（lexer → parser → compiler → bytecode VM），CI 三端逐字节 diff：

| | Rust 保守 | Rust 精确 | Go |
| --- | --- | --- | --- |
| 实现 | `examples/expr_eval.rs` | `examples/expr_eval_traced.rs` | `examples/expr-go/main.go` |
| 业务 unsafe | 集中 2 函数 | **零** | 无 |
| 结果 | 14 表达式三端一致（CI diff） | 同 | 同 |

```bash
cargo run --release --example expr_eval [--bench] [--serve]
go run examples/expr-go/main.go [--bench]
```

性能（Windows release）：解析+编译 保守 0.68ms/精确 1.07ms/Go 0.51ms（岛管理成本）；VM 2M 次 保守 197ms/精确 185ms/Go 270ms（运行期与 GC 解耦——Rust 快 27~37%）。

## 示例：pongo2 模板引擎（万行级完整还原）

**flosch/pongo2**（Django 模板引擎 ~8千行）完整核心：20 标签（if/elif/for/empty/block/extends 继承/include/set/with/spaceless/verbatim/filter/firstof/cycle/now/ifchanged/autoescape/macro/widthratio/templatetag）+ 60 Django 过滤器 + 模板集 + 宏：

| | Rust（GOOSE 精确路径） | Go |
| --- | --- | --- |
| 实现 | `examples/template_engine/`（8 模块 ~2500 行） | `examples/template-go/main.go`（~1900 行） |
| AST | `derive(Trace)` + `Gc` 字段——渲染**零 unsafe**（唯一 unsafe 集中 `str_of`） | 指针（运行时 GC） |
| 结果 | **82 模板输出逐字节一致**（CI diff） | 同 |

```bash
cargo run --release --example template_engine [--serve]
go run examples/template-go/main.go [--serve]
```

**serve（生产形态）**：模板集缓存 pin + 继承 + 分代——10000 请求 **236K req/s**（CI 实测）。

## 验证与基准

| 层 | 手段 | 状态 |
| --- | --- | --- |
| 单元/集成 | 66 测试 + 1 doc-test | ✅ |
| 严格验证 | Miri(Tree Borrows) 零 UB 零泄漏 | ✅ CI |
| Fuzz | libFuzzer：ffi_seq + expr_parse（2000 runs 冒烟） | ✅ CI |
| 32-bit | i686 check（ubuntu gnu + windows msvc） | ✅ CI |
| 语义 1:1 | expr 三端 + 模板 82 行 diff 门禁 | ✅ CI |
| 生产形态 | 请求循环无残留 / 共享分代 / old→young 记录集 / 长跑稳定 / Handle 失效 | ✅ CI |
| E2E 服务 | expr 97370 req/s · 模板 236K req/s | ✅ CI |
| 三平台 | ubuntu + Miri + windows（cdylib + C 集成） | ✅ 全绿 |

**基准**（release，Windows，5 采样中位，`cargo bench --bench gc`）：alloc 3.4M obj/s · collect STW 7ms/50K · churn 3.2M obj/s · **分代 1.85×**。

## 文档与审计

- `docs/GOOSE-PDR.md` — 设计文档（含 §10 审计记录）
- `docs/audit/`、`docs/audit-code/`、`docs/audit-prod/`、`docs/audit-cross/` — 三轮交叉审计报告（设计 → 代码 → 生产 → 跨领域 4 视角 + 并行 3 视角）
- `docs/roadmap-p2.md` — 剩余路线（多线程 Nest 等）

## 已知限制

- 同一 Nest 不支持 scope 内 collect（`collect(&mut self)` 编译期拦截；`collect_minor(&self)` 可在 scope 内）
- C 侧 `gn_nest_destroy` 语义 = free（幂等保证属 Rust 层）
- traced 路径 Miri(TB) 对 `with_mut`+重建 `&` 误报（实机正确，CI skip 该测试）
- 单线程 Nest；多线程在 roadmap
- **生产就绪状态**：仓库公开；crates.io dry-run 通过（实际 publish 需 token）；尚无真实生产项目集成——1.0 标定前应跑 1-2 个真实场景
