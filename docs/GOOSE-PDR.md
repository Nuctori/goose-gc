# GOOSE — Preliminary Design Review (PDR)

| 项 | 值 |
| --- | --- |
| 文档 | GOOSE 初步设计评审 |
| 状态 | Draft v0.3（交叉审计 + 决策定案） |
| 主题 | 在 Rust/C 中库化 Go 的 GC 语义（语义真空层） |
| 命名体系 | 最终命名表（见 §3） |
| 关联对话 | Kimi 共享会话「Go特性库化探讨」（34 轮设计演进） |
| 审计 | v0.3 经 3 agent 交叉审计（fresh context）+ 3 项决策定案（§10） |

---

## 1. 背景与动机

**核心观察**：native 语言（Rust/C）的符号同时承载两种语义——

- **字面语义**：这个名字代表什么数据（"这是一个 Player"）
- **资源语义**：谁分配、谁释放、生命周期多长、何时回收

Go 的符号只承载字面语义：程序员完全退出内存管理决策。本库的目标是把 Go 的这一哲学**局部化、库化**：在 native 世界里圈出一片区域（Nest），区域内符号只谈概念，资源语义由外部驱动。

这不是"在 Rust 里写 Go"，而是"给 Rust 一个可选的、有生命周期的语义真空层"。

---

## 2. 目标与非目标

### 2.1 目标

| # | 目标 | 验收口径 |
| --- | ------ | --------- |
| G1 | Rust 实现，Rust + C 双端可用 | C 侧零宏、纯函数 API |
| G2 | 区域化 GC（Nest） | 独立堆，可命名、可隔离、可一键销毁 |
| G3 | 类型零侵入 | 普通 struct 直接用，无 `#[derive(Trace)]`、无 GC 字段标记 |
| G4 | 单一作用域宏 `nest_scope!` | GC 引用只能在 scope 内使用（生命周期保证，'scope 绑定 guard，D1） |
| G5 | 外部驱动资源策略 | `collect()` / `destroy()` 仅由外部调用 |
| G6 | 循环引用无害 | 引用图整体可达性，mark 正确识别环 |
| G7 | 跨边界安全 | Rust：只有 `Handle<T>` 能跨出边界，代际验证防 ABA；C：命名约定 + 句柄间接化（P1/P2 加固，HI-2） |
| G8 | 保守 GC 无泄漏 | Rust：对象内 String/Vec 等随对象正确释放（drop_fn）；C：由显式 dtor 决定 |

### 2.2 非目标（明确不做）

| 不做 | 原因 |
| ------ | ------ |
| Goroutine / Channel / Select | 不是 GC 问题；Rust 有 tokio/crossbeam，C 有 libdill |
| Defer / Panic / Recover | Rust 有 Drop/scopeguard/catch_unwind |
| 隐式接口 | 语言特性，库无法移植 |
| 抢占式调度 | 无编译器配合，库级不可能 |
| 全局 GC | 与 G2 冲突（区域化是本库立身之本） |
| 绝对零误标 | 保守 GC 的理论边界，靠验证压到工程可忽略（§5.2/§7） |

---

## 3. 概念体系（最终命名表）

### 3.1 GOOSE 双语义

GOOSE = **G**o-like **O**peration **O**ver **S**cope **E**dges

- **字面层（缩写 = 语法）**：G 属性 → O 动词 → S/E 结构，即"在 Go-like 语义下，执行一次跨越作用域边界的操作"
- **意象层（鹅 = 词汇）**：Nest（巢）承载 Go-like 语义，`nest_scope!` 是巢沿，`export` 是离巢，`destroy` 是拆巢

### 3.2 原语命名（约定俗成的保持不变）

| 原语 | 命名 | 说明 |
| --- | --- | --- |
| 容器 | **`Nest`** | 唯一新概念名（专有词，无约定俗成可依） |
| 边界宏 | **`nest_scope!`** | scope 保留，宏跟随容器名 |
| 分配 | `nest.alloc(...)` | 约定俗成，不改 |
| 引用 | `GC<'scope, T>` | 只在 alloc 返回值与 scope 内出现，不进 struct 字段 |
| 导出 | `gc.export() -> Handle<T>` | 约定俗成，不改 |
| 跨边界引用 | `Handle<T>` | 约定俗成，不改 |
| 回收 | `nest.collect()` | 约定俗成，不改（`honk()` 仅作文档彩蛋） |
| 销毁 | `nest.destroy()` | 约定俗成，不改 |
| C 前缀 | `gn_` | `gn_nest_new / gn_scope_enter / gn_handle_t` |

