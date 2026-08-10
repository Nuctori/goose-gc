//! P1 新功能测试：free-list 复用 + generation、alloc_with、高对齐、嵌套 scope。

use goose::{nest_scope, Nest};

/// H-4/H-5：对象被回收进 free-list，地址复用后旧 Handle 因 generation 递增而失效。
#[test]
fn free_list_reuse_invalidates_old_handle() {
    struct Blob {
        x: u64,
    }
    let mut nest = Nest::new("reuse");
    let h = nest_scope!(nest, |s| { s.alloc(Blob { x: 1 }).export() });
    nest.collect(); // 回收 → 进 free-list
    assert!(nest.with(&h, |_| {}).is_none());

    // 再分配同 size：first-fit 复用（地址可能相同，但 generation 已 +1）
    let h2 = nest_scope!(nest, |s| { s.alloc(Blob { x: 2 }).export() });
    // 旧 Handle 依然失效（即使地址被复用）
    assert!(nest.with(&h, |_| {}).is_none());
    // 新 Handle 有效
    nest.with(&h2, |gc| gc.with(|b| assert_eq!(b.x, 2)));
    nest.destroy();
}

/// CR-2：alloc_with 逐字段初始化（零填充保证 padding 确定）。
#[test]
fn alloc_with_fieldwise_init() {
    struct Pair {
        a: u32,
        b: u32,
    }
    let mut nest = Nest::new("alloc_with");
    let h = nest_scope!(nest, |s| {
        let gc = s.alloc_with(|slot| {
            let p: *mut Pair = slot.as_mut_ptr();
            unsafe {
                (*p).a = 1;
                (*p).b = 2;
            }
        });
        gc.with(|p| assert_eq!((p.a, p.b), (1, 2)));
        gc.export()
    });
    nest.with(&h, |gc| gc.with(|p| assert_eq!((p.a, p.b), (1, 2))));
    nest.collect();
    nest.destroy();
}

/// M-7：高对齐类型（64 字节）正常分配（header 前 pad，payload 满足对齐）。
#[test]
fn high_alignment_types() {
    #[repr(align(64))]
    struct Aligned {
        data: [u8; 64],
        next: Option<*mut Aligned>,
    }
    let mut nest = Nest::new("align");
    nest_scope!(nest, |s| {
        let a = s.alloc(Aligned {
            data: [1u8; 64],
            next: None,
        });
        let b = s.alloc(Aligned {
            data: [2u8; 64],
            next: None,
        });
        a.with_mut(|a| a.next = Some(unsafe { b.as_ptr() }));
        a.with(|a| {
            assert!(a.next.is_some());
            assert_eq!(a.data[0], 1);
        });
    });
    nest.collect();
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// 嵌套 scope：内层退出不影响外层 Root；各自注销正确。
#[test]
fn nested_scopes() {
    let mut nest = Nest::new("nested");
    nest_scope!(nest, |s1| {
        let a = s1.alloc(1u64);
        nest_scope!(nest, |s2| {
            let b = s2.alloc(2u64);
            b.with(|v| assert_eq!(*v, 2));
        });
        // 内层已退出（b 失去 Root），a 仍存活
        a.with(|v| assert_eq!(*v, 1));
    });
    nest.collect();
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// P1-7：leak_report 误标观测可用。
#[test]
fn leak_report_stats() {
    let mut nest = Nest::new("stats");
    let _root = nest_scope!(nest, |s| {
        let a = s.alloc(1u64);
        let _b = s.alloc(2u64);
        unsafe { nest.root(&a) } // pin a → collect 扫描 a
    });
    nest.collect();
    let stats = nest.leak_report();
    assert!(stats.objects_scanned >= 1, "应扫描被 pin 的对象");
    assert!(stats.words_scanned >= 1);
    nest.destroy();
}

/// CR-A 回归：align-8 类型经外部 Root 保活，字段裸指针引用另一对象，
/// collect 后两者都应存活（保守扫描的保留语义——审计探针曾实证 live_count 2→1）。
#[test]
fn field_ref_survives_collect_via_root() {
    #[allow(dead_code)]
    struct Node {
        val: i32,
        next: *mut Node, // 裸指针（8 字节全定义；1.9x 起 Option<*mut T> 无 niche=16B，写 None 留空洞）
    }
    let mut nest = Nest::new("cr-a");
    let root = nest_scope!(nest, |s| {
        // CR-2：带 padding 的类型必须用 alloc_with（逐字段）——alloc(val) 整值拷贝
        // 会传播源值未初始化 padding（miri 实证）。
        let a = s.alloc_with(|slot| {
            let p: *mut Node = slot.as_mut_ptr();
            unsafe {
                (*p).val = 1;
                (*p).next = std::ptr::null_mut();
            }
        });
        let b = s.alloc_with(|slot| {
            let p: *mut Node = slot.as_mut_ptr();
            unsafe {
                (*p).val = 2;
                (*p).next = std::ptr::null_mut();
            }
        });
        a.with_mut(|a| a.next = unsafe { b.as_ptr() });
        unsafe { nest.root(&a) } // 外部 Root：guard drop 后 a 仍被 pin
    });
    // scope 结束：a、b 失去 scope root；a 经 root 保活
    nest.collect();
    assert_eq!(
        nest.live_count(),
        2,
        "a 经 Root 存活，b 经 a.next 字段边存活（CR-A：payload 必须 16 对齐）"
    );
    drop(root);
    nest.collect();
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// HI-A：with 闭包内可再入 with（不同对象）——三段式借用已修复。
#[test]
fn with_reentrant_two_handles() {
    let mut nest = Nest::new("reentrant");
    let (h1, h2) = nest_scope!(nest, |s| {
        let a = s.alloc(1u64);
        let b = s.alloc(2u64);
        (a.export(), b.export())
    });
    let sum = nest.with(&h1, |g1| {
        g1.with(|a| nest.with(&h2, |g2| g2.with(|b| a + b)))
    });
    assert_eq!(sum, Some(Some(3)));
    nest.collect();
    nest.destroy();
}

/// HI-B：scope 内直调 alloc 后 drop GC → 对象不永生（GC Drop 注销 root）。
#[test]
fn direct_alloc_dropped_gc_collectable() {
    let mut nest = Nest::new("hi-b");
    {
        nest_scope!(nest, |s| {
            let _ = s.alloc(7i32);
        });
    }
    nest.collect();
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// 循环 + collect + 复用：环回收后地址可复用，新对象不误伤旧 Handle。
#[test]
fn cycle_then_reuse() {
    struct Node {
        val: i32,
        next: Option<*mut Node>,
    }
    let mut nest = Nest::new("cycle_reuse");
    let h = nest_scope!(nest, |s| {
        let a = s.alloc(Node { val: 1, next: None });
        let b = s.alloc(Node { val: 2, next: None });
        a.with_mut(|a| a.next = Some(unsafe { b.as_ptr() }));
        b.with_mut(|b| b.next = Some(unsafe { a.as_ptr() }));
        a.export()
    });
    nest.collect(); // 环不可达 → 整体回收
    assert!(nest.with(&h, |_| {}).is_none());
    // 复用后分配正常
    let h2 = nest_scope!(nest, |s| { s.alloc(Node { val: 3, next: None }).export() });
    nest.with(&h2, |gc| gc.with(|n| assert_eq!(n.val, 3)));
    nest.destroy();
}
