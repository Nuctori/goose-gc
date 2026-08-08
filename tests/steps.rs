//! 逐步定位崩溃段。
use goose::{nest_scope, Nest};

#[test]
fn a_new_only() {
    let mut nest = Nest::new("a");
    nest.destroy();
}

#[test]
fn b_alloc_only() {
    let mut nest = Nest::new("b");
    nest_scope!(nest, |s| {
        let gc = s.alloc(42i32);
        gc.with(|v| assert_eq!(*v, 42));
    });
    nest.destroy();
}

#[test]
fn c_alloc_collect() {
    let mut nest = Nest::new("c");
    nest_scope!(nest, |s| {
        let _ = s.alloc(42i32);
    });
    nest.collect();
    nest.destroy();
}

#[test]
fn d_alloc_export_with() {
    let mut nest = Nest::new("d");
    let h = nest_scope!(nest, |s| {
        s.alloc(String::from("hi")).export()
    });
    nest.with(&h, |gc| gc.with(|s| assert_eq!(s.as_str(), "hi")));
    nest.collect();
    nest.destroy();
}