**设计约束**：GC 引用类型**绝不出现在 struct 字段中**——字段是裸指针（`*mut T` / `NonNull<T>`）或内联值（`Option<Weapon>`）。这是与 rust-gc 式设计的根本分界（§4.1）。

### 3.3 决策定案（v0.3）

| # | 决策点 | 定案 | 理由 |
| --- | --- | --- | --- |
| D1 | `alloc` 接收者 | **scope guard**：`nest_scope!(nest, \|scope\| { scope.alloc(...) })` | 唯一让 G4 严格成立的方案：`'scope` 绑定 guard 排他借用，GC 逃逸被借用检查拦截（交叉审计 H-1/HI-1） |
| D2 | Handle 语义 | **弱引用**：不保活对象，`with()` 期间临时 pin，collect 后可能失效（返回 None） | 与 §5.6 代际验证一致；避免「导出即永久泄漏」（交叉审计 H-2/MD-4） |
| D3 | C 侧 Handle 消费 | P1 补 `gn_import(nest, h)`（magic + generation 双验证） | 消除「单向死票」：C 侧 Handle 可重新入巢（交叉审计 CR-1） |

---

## 4. 架构总览

### 4.1 设计定位：alloc 即户口，扫描即正义

```
┌─────────────────────────────────────────────┐
│         Native 外部世界（资源语义主导）        │
│  let nest = Nest::new("game");              │
│  nest.collect();  nest.destroy();           │   ← 外部驱动一切
├─────────────────────────────────────────────┤
│  nest_scope! 边界（语义真空层）               │
│  ├─ 符号只承载字面语义                        │
│  ├─ 所有 GC<T> 局部变量自动成为 Root          │
│  └─ export() 是唯一合法出口                   │
├─────────────────────────────────────────────┤
│  Nest（真空层）                              │
│  ├─ 独立 mmap 堆                             │
│  ├─ 户籍表（alloc 即注册）                    │
│  ├─ 对象头（magic + drop_fn + gen）          │
│  └─ Handle 代际（addr + generation）         │
└─────────────────────────────────────────────┘
```

**与既有路线的分界**（三条互斥路线，本库取第三条）：

| 路线 | 字段标记 | 引用发现 | 代表 |
| ------ | --------- | --------- | ------ |
| 类型辅助 | `GC<T>` / `#[derive(Trace)]` | 编译期精确遍历 | rust-gc, shifgrethor |
| 写屏障边表 | `GC<T>` 字段 + TLS | 运行时记录赋值 | 对话中间方案（已弃） |
| **保守扫描** | **零标记** | 内存逐字查户籍表 | **GOOSE**, Boehm GC |

### 4.2 组件清单

| 组件 | 职责 |
| ------ | ------ |
| `Nest` | 堆管理 + 户籍表 + Root Set + Handle 表 |
| `GC<'scope, T>` | 巢内引用（身份证），带生命周期，闭包访问（with/with_mut，无 Deref） |
| `Handle<T>` | 跨边界引用，`(addr, generation)` 代际验证 |
| `nest_scope!` | 词法边界，压栈/弹栈管理 Root |
| 对象头 | magic + drop_fn + size + mark + generation（元数据唯一载体） |

---

## 5. 核心机制设计

### 5.1 分配器即户籍系统（alloc 即注册）

```rust
pub struct Nest {
    heap: *mut u8,                          // 专用 mmap 区域（不混用全局堆）
    objects: Vec<ObjectMeta>,               // 户籍表（保序，drop 顺序可预测）
    roots: RefCell<HashSet<u64>>,           // Root Set
    next_id: AtomicU64,
}

struct ObjectMeta {
    addr: *mut u8,                          // payload 起始（元数据全部进对象头，此处仅作定位索引）
}
```

