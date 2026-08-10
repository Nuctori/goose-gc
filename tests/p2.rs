//! P2 混合精确路径测试：#[derive(Trace)] + alloc_traced + 与保守路径共存。

use goose::{nest_scope, GcVisitor, Nest, Trace};

/// derive(Trace)：`next` 字段（Option<Gc<...>>）经精确 trace 报告。
/// Gc 生命周期参数随类型携带（Gc<'a, Node<'a>>）。
#[derive(Trace)]
#[allow(dead_code)]
struct Node<'a> {
    val: i32,
    next: Option<goose::Gc<'a, Node<'a>>>,
}

/// 精确路径保留：traced 对象经 trace_fn 保活字段边（Option<Gc> 的 niche 空洞
/// 不参与——精确 trace 只读 Gc addr，不逐字扫描）。
#[test]
fn traced_field_ref_survives_collect() {
    let mut nest = Nest::new("traced");
    let _root = nest_scope!(nest, |s| {
        let a = s.alloc_traced(Node { val: 1, next: None });
        let b = s.alloc_traced(Node { val: 2, next: None });
        a.with_mut(|a| a.next = Some(b)); // Gc move 进字段
        unsafe { nest.root(&a) }
    });
    nest.collect();
    assert_eq!(nest.live_count(), 2, "traced 字段边经精确 trace 保留");
    nest.destroy();
}

/// 混合：traced 与保守对象共存，同一 collect 内各自路径生效。
#[test]
fn traced_and_conservative_coexist() {
    #[allow(dead_code)]
    struct Plain {
        next: *mut Plain,
    }
    let mut nest = Nest::new("mixed");
    let _root = nest_scope!(nest, |s| {
        let traced = s.alloc_traced(Node { val: 1, next: None });
        let plain = s.alloc(Plain {
            next: std::ptr::null_mut(),
        });
        // plain 引用 traced：保守扫描 plain 的裸指针字段 → 报 traced 地址
        plain.with_mut(|p| p.next = unsafe { traced.as_ptr() } as *mut Plain);
        unsafe { nest.root(&plain) } // pin plain（保守路径），traced 经其字段边存活
    });
    nest.collect();
    assert_eq!(nest.live_count(), 2, "traced + 保守对象共存保留");
    nest.destroy();
}

/// Vec<Gc<T>> 支持（derive 遍历 Vec 元素）；String 字段跳过。
#[derive(Trace)]
#[allow(dead_code)]
struct Bag<'a> {
    items: Vec<goose::Gc<'a, Node<'a>>>,
    label: String, // 非引用字段跳过
}

#[test]
fn traced_vec_of_gc() {
    let mut nest = Nest::new("bag");
    let _root = nest_scope!(nest, |s| {
        let item1 = s.alloc_traced(Node { val: 1, next: None });
        let item2 = s.alloc_traced(Node { val: 2, next: None });
        let bag = s.alloc_traced(Bag {
            items: vec![item1, item2],
            label: "pack".to_string(),
        });
        unsafe { nest.root(&bag) }
    });
    nest.collect();
    assert_eq!(nest.live_count(), 3, "Vec<Gc> 内元素经 trace 保留");
    nest.destroy();
}

/// F-A 回归：trace_fn panic 残留 mark 位后，下一次 collect 必须正确标记（mark 入口复位）。
#[test]
fn trace_panic_then_collect_recovers() {
    struct PanicTrace {
        next: *mut PanicTrace,
        boom: bool,
    }
    unsafe impl Trace for PanicTrace {
        fn trace(&self, _v: &mut GcVisitor<'_>) {
            if self.boom {
                panic!("trace boom");
            }
        }
    }
    let mut nest = Nest::new("panic_trace");
    let _root = nest_scope!(nest, |s| {
        let a = s.alloc_traced(PanicTrace {
            next: std::ptr::null_mut(),
            boom: true,
        });
        let b = s.alloc_traced(PanicTrace {
            next: std::ptr::null_mut(),
            boom: false,
        });
        a.with_mut(|a| a.next = unsafe { b.as_ptr() });
        unsafe { nest.root(&a) }
    });
    // 第一次 collect：trace(a) panic（mark 入口已复位；panic 中断在 mark，sweep 未执行）
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| nest.collect())).is_err());
    // 第二次 collect：mark 入口全量复位 → a 重新扫描 → 再次 panic（F-A 修复验证：
    // 若不复位，残留 mark=1 会让 a 跳过、b 被误 sweep → 下一次不再 panic 且 live 错误）
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| nest.collect())).is_err());
    // panic 从未进入 sweep → 无错误回收（修复前 b 会被误回收）
    assert_eq!(nest.live_count(), 2, "trace panic 不得导致错误回收");
    nest.destroy();
}

/// 手写 Trace（非 derive）同样可用。
struct Manual {
    next: *mut Manual,
}
unsafe impl Trace for Manual {
    fn trace(&self, v: &mut GcVisitor<'_>) {
        v.visit_raw(self.next as *mut u8);
    }
}

#[test]
fn manual_trace_impl() {
    let mut nest = Nest::new("manual");
    let _root = nest_scope!(nest, |s| {
        let a = s.alloc_traced(Manual {
            next: std::ptr::null_mut(),
        });
        let b = s.alloc_traced(Manual {
            next: std::ptr::null_mut(),
        });
        a.with_mut(|a| a.next = unsafe { b.as_ptr() });
        unsafe { nest.root(&a) }
    });
    nest.collect();
    assert_eq!(nest.live_count(), 2, "手写 Trace 精确路径保留");
    nest.destroy();
}
