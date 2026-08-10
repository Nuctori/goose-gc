//! 测试驱动修复批次（跨领域审计 F-H/L-2/F-E + 性能优化）：
//! 每个修复先有失败/验证测试。

use goose::{nest_scope, Nest};

/// F-H：with 闭包 panic → pin/borrow 计数必须恢复（catch_unwind 保证）。
#[test]
fn with_panic_recovers_borrow_and_pin() {
    let mut nest = Nest::new("panic_recover");
    let h = nest_scope!(nest, |s| {
        let g = s.alloc(1u64);
        g.export()
    });
    // with 闭包 panic
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        nest.with(&h, |_| panic!("boom"));
    }));
    assert!(r.is_err(), "闭包 panic 应传播");
    // 再次 with 同一 handle 成功（pin 计数已恢复，借用已释放）
    assert_eq!(
        nest.with(&h, |g| g.with(|v| *v)),
        Some(1),
        "panic 后 pin/borrow 应恢复"
    );
    // 连续多次 panic + 恢复
    for _ in 0..5 {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            nest.with(&h, |_| panic!("boom again"));
        }));
    }
    assert_eq!(
        nest.with(&h, |g| g.with(|v| *v)),
        Some(1),
        "重复 panic 不累积泄漏"
    );
    nest.collect();
    nest.destroy();
}

/// L-2：leak_report 对 traced 对象也统计 edges（精确路径边计数）。
#[test]
fn leak_report_counts_traced_edges() {
    #[derive(goose::Trace)]
    #[allow(dead_code)]
    struct Node<'a> {
        next: Option<goose::Gc<'a, Node<'a>>>,
    }
    let mut nest = Nest::new("traced_stats");
    let _root = nest_scope!(nest, |s| {
        let a = s.alloc_traced(Node { next: None });
        let b = s.alloc_traced(Node { next: None });
        a.with_mut(|a| a.next = Some(b));
        unsafe { nest.root(&a) }
    });
    nest.collect();
    let stats = nest.leak_report();
    assert!(
        stats.edges >= 1,
        "traced 对象经 trace 报告的边应计入 leak_report"
    );
    assert_eq!(nest.live_count(), 2);
    nest.destroy();
}

/// F-E/F-C：destroy 后 Root drop 安全（destroy 清 pins → Root::drop unpin no-op）。
/// （destroy 后 root() 不可达：无 Gc 可传——alloc 在 destroy 后 panic 是文档化契约）
#[test]
fn root_drop_after_destroy_safe() {
    let mut nest = Nest::new("root_destroy");
    let root;
    {
        let g = nest_scope!(nest, |s| { s.alloc(1u64) });
        root = unsafe { nest.root(&g) };
        // g 在此 drop（释放 &nest 借用）
    }
    nest.destroy(); // 清 pins（含 root 登记的）
    drop(root); // destroy 后 drop Root：is_alive false → skip unpin，安全
}

/// rebuild 优化：无回收的 collect 不破坏索引（对象仍可达、Handle 仍有效）。
#[test]
fn collect_without_sweep_keeps_index() {
    let mut nest = Nest::new("no_sweep");
    let mut roots = Vec::new();
    let h = nest_scope!(nest, |s| {
        let a = s.alloc(1u64);
        let b = s.alloc(2u64);
        let _ = (&a, &b); // 全部 pin 保活，无需字段边
        roots.push(unsafe { nest.root(&a) });
        roots.push(unsafe { nest.root(&b) });
        a.export()
    });
    // 全部 pin → collect 无回收
    nest.collect();
    assert_eq!(nest.live_count(), 2);
    // 索引完整：Handle 仍有效
    assert_eq!(nest.with(&h, |g| g.with(|v| *v)), Some(1));
    nest.collect();
    assert_eq!(nest.live_count(), 2, "第二次无回收 collect 索引仍完整");
    drop(roots);
    nest.collect();
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}