`alloc<T>` 是 scope guard 的方法（`guard.alloc`，D1）：在 mmap 堆上分配、**先零填充整个分配块**、再**逐字段初始化**（`MaybeUninit` 字段赋值，CR-2：禁止整值 `ptr::write`——它会把源值未初始化 padding 拷回目标块覆盖零填充）、登记户籍。**关键**：分配时拥有 `T` 的完整类型信息，因此可在对象头注册 `drop_fn = drop_in_place::<T>`——这是解决 String/Vec 泄漏的关键（见 §5.5）。

**对象身份契约（MD-1）**：GC 的 id = `next_id` 单调递增稳定 u64，与地址无关；户籍表条目增删不影响存活对象 id 解析。**对齐（M-7）**：payload 放置按 `max(16, align_of::<T>())` 对齐（头部后加填充）。

### 5.2 对象头（一石三鸟）

```
[MAGIC(u64) | drop_fn | size(u32) | mark(u8) | generation(u64)] [ payload... ]
                                                              ↑ alloc 返回 payload 起始
```

| 用途 | 说明 |
| ------ | ------ |
| **误标验证** | mark 时候选字必须命中 payload 起始 + 头部 magic 匹配，误标概率压到工程可忽略 |
| **泄漏解决** | destroy/sweep 时对对象调 `drop_fn`，String/Vec/Box 的全局堆缓冲被正确释放 |
| **元数据载体** | size/mark/generation 随对象走，户籍表只存定位索引 |
| **代际载体** | generation 随对象地址复用递增，Handle 据此防 ABA（§5.6） |

约束：引用只能是 `alloc` 返回值（payload 起始），**不支持内部指针**（指向字段的指针）——作为文档化限制，换取误标验证能力（取舍见 §9）。

**强制前置（C1，v0.3 修正）**：`alloc<T>` 分两步——(1) 整块（头 + payload）`write_bytes(0)`；(2) 在 `MaybeUninit<T>` 槽上**逐字段赋值初始化**（CR-2：禁止 `ptr::write`/`slot.write` 整值拷贝，否则源值内部未初始化 padding 会覆盖刚写的零，C1 承诺落空）。这样 payload 内每个字都是确定值，保守扫描读取合法（Miri 洁净）。C 侧 `gn_alloc` 同样强制整块 `memset(0)`。零填充同时使全部 padding 候选字为 0，不命中任何地址，误标率再降一档。

generation 为 **u64**（H-4，防 2³² 复用回绕后 ABA 复现）。

### 5.3 Mark：保守扫描

```
Root = nest_scope! 内所有存活 GC<T> 局部变量 + with() 期间临时 pin 的对象
Mark:
    显式工作栈（迭代，非递归，HI-5/M-1）
    取出对象 → 置 mark 位 → 未置位才入队（防环无限递归）
    对每个对象逐字（8 字节对齐）读取 payload 内存：
        候选字通过三重验证才视为引用边：
          1. 落在岛堆地址区间
          2. 对齐（16 字节）
          3. 命中【存活户籍表】中某对象 payload 起始，且头部 magic 匹配
    扫描上界 clamp 到堆末端（M-2，块尺寸向上取整 8/16 对齐）
```

根集合不扫栈（`nest_scope!` 收集的 `GC<T>` 是精确根），C 侧提供显式 `gn_root_register` / `__attribute__((cleanup))` 自动注销，不扫 C 栈。

读取前提：所有分配块已逐字段初始化（§5.2），扫描读取全部为已初始化内存。

校验结构（M-3）：维护 payload 起始 bitmap（每 16B 1 bit）或 HashSet，候选校验 O(1)——避免 Vec 二分把 mark 拖到秒级。bitmap 随 alloc/sweep 同步更新。

### 5.4 Sweep

对未标记对象：**先从户籍表移除**（存活表权威，H-5——stale Handle/候选字只对存活表校验）、再按**逆分配序**调 `drop_fn`（与 destroy 顺序统一，M-5）、归还内存（free 时递增该地址 generation）、重置 mark 位。

- 户籍表用 `Vec` 保序，移除条目用 retain/分区压缩（保相对序，禁用 swap_remove，L-6）
- 每个 `drop_fn` 用 `catch_unwind` 包裹：捕获后记录首个 panic，全部结束后统一 abort（HR-4，防半清状态 double-drop）

