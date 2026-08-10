//! 生产集成验证：请求循环服务模拟 + 泄漏断言 + 长跑稳定性 + 分代生产形态。
//!
//! 形态：像真实服务一样——每请求一个 Nest（解析+求值+destroy）→ 无跨请求残留；
//! 或共享 Nest 分代（old 缓存骨架 pin + 每请求 young churn + collect_minor）。

use goose::{nest_scope, Nest};

/// 自引用节点（保守路径，与 E2E 示例同构）。
#[repr(C)]
struct Node {
    val: u64,
    next: *mut Node,
}

fn alloc_node(s: &goose::ScopeGuard<'_>, val: u64, next: *mut Node) -> *mut Node {
    let gc = s.alloc_with(|slot: &mut std::mem::MaybeUninit<Node>| {
        let p = slot.as_mut_ptr();
        unsafe {
            (*p).val = val;
            (*p).next = next;
        }
    });
    unsafe { gc.as_ptr() }
}

/// 生产形态 1：每请求一个 Nest（请求级对象图生命周期）。
/// 1000 请求 × 每次 3 个表达式 churn → destroy → 断言无残留、无泄漏。
#[test]
fn service_request_cycle_no_leak() {
    for i in 0..1000u64 {
        let mut nest = Nest::new("req");
        for _ in 0..3 {
            nest_scope!(nest, |s| {
                let _ = alloc_node(s, i, std::ptr::null_mut());
            });
            nest.collect();
        }
        assert_eq!(nest.live_count(), 0, "请求结束应无存活对象（区域化）");
        let stats = nest.leak_report();
        assert!(
            stats.edges <= 2,
            "无互连的请求内对象不应产生大量误标边（误标观测）"
        );
        nest.destroy();
    }
}

/// 生产形态 2：共享 Nest + 分代——old 缓存骨架（pin）+ 每请求 young churn。
/// 1000 请求后：缓存存活、young 全回收（分代 minor 的正确性）。
#[test]
fn service_shared_nest_generational() {
    let mut nest = Nest::new("shared");
    // 缓存骨架：100 个对象 pin（跨请求存活）
    let mut pins = Vec::new();
    for _ in 0..100 {
        let h = nest_scope!(nest, |s| {
            let n = alloc_node(s, 1, std::ptr::null_mut());
            nest.export_raw::<Node>(n as usize).unwrap()
        });
        pins.push(unsafe { nest.pin(&h) });
    }
    // 请求循环：每请求 1 个 young（不可达）→ minor 回收
    for i in 0..1000u64 {
        nest_scope!(nest, |s| {
            let _ = alloc_node(s, i, std::ptr::null_mut());
        });
        nest.collect_minor();
    }
    assert_eq!(nest.live_count(), 100, "缓存骨架存活，全部 young 已回收");
    // 周期 major 后缓存仍在
    nest.collect();
    assert_eq!(nest.live_count(), 100);
    drop(pins);
    nest.destroy();
}

/// 生产形态 3：共享 Nest + 分代 + old→young 写入（服务把新对象挂到缓存）。
/// 验证记录集（dirty）在请求循环中保活挂载对象。
#[test]
fn service_shared_nest_old_to_young_edge() {
    let mut nest = Nest::new("shared-edge");
    // 缓存骨架 A（pin + 晋升 old）
    let h_a = nest_scope!(nest, |s| {
        let a = alloc_node(s, 1, std::ptr::null_mut());
        nest.export_raw::<Node>(a as usize).unwrap()
    });
    let pin_a = unsafe { nest.pin(&h_a) };
    for _ in 0..3 {
        nest.collect_minor();
    }
    // 请求循环：新对象挂到 A（with_mut → dirty），保留最近 5 个 Handle
    let mut recent: Vec<goose::Handle<Node>> = Vec::new();
    for i in 0..100u64 {
        let h = nest_scope!(nest, |s| {
            let n = alloc_node(s, i, std::ptr::null_mut());
            nest.export_raw::<Node>(n as usize).unwrap()
        });
        let addr = h.addr();
        nest.with(&h_a, |gc| {
            gc.with_mut(|a| {
                a.next = addr as *mut Node;
            });
        });
        recent.push(h);
        if recent.len() > 5 {
            recent.remove(0);
        }
        nest.collect_minor();
    }
    // 最近挂载的（A.next 指向）存活——记录集保活（Handle 校验）
    let last = recent.last().unwrap();
    assert!(
        nest.with(last, |_| {}).is_some(),
        "挂载到 old 的 young 应被记录集保活"
    );
    // 被 A.next 覆盖的应回收——记录集不误保活（Handle generation 校验，
    // 地址复用 + gen 递增 = with 失败，不会误命中新对象）
    for h in &recent[..recent.len() - 1] {
        assert!(
            nest.with(h, |_| {}).is_none(),
            "被 A.next 覆盖的 young 不应存活（记录集精确）"
        );
    }
    drop(pin_a);
    nest.destroy();
}

/// 生产形态 4：长跑稳定性——1000 轮 churn 后 live_count 稳定、无累积。
#[test]
fn long_running_churn_stable() {
    let mut nest = Nest::new("long");
    for i in 0..1000u64 {
        nest_scope!(nest, |s| {
            for j in 0..100u64 {
                let _ = alloc_node(s, i * 100 + j, std::ptr::null_mut());
            }
        });
        nest.collect();
        if i % 100 == 0 {
            assert!(nest.live_count() <= 1, "长跑后不应有对象累积（i={i}）");
        }
    }
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// 生产形态 5：handle 生命周期——请求循环中 Handle 弱引用正确失效（generation 校验）。
#[test]
fn service_handle_invalidation() {
    let mut nest = Nest::new("handle-life");
    // 一批短命对象，全部 export 后立即回收
    let mut handles = Vec::new();
    for i in 0..100u64 {
        let h = nest_scope!(nest, |s| {
            let n = alloc_node(s, i, std::ptr::null_mut());
            nest.export_raw::<Node>(n as usize).unwrap()
        });
        handles.push(h);
    }
    nest.collect(); // 全部不可达 → 回收
                    // 旧 Handle 的 with 应失败（或对象已死）
    let mut alive = 0;
    for h in &handles {
        if nest.with(h, |gc| gc.with(|_| {})).is_some() {
            alive += 1;
        }
    }
    assert_eq!(alive, 0, "回收后旧 Handle 不应解析成功");
    nest.destroy();
}
