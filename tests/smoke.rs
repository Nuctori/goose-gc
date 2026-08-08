//! 最小冒烟：new + destroy 是否本身崩溃。
use goose::{nest_scope, Nest};

#[test]
fn new_destroy() {
    let mut nest = Nest::new("smoke");
    nest.destroy();
}

#[test]
fn new_alloc_destroy() {
    let mut nest = Nest::new("smoke2");
    nest_scope!(nest, |s| {
        let _ = s.alloc(42i32);
    });
    nest.collect();
    nest.destroy();
}