### 5.5 Destroy（拆巢）

1. 若 `destroyed` 标志已置 → no-op（幂等，CR-1）
2. 置 `destroyed` 标志
3. 按**逆分配序**对户籍表内所有对象调 `drop_fn`（无论是否标记；catch_unwind 包裹）
4. `munmap` 整个堆；清空户籍表 / Root Set / Handle 表

**幂等与守卫（CR-1/MD-2）**：`destroy()` 恰好执行一次，重复调用为 no-op；`Nest: Drop` 仅当未销毁时执行 destroy（防显式 destroy + 自然 drop 的 double-free）；destroy 后任何方法（alloc/collect/with/import）返回 `Err`/`None`，绝不触碰已解除映射的堆内存。

**约束（升级为硬约束，HR-4）**：`drop_fn`（用户类型 Drop）内**不得**：解引用其他巢内对象的裸指针、调用 Nest 任何方法、panic 后继续（panic 由 catch_unwind 统一 abort）。与 C++ 析构顺序惯例一致。

### 5.6 Handle 代际验证

```rust
pub struct Handle<T> { nest_id: u64, addr: *mut u8, generation: u64, _m: PhantomData<T> }
```

- Handle 是**弱引用**（D2）：不增引用计数、不保活对象；`with()` 期间临时 pin 为 Root（防闭包内被 sweep）
- 保守 GC 的对象按**地址**在堆中定位，故 Handle 携带 `addr`（而非 slot 索引）——与地址定位自洽（H3）
- `import()` 验证（依次，任一失败返回 `None`）：
  0. `handle.nest_id == self.nest_id`（HR-3，防跨巢类型混淆）
  a. `addr` 命中**存活户籍表**中某对象 payload 起始（+ magic 校验）
  b. 该对象头 `generation` 匹配
- 防 ABA：对象被 sweep 回收并移除出存活表，地址复用 + generation 递增 → 旧 Handle 自动失效（H-5）
- 文档显著标注：「**Handle 不保活，collect 后可能失效**」（MD-4）

### 5.7 Root 管理（nest_scope!）

```rust
macro_rules! nest_scope {
    ($nest:expr, |$scope:ident| $body:block) => {{
        let __guard = $nest.enter();   // enter(&self) 共享借用（嵌套 scope 合法）
        let $scope  = &__guard;        // 'scope 绑定 guard，逃逸被借用检查拦截（D1）
        $body                          // __guard drop 时注销本 scope 全部 Root
    }};
}
```

实现用 TLS ScopeStack：`GC::new` 时自动注册到当前 scope；scope guard drop 时批量注销。与"栈扫描"无关，精确且零误标。

---

## 6. API 设计

### 6.1 Rust API

```rust
use goose::{Nest, GC, Handle, nest_scope};

// ── 类型完全普通，零 derive，零 GC 标记 ──
struct Player {
    name: String,
    hp: i32,
    weapon: Option<Weapon>,          // 内联值：Island 扫描时会扫到其内部指针
}
struct Weapon {
    damage: i32,
    owner: Option<*mut Player>,      // 裸指针回指：扫描直接匹配地址
}

fn main() {
    let mut nest = Nest::new("game");   // collect/destroy 取 &mut self（HR-2）

    let handle = nest_scope!(nest, |scope| {
        let p: GC<Player> = scope.alloc(Player {
            name: "Alice".into(), hp: 100,
            weapon: Some(Weapon { damage: 99, owner: std::ptr::null_mut() }),
        });
        // 闭包 API（无写屏障；防 ptr::read 搬走对象 double-free，C2）
        // 带运行期借用标志：同一对象并发 with/with_mut 冲突 → panic（HR-1）
        // p.with_mut(|p| { p.weapon.as_mut().unwrap().owner = ... });
        // 逃生口：as_ptr() 为 unsafe，文档化「禁止 ptr::read 搬走 T」

        p.export()                   // 唯一合法出口：GC<T> → Handle<T>
    });
    // scope 结束：p 失去局部 Root；Handle 是弱引用，不保活（D2）

    nest.with(&handle, |p| { /* 只读访问；期间对象临时 pin */ });
    nest.collect();                  // 外部驱动回收（&mut self；可选 honk() 彩蛋）
    nest.destroy();                  // 外部驱动拆巢（幂等；Drop 兜底）
}
```

