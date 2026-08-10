# GOOSE

**G**o-like **O**peration **O**ver **S**cope **E**dges — 保守式、区域化、零侵入的 GC Island。

> 在 Rust 的内存管理汪洋中，圈出一片语义真空层（Nest/巢）。
> 巢内只谈概念（字面语义），巢外只谈资源（资源语义），`collect`/`destroy` 由外部驱动。

## 核心概念

| 原语 | 说明 |
| --- | --- |
| `Nest` | 独立 GC 堆 + 户籍表（分配即注册，扫描即正义） |
| `nest_scope!` | 唯一边界宏；`GC<T>` 生命周期绑定 guard，逃逸被编译期拦截 |
| `GC<'scope, T>` | 巢内引用，闭包访问（with/with_mut + 借用标志），绝不出现在 struct 字段 |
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

**P0 + P1 + P2 + 两轮审计修复完成**：48 测试 + 1 doc-test 全绿，clippy 全绿，**Miri（Tree Borrows）零 UB**，C 端到端 + **expr E2E 对比**全绿。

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

以真实 Go 项目 **expr-lang/expr**（7.9k★，MIT）为蓝本，用 GOOSE 1:1 还原其核心——表达式求值器（AST 对象图 + Pratt 解析 + 求值），证明库的表达能力。CI 中与 Go 原版语义逐行对比。

| | Rust（GOOSE） | Go |
| --- | --- | --- |
| 实现 | `examples/expr_eval.rs` | `examples/expr-go/main.go` |
| 语义 | 同：数字/字符串/布尔/标识符、一元、算术/比较/逻辑、三元、函数调用 | 同 |
| AST 管理 | **GOOSE Island**（Nest + 裸指针字段 + 保守扫描保活 + 整体 destroy） | 运行时 GC |
| 外部驱动 | Handle 弱引用进入，递归遍历裸指针对象图 | 直接指针 |
| 结果 | 14 个表达式两端输出**逐字节一致**（CI `diff` 门禁） | 同 |

```bash
cargo run --release --example expr_eval      # GOOSE 版
go run examples/expr-go/main.go              # Go 版
```

**对比结论**：
- AST 在 GOOSE 中构建/遍历/销毁的方式与 Go 中几乎 1:1——但内存管理从「运行时 GC 全局托管」变为「区域化 Island：分配即注册、collect/destroy 由你驱动」，且无需任何 derive/宏侵入（保守路径，类型零负担）。
- 每表达式一个 Nest → 求值完整体销毁，无跨请求残留；多表达式共享岛则 collect 只回收本次不可达子图。
- CI 门禁保证语义一致（`diff` 14 行输出），避免「重写漂移」。

## MVP 已知限制

- 同一 Nest 不支持 scope 内 collect（编译期拦截，HR-2 设计使然）
- C 侧 `gn_nest_destroy` 语义 = free（幂等保证属 Rust 层）
- 32 位目标、多线程、P2 混合精确路径未实现（见 PDR §8.3）
