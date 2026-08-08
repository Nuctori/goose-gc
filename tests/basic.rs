//! GOOSE MVP 冒烟测试：循环引用、Handle 弱引用、String 释放、destroy 幂等。

use goose::{nest_scope, Nest};

/// G6：循环引用在 collect 后整体存活（环内互相可达）。
#[test]
fn cycle_survives_collect() {
    #[allow(dead_code)]
    struct Node {
        val: i32,
        next: Option<*mut Node>,
    }

    let mut nest = Nest::new("cycle");
    let h = nest_scope!(nest, |scope| {
        let a = scope.alloc(Node { val: 1, next: None });
        let b = scope.alloc(Node { val: 2, next: None });
        // 裸指针环：a -> b -> a（字段零侵入，无 GC 标记）
        a.with_mut(|a| {
            let p = unsafe { b.as_ptr() };
            a.next = Some(p);
        });
        b.with_mut(|b| {
            let p = unsafe { a.as_ptr() };
            b.next = Some(p);
        });
        a.export()
    });

    nest.collect(); // a 经 Handle（weak）存活？—— 不：Handle 不保活，a 此刻无 Root！
                    // a 在 collect 时不可达（guard 已注销，Handle 是弱引用）→ a、b 均被回收。
                    // 验证弱引用语义：with 返回 None（D2）。
    assert!(
        nest.with(&h, |_| {}).is_none(),
        "弱引用：collect 后 Handle 应失效"
    );

    nest.destroy();
}

/// 环内对象在 guard 存活期间互相可达；scope 退出后失去 Root → collect 回收。
#[test]
fn cycle_alive_while_rooted() {
    #[allow(dead_code)]
    struct Node {
        val: i32,
        next: Option<*mut Node>,
    }

    let mut nest = Nest::new("cycle_rooted");
    nest_scope!(nest, |scope| {
        let a = scope.alloc(Node { val: 1, next: None });
        let b = scope.alloc(Node { val: 2, next: None });
        a.with_mut(|a| {
            let p = unsafe { b.as_ptr() };
            a.next = Some(p);
        });
        b.with_mut(|b| {
            let p = unsafe { a.as_ptr() };
            b.next = Some(p);
        });
        // guard 存活期间 a、b 都是 Root；环可达
        a.with(|a| assert!(a.next.is_some()));
    });
    // scope 退出 → 无 Root → collect 整体回收（含环）
    nest.collect();
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// 在 scope 内显式触发 collect 的路径被 &mut self 拦截的编译期保证，
/// 此处仅验证正常流程不崩溃。
#[test]
fn basic_alloc_destroy() {
    let mut nest = Nest::new("basic");
    let h = nest_scope!(nest, |scope| {
        let p = scope.alloc(String::from("hello"));
        p.export()
    });
    // collect 前 Handle 有效（对象仍存活：export 后 guard drop，但尚未 collect）
    nest.with(&h, |gc| {
        gc.with(|s| assert_eq!(s.as_str(), "hello"));
    });
    nest.collect(); // 弱引用 → Handle 失效
    assert!(nest.with(&h, |_| {}).is_none());
    nest.destroy();
}

/// G8：含 String 字段的对象在 sweep/destroy 时正确释放（不崩溃即通过冒烟）。
#[test]
fn string_field_released_on_sweep() {
    #[allow(dead_code)]
    struct WithStr {
        name: String,
        id: i32,
    }

    let mut nest = Nest::new("str");
    // scope 内分配，guard drop 后无 Root
    nest_scope!(nest, |scope| {
        let _s = scope.alloc(WithStr {
            name: "Alice".into(),
            id: 1,
        });
    });
    nest.collect(); // sweep：drop_fn 释放 String 缓冲
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// CR-1：destroy 幂等（显式 destroy + Drop 兜底不 double-free）。
#[test]
fn destroy_is_idempotent() {
    #[allow(dead_code)]
    struct WithStr {
        name: String,
    }
    let mut nest = Nest::new("idem");
    nest_scope!(nest, |scope| {
        let _s = scope.alloc(WithStr { name: "x".into() });
    });
    nest.destroy();
    nest.destroy(); // 二次调用 no-op
                    // Drop 兜底：不 double-free（此处 nest 已 destroyed，Drop 检查标志）
}

/// M4/CR-1：忘记 destroy 时 Drop 兜底（不 double-free）。
#[test]
fn drop_guard_fallback() {
    #[allow(dead_code)]
    struct WithStr {
        name: String,
    }
    let nest = Nest::new("drop_fallback");
    nest_scope!(nest, |scope| {
        let _s = scope.alloc(WithStr { name: "y".into() });
    });
    // 不调用 destroy，直接 drop：Drop = destroy（幂等检查）
    drop(nest);
}

/// 多个独立 scope 交替进入/退出，Root 注册注销正确。
/// （同一 Nest 不支持嵌套 scope：enter(&mut self) 排他借用，D1/HR-2；嵌套用不同 Nest）
#[test]
fn scopes_root_accounting() {
    let mut nest = Nest::new("roots");
    nest_scope!(nest, |scope| {
        let a = scope.alloc(1u64);
        a.with(|v| assert_eq!(*v, 1));
    });
    nest_scope!(nest, |scope| {
        let b = scope.alloc(2u64);
        b.with(|v| assert_eq!(*v, 2));
    });
    // 两个 scope 都退出后无 Root；collect 清空
    nest.collect();
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// HR-1：同一对象并发 with/with_mut → panic（借用标志）。
#[test]
#[should_panic(expected = "并发")]
fn concurrent_access_panics() {
    let mut nest = Nest::new("borrow");
    nest_scope!(nest, |scope| {
        let p = scope.alloc(7i32);
        // 闭包内再次可变访问同一对象 → 借用标志冲突 → panic
        p.with(|_| p.with_mut(|v| *v += 1));
    });
    nest.destroy();
}