### 6.2 C API（零宏）

```c
gn_nest_t*    nest = gn_nest_new("parser", 0);
gn_scope_t*   s    = gn_scope_enter(nest);

gn_ptr_t      doc  = gn_alloc_dtor(s, sizeof(Document), document_dtor); /* 可选显式 dtor（H1，C 侧泄漏闭环） */
gn_ptr_t      node = gn_alloc(s, sizeof(Node));
((Document*)doc.ptr)->root = node.ptr;                 /* 普通指针操作 */

gn_root_t     tmp  = gn_root_register(&doc);           /* 栈上临时引用显式登记（H2） */

gn_handle_t   h    = gn_export(s, doc);                /* 离开真空层 */
gn_scope_exit(s);

/* P1：C 侧重新入巢消费（D3，v0.2 缺失的消费路径） */
/* gn_scope_t* s2 = gn_scope_enter(nest); */
/* Node* doc2      = gn_import(s2, h);   magic + generation 双验证，失败返回 NULL */

gn_nest_collect(nest);    /* 外部驱动 */
gn_nest_destroy(nest);    /* 语义 = free：调用一次；destroy 后一切句柄失效，gn_ 调用安全返回 NULL/no-op */
```

### 6.3 类型安全保证（Rust 侧）

| 危险操作 | 结果 |
| --------- | ------ |
| `GC<T>` 逃逸出 `nest_scope!` | ❌ 编译错误（'scope 绑定 guard 排他借用，D1） |
| `GC<T>` 存入外部 Vec | ❌ 编译错误 |
| `Handle<T>` 在 scope 内解引用 | ❌ 编译错误（无 Deref） |
| 同一对象并发 `with` / `with_mut` | ⚠️ 运行期借用标志 → panic（HR-1） |
| 闭包内调用 `collect()` / `destroy()` | ❌ 编译错误（&mut self 与闭包捕获 &nest 冲突，HR-2） |
| destroy 后调用任何方法 | ⚠️ 返回 `Err`/`None`，不触碰已卸载内存（MD-2） |
| Handle 跨 Nest 使用 | ⚠️ `nest_id` 校验失败 → `None`（HR-3） |
| unsafe 复制 GC 指针 | ⚠️ 可绕过，用户责任（与 Vec 同级） |
| `ptr::read` 搬走 T（double-free） | ⚠️ 默认闭包 API 已堵；`as_ptr()` 逃生口下为 unsafe 责任（C2） |
| 栈上裸指针保活对象（如 `let raw = (*p).owner` 后 drop p） | ⚠️ **不保活**——Root 只认 GC<T>；需保持 GC<T> 存活或 C 侧 `gn_root_register` 显式登记（H2） |

C 侧无生命周期系统：靠命名约定 + Handle 代际验证 + 显式 scope 兜底。

### 6.4 用户路径示例（Rust + C）

**Rust：编译器 AST（六阶段）**

```rust
use goose::{Nest, GC, Handle, nest_scope};

// 阶段 1：定义类型 —— 零侵入，普通 Rust
enum Expr {
    Literal(i64),
    Var(String),
    Call { func: String, args: Vec<Expr> },
    Closure(Block),          // 闭包回指 → 循环引用，真空层内无感知
}
struct Block { stmts: Vec<Expr> }

fn compile_module(source: &str) -> Result<goose::Handle<Expr>, CompileErr> {
    let mut nest = Nest::new("module_ast");          // 阶段 2：建巢

    let handle = nest_scope!(nest, |scope| {         // 阶段 3-4：真空层内分配 + 构建对象图
        let body = Expr::Call {                      // 只有字面语义："这是一个调用表达式"
            func: "main".into(),
            args: vec![Expr::Literal(42)],
        };
        body.export()                                // 阶段 5：唯一出口 GC<T> → Handle<T>
    });

    typecheck(&nest, &handle)?;                      // 阶段 6：外部只读访问
    let ir = lower(&nest, &handle)?;
    nest.collect();                                  // 外部决定回收时机
    nest.destroy();                                  // 外部决定拆巢（幂等，Drop 兜底）
    Ok(ir)
}
```

