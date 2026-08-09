# GOOSE P2 增强项评估（roadmap）

> 状态：**混合精确路径已完成（2026-08-09，PR 39a31f1）**；其余设计评估，未实现。
> 基准数据支撑：collect STW 17.5ms/50K 对象（mark 逐字扫描 O(堆字节)）。
> 按价值/成本排序。

## 0. ✅ 混合精确路径（已完成）

- `goose-derive` crate：`#[derive(Trace)]`（Gc/Option<Gc>/Vec<Gc>/*mut 字段）
- `alloc_traced` opt-in；Header 加 type_tag + trace_fn（56B）
- mark 分派：trace_fn → 精确字段遍历；否则保守扫描（零侵入共存）
- 已知限制：Miri(Tree Borrows) 对 trace 的 `&` 重建报 read forbidden（raw 指针 + &mut 混用的 TB 严格性）；实机正确（43 测试全绿）

## 1. 分代 / 半空间（高价值）

**动机**：保守扫描 STW 与堆字节数线性（实测 17.5ms/50K 对象），且误标面存在。对热点类型走精确 trace 可显著降 STW。

**设计**（Lua `GCObject` 模板）：

```rust
// 对象头扩展（Header 加字段）
pub struct Header {
    // ...现有 magic/drop_fn/size/mark/generation
    pub type_tag: u32,
    pub trace_fn: Option<unsafe fn(*mut u8, &mut GcVisitor)>, // 精确路径
}
```

- `#[derive(Trace)]` 派生宏（proc-macro crate `goose-derive`）：生成 `trace_fn`（遍历 Gc 字段）
- mark 分派：`trace_fn` 存在 → 精确遍历字段；否则保守逐字扫描
- 与 Lua 的对应：`tt`（类型 tag）= type_tag；每类型 trace 函数 = trace_fn
- **不破坏零侵入承诺**：Trace 是可选 opt-in，普通类型仍走保守路径

**成本**：中-高（proc-macro + Header 扩展 + mark 分派）。**收益**：热点类型 STW 降 10-100×。

## 2. 分代 / 半空间（高价值）

**动机**：17.5ms STW 对帧循环（16ms/帧）不可用。分代后年轻代回收仅扫年轻对象。

**设计**：
- 年轻代（nursery）：bump 分配，容量 ~1MB，collect 时只扫 nursery + 记录老→新引用（写屏障）
- 老年代：现有 free-list + generation
- 写屏障：`with_mut` 内已能挂钩（借用标志处加 remember-set 记录）
- **保守 GC 的分代难点**：无法精确知道老→新边（保守扫描读不出"指向 nursery 的字"除非按地址区分）——可用"区域地址区间"技巧（nursery 固定地址段，扫描老对象时只认 nursery 区间字）

**成本**：高。**收益**：长生命周期场景 STW 降到 ~1ms 级。

## 3. 小对象池（中价值）

**动机**：对象头 40B（DropKind 无 niche），8B 小对象放大 5×；free-list 小块滞留。

**设计**：slab 分配器（固定 64B/128B 槽），Header 压缩（drop_fn 移入 side-table，type_tag 复用）。

**成本**：中。**收益**：小对象内存放大降低，分配更快。

## 4. 多线程 Nest（场景扩展）

**设计**：
- 每线程独立 Nest（现状可用：Nest !Send/!Sync）
- 跨线程 Handle：`Handle<T>` 已是 Send（无借用），需 `nest_id` 全局注册表解析 + 线程安全（Mutex<Registry>）
- 共享 Nest：`Arc<Mutex<Nest>>` 用户侧组合（库不内建并发 GC）

**成本**：中（跨线程 Handle 解析）。**收益**：服务端场景可用。

## 5. 32 位目标

**现状**：Header 布局经 `Header::SIZE` 常量（自动适配），但 `usize` 语义、Handle raw() 打包、mmap 常量需在 32 位实测。

**成本**：低（主要是验证 + 少量 cfg）。**收益**：嵌入式场景。

## 6. cargo-fuzz（FFI 模糊测试）

**现状**：`tests/fuzz_lite.rs`（确定性随机 FFI 序列，已通过）。
**升级**：cargo-fuzz + libfuzzer，目标：`gn_alloc/gn_import/gn_root_register` 的任意输入。

**成本**：低（nightly + cargo-fuzz 组件）。**收益**：FFI 输入面持续回归。

---

## 建议顺序

```
1. 混合精确路径（收益最大，且为分代铺路——精确 trace 是分代 barrier 的前提）
2. 分代（依赖 1）
3. 小对象池（独立，可与 1 并行）
4. 多线程 / 32 位 / cargo-fuzz（按场景需要）
```
