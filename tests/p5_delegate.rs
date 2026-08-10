//! P5：生命周期委托句柄 `H<'a, T>`——Handle 的 monad 化（map/flat_map self-contained）。
//!
//! 设计：`H` 持 `&'a Nest`（委托生命周期）+ `Handle`（弱引用凭证）——
//! 调用方无需外部 `nest.with` 包装，`h.map(|v| ...)` 一层闭包取值。
//! 权衡：委托期内 `collect(&mut self)` 被借用检查冻结（对象稳定），
//! `collect_minor(&self)` 兼容（分代工作流不受影响）。

use goose::{nest_scope, Handle, Nest, H};

#[repr(C)]
struct Node {
    val: u64,
    next: *mut Node,
}

fn alloc_node(s: &goose::ScopeGuard<'_>, val: u64) -> *mut Node {
    let gc = s.alloc_with(|slot: &mut std::mem::MaybeUninit<Node>| {
        let p = slot.as_mut_ptr();
        unsafe {
            (*p).val = val;
            (*p).next = std::ptr::null_mut();
        }
    });
    unsafe { gc.as_ptr() }
}

fn node_val(n: &Node) -> u64 {
    n.val
}

/// 1. H::map 一层闭包取值（委托后无外部 nest.with 样板）。
#[test]
fn h_map_reads_value() {
    let mut nest = Nest::new("h1");
    let h = nest_scope!(nest, |s| {
        let n = alloc_node(s, 42);
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    let hd: H<Node> = nest.delegate(&h);
    let v = hd.map(|n| node_val(n));
    assert_eq!(v, Some(42), "H.map 应取到值");
    nest.destroy();
}

/// 2. monad 链：flat_map 串联多对象（无需外部 nest 引用）。
#[test]
fn h_monadic_chain() {
    let mut nest = Nest::new("h2");
    let h_a = nest_scope!(nest, |s| {
        let n = alloc_node(s, 10);
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    let h_b = nest_scope!(nest, |s| {
        let n = alloc_node(s, 32);
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    let ha: H<Node> = nest.delegate(&h_a);
    let hb: H<Node> = nest.delegate(&h_b);
    // 链：a.flat_map(|a| b.map(|b| a.val + b.val))——跨对象组合，一层链
    let sum = ha.flat_map(|a| hb.map(|b| node_val(a) + node_val(b)));
    assert_eq!(sum, Some(42));
    nest.destroy();
}

/// 3. 失效 Handle 委托的 H → map None（弱引用语义保留）。
#[test]
fn h_stale_handle_maps_none() {
    let mut nest = Nest::new("h3");
    let h = nest_scope!(nest, |s| {
        let n = alloc_node(s, 1);
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    nest.collect(); // 全部不可达 → 回收（Handle 失效）
    let hd: H<Node> = nest.delegate(&h);
    assert_eq!(
        hd.map(|n| node_val(n)),
        None,
        "失效 Handle 的 H 应 map None"
    );
    nest.destroy();
}

/// 4. 委托期 collect_minor 兼容（&self）；major collect（&mut）编译期拦截。
#[test]
fn h_delegation_allows_minor_blocks_major() {
    let mut nest = Nest::new("h4");
    // 保活骨架 + 委托
    let h = nest_scope!(nest, |s| {
        let n = alloc_node(s, 1);
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    let _pin = nest.pin(&h);
    let hd: H<Node> = nest.delegate(&h);
    // minor 可跑（&self 与委托共存）
    nest.collect_minor();
    assert!(hd.map(|_| ()).is_some(), "委托期 minor 后对象仍存活");
    // major（&mut self）在此处被借用检查拦截——编译错误证明（见注释）：
    // nest.collect(); // E0502：H 持 &'a Nest，major 需释放 H
    nest.destroy();
}

/// 5. H 是 Copy——闭包内复用/传递。
#[test]
fn h_is_copy() {
    let mut nest = Nest::new("h5");
    let h = nest_scope!(nest, |s| {
        let n = alloc_node(s, 7);
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    let hd: H<Node> = nest.delegate(&h);
    let hd2 = hd; // Copy
    assert_eq!(hd.map(|n| node_val(n)), Some(7));
    assert_eq!(hd2.map(|n| node_val(n)), Some(7));
    nest.destroy();
}

/// 6. 降级：H → Handle（可存储/传递回弱引用世界）。
#[test]
fn h_downgrade_to_handle() {
    let mut nest = Nest::new("h6");
    let h = nest_scope!(nest, |s| {
        let n = alloc_node(s, 9);
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    let hd: H<Node> = nest.delegate(&h);
    let h_back: Handle<Node> = hd.handle();
    assert_eq!(h_back.addr(), h.addr());
    nest.destroy();
}