**C：JSON 解析（对应阶段）**

```c
gn_nest_t* nest = gn_nest_new("json", 0);
gn_scope_t* s   = gn_scope_enter(nest);              /* 进入真空层 */

Node* doc  = gn_alloc_dtor(s, sizeof(Node), node_dtor);
Node* root = parse_value(s, input);                  /* 递归构建对象图 */

gn_root_t r = gn_root_register(&root);               /* C 无 RAII：显式登记临时根 */
gn_handle_t h = gn_export(s, root);                  /* 跨边界 */
gn_root_unregister(r);
gn_scope_exit(s);                                    /* 离开真空层 */

gn_nest_collect(nest);                               /* 外部驱动回收 */
gn_nest_destroy(nest);                               /* 拆巢：dtor + 节点一起清理 */
```

**Rust ↔ C 阶段对照**

| 阶段 | Rust | C |
| --- | --- | --- |
| 建巢 | `Nest::new("ast")` | `gn_nest_new("ast", 0)` |
| 边界 | `nest_scope!(nest, \|scope\| { ... })` | `gn_scope_enter` / `gn_scope_exit` |
| 分配 | `scope.alloc(Expr { ... }) -> GC<Expr>` | `gn_alloc(s, sizeof(Expr)) -> gn_ptr_t` |
| 析构 | 自动（对象头 drop_fn） | `gn_alloc_dtor(s, size, dtor)` |
| 访问 | `gc.with(\|e\| ...)`（借用标志防别名） | 裸指针（`((Node*)p.ptr)->tag`） |
| 临时 Root | 自动（scope 内 GC<T>） | `gn_root_register`（配 cleanup/手动注销） |
| 跨边界 | `gc.export() -> Handle<T>` | `gn_export(s, ptr) -> gn_handle_t` |
| 重入 | `nest.with(&h, \|t\| ...)`（临时 pin） | `gn_import(s, h)`（P1，D3） |
| 回收/拆巢 | `collect()` / `destroy()`（&mut self，Rust 侧幂等） | `gn_nest_collect` / `gn_nest_destroy`（C 侧语义 = free，调用一次；destroy 后安全 no-op） |

**体验要点**：

- scope 内代码 = 普通 Rust/C，无 derive、无宏负担、无 GC 字段
- 所有资源决策（collect/destroy 时机）在 scope 外、由外部代码做出
- 错误路径零负担：`?` 直接返回，scope 内已建对象由 destroy 统一收尸

---

## 7. 诚实边界

| 问题 | 行为 | 处置 |
| ------ | ------ | ------ |
| 误标（整数碰巧像地址） | 对象被多保留 → 泄漏不崩溃 | magic + 对齐验证压到可忽略；`leak_report()` 开发期观测 |
| 漏标（指针被 XOR/位运算隐藏） | 可能误回收 → UAF | 用户责任（unsafe 等价），文档化 |
| 无法 compaction | 不敢移动对象 | 接受；靠 `destroy()` 重建（Nest 定位为阶段性任务堆） |
| 非 GC 字段（String/Vec） | 数据在全局堆 | **drop_fn 注册**在 sweep/destroy 时释放（§5.4/5.5）；C 侧需显式 `gn_alloc_dtor`（H1） |
| Rust niche optimization | `Option<*mut T>` 表示可能非标准 | 0 不会匹配有效地址，可接受 |
| 多线程 | 户籍表需锁 / mark 需 STW | MVP 单线程，每线程独立 Nest；多线程延后 |
| 读取未初始化内存 | Rust UB | 已消除：零填充 + 逐字段初始化（§5.2 C1，v0.3 修正） |
| Handle 存活语义 | 弱引用，collect 后可能失效 | 定案 D2：with() 期间临时 pin；文档显著标注（§5.6/§6.4） |
| destroy 后误用 | 触碰已卸载内存 | 幂等 + 全方法守卫返回错误（§5.5） |

---

## 8. MVP 范围与路线图

### 8.1 P0（MVP 必须）

1. `Nest`：专用 mmap 堆 + 保序户籍表 + 对象头（magic / drop_fn / size / mark / u64 generation）+ **零填充 + 逐字段初始化**
2. `ScopeGuard`：`enter(&self)`（嵌套合法），`guard.alloc`（D1）
3. `GC<'scope, T>`：生命周期 + 稳定 id + 闭包 API（with/with_mut + 借用标志），`as_ptr()` unsafe 逃生口
4. `nest_scope!`：闭包参数宏，guard 生命周期绑定
5. Mark/Sweep：迭代 mark + visited；sweep 逆分配序 drop + 移除存活表；bitmap 校验（可 P1）
6. `destroy()`：幂等 + catch_unwind + munmap；`Nest: Drop` 兜底
7. `Handle<T>`：`(nest_id, addr, u64 generation)` 三重校验

### 8.2 P1

- `leak_report()`（误标观测）
- C FFI 头文件（`gn_` 前缀全套，含 `gn_alloc_dtor` / `gn_root_register` / **`gn_import`**）
- 岛内字符串方案评估（drop_fn 已解决泄漏；`GcStr` 仅作性能优化项）

### 8.3 P2（延后）

- 多线程 Nest（Send/Sync 设计）
- 混合精确路径（对 `#[derive(Trace)]` 类型走精确扫描，Boehm typed-GC 思路）
- 分代/半空间复制（缓解 mark STW 停顿，M2）
- 小对象池（降低对象头开销，M3）
- 可选调度器层 `goose-sched`（**调度器持有 Nest**，Nest 本身不内嵌）

### 8.4 路线图

1. **Phase 1**：GC Island 核心（本 PDR 范围）—— 够用
2. **Phase 2**：协作式协程 + Channel（需汇编上下文切换）—— 可选
3. **Phase 3**：`select!` 宏 + defer —— 可选
4. **Phase 4**：桥接 Tokio 做 IO —— 可选，停在 Phase 4 就是好工具

---

## 9. 风险与开放问题

| # | 问题 | 当前立场 |
| --- | ------ | --------- |
| R1 | **内部指针 vs magic 验证**：magic 验证要求引用指向对象起始，不支持字段级指针 | MVP 文档化限制；若需要内部指针，降级为"区间命中 + 对齐"验证 |
| R2 | Drop 顺序 | 已收敛：sweep 与 destroy 统一**逆分配序**（M-5）；跨对象裸指针访问硬禁止 |
| R3 | C 侧逃逸（scope 外使用裸指针） | `gc_alloc` 返回指针在 scope 外逻辑失效；提供灰名单 abort 或句柄间接化作为后续加固 |
| R4 | 保守扫描性能（O(堆字节数)） | Nest 是阶段性小堆，STW 可接受；与精确 GC 的差距是保守路线固有代价（量化上限见 §8.3 分代） |
| R6 | C 侧析构缺失 | 已解决：`gn_alloc_dtor` 显式注册（H1） |
| R5 | `GC<T>` 与裸指针混用时的 Root 完备性 | **硬约束**：栈上裸指针不保活对象；保持 `GC<T>` 存活或 C 侧 `gn_root_register` 显式登记（H2）——正确用法见 §6.4 用户路径 |

---

## 10. 对抗性审计记录

### 10.1 v0.2 审计（已闭环）

| ID | 级别 | 发现 | 处置（章节） |
| --- | --- | --- | --- |
| C1 | Critical | 保守扫描读取未初始化 padding = Rust UB | alloc 全块零填充（§5.2） |
| C2 | High | `ptr::read` 偷走 T → destroy 时 double-free | 默认闭包 API，`as_ptr()` 降级 unsafe（§6.1） |
| H1 | High | C 侧无类型信息，String/malloc 字段泄漏未闭环 | `gn_alloc_dtor` 显式析构（§6.2） |
| H2 | High | 栈上裸指针不保活对象（Rust/C 双侧踩坑面） | 硬约束 + `gn_root_register`（§6.2/§9 R5） |
| H3 | High | Handle slot 语义与地址定位的保守 GC 不自洽 | Handle 改 `(addr, generation)`（§5.6） |
| M1 | Medium | HashMap 随机迭代 → drop 顺序不可预测 | 户籍表改保序 Vec（§5.1） |
| M2 | Medium | mark STW 停顿未量化，游戏场景可能掉帧 | P2 分代/半空间（§8.3） |
| M3 | Medium | 对象头 24-32B 开销，小对象放大 3-4x | P2 小对象池（§8.3） |
| M4 | Medium | 忘记 destroy 导致静默泄漏 | `Nest: Drop = destroy`（§5.5） |
| M5 | Medium | 户籍表与对象头元数据重复 | 元数据全部进对象头（§5.1） |

### 10.2 v0.3 交叉审计（3 独立 agent，fresh context）

| ID | 级别 | 发现 | 确认方 | 处置（章节） |
| --- | --- | --- | --- | --- |
| CR-1 | Critical | `destroy()` 与 `Nest: Drop` 双执行 → double-free | #1 #2 | 幂等 destroyed 标志（§5.5） |
| CR-2 | Critical | `ptr::write` 拷贝未初始化 padding，C1 承诺落空 | #1 #3 | 零填充 + 逐字段初始化 + C 侧 memset（§5.1/5.2） |
| CR-3 | Critical | C 侧 Handle 无消费路径（死组件） | #3 | 定案 D3：P1 补 `gn_import`（§3.3/§6.2） |
| HR-1 | High | with_mut/Deref 别名 → safe-code UB | #1 #2 | 借用标志 + 删 Deref（§6.1/§4.2） |
| HR-2 | High | collect/destroy 取 &self → 重入 + 引用逃逸 | #1 | 改取 &mut self（§6.1） |
| HR-3 | High | import 校验漏 nest_id → 跨巢类型混淆 | #1 #2 | 校验第 0 条 nest_id（§5.6） |
| HR-4 | High | drop_fn panic/重入无守卫 | #1 #2 | catch_unwind + abort；硬约束（§5.4/5.5） |
| H-1 | High | alloc 接收者未定 → G4 落空 | #2 #3 | 定案 D1：guard.alloc（§3.3/§5.7） |
| H-2 | High | Handle 强弱语义矛盾 | #1 #2 | 定案 D2：弱引用 + 临时 pin（§3.3/§5.6） |
| H-4 | High | u32 generation 回绕 → ABA 复现 | #2 | 改 u64（§5.2/5.6） |
| H-5 | High | sweep 后条目去留未定 → stale Handle UAF | #2 | 存活表权威：sweep 移除条目（§5.4/5.6） |
| HI-2 | High | G7 验收与 R3 矛盾 | #3 | 验收限定 Rust 侧 + C 侧句柄间接化 P1/P2 |
| HI-3 | High | C 侧 Root API 不完整 | #3 | `gn_root_unregister` 配对 + 语义明文（§6.2） |
| M-1 | Medium | mark 无 visited → 环无限递归 | #2 #3 | 迭代 mark + 置位先行（§5.3） |
| M-2 | Medium | payload 越界读取 | #2 | 块对齐 + clamp（§5.3） |
| M-3 | Medium | 候选校验 O(log N) → 秒级 STW | #2 | bitmap O(1)（§5.3） |
| M-5 | Medium | sweep/destroy drop 顺序不一致 | #2 | 统一逆分配序（§5.4） |
| M-7 | Medium | payload 对齐与 T::align 冲突 | #2 | max(16, align_of)（§5.1） |
| MD-1 | Medium | GC id 契约未定义 | #1 | 稳定 u64 + 增删不影响解析（§5.1） |
| MD-2 | Medium | destroy 后无守卫 | #1 | 全方法入口守卫（§5.5） |
| MD-4 | Medium | Handle 弱引用误导 | #1 #2 | 文档显著标注（§5.6/§6.4） |
| ME-1 | Low | §10 计数与表不符 | #3 | 已修正（本表） |

---

## 11. 参考

- Boehm-Demers-Weiser GC（保守式 GC 三十年实践）
- rust-gc / shifgrethor（Rust 精确 GC 路线，作为分界对照）
- typed-arena / bumpalo（区域内存管理先例）
- Kimi 共享会话「Go特性库化探讨」：设计演进全记录（本 PDR 的决策来源）
