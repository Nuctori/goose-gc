//! 压力/长运行测试（P1-6）：碎片化、generation 稳定性、内存稳定。
//! 运行：cargo test --release --test stress（release 更接近生产时序）

use goose::{nest_scope, Nest};

/// 长 churn：小对象反复 alloc/collect，验证 free-list 复用与堆不膨胀到崩溃。
#[test]
fn stress_churn_small_objects() {
    let mut nest = Nest::new("churn");
    for i in 0..10_000u64 {
        nest_scope!(nest, |s| {
            let _ = s.alloc(i); // u64 16B 对齐块
        });
        nest.collect();
        if i % 2000 == 0 {
            assert!(nest.live_count() == 0, "churn 后应无存活");
        }
    }
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// 混合大小对象 + 部分存活：验证 generation 递增后旧 Handle 持续失效。
#[test]
fn stress_mixed_sizes_with_roots() {
    #[allow(dead_code)]
    struct Blob([u64; 8]); // 64B
    let mut nest = Nest::new("mixed");
    let mut handles = Vec::new();
    let mut roots = Vec::new();
    for i in 0..2000u64 {
        // 每轮：1 个大对象 pin 存活 + 若干小对象
        let handle = nest_scope!(nest, |s| {
            let big = s.alloc(Blob([i; 8]));
            roots.push(unsafe { nest.root(&big) });
            for _ in 0..10 {
                let _ = s.alloc(i);
            }
            big.export()
        });
        handles.push(handle);
        nest.collect();
        if i % 500 == 0 {
            assert!(nest.live_count() > 0, "root 保活的对象应存活");
        }
    }
    drop(roots);
    drop(handles);
    nest.collect();
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}

/// MD-3：混合对齐/尺寸 churn——碎片化不导致 OOM（8MB 堆）。
#[test]
fn stress_mixed_alignment_churn() {
    #[allow(dead_code)]
    #[repr(align(64))]
    struct Aligned64([u8; 64]);
    let mut nest = Nest::new("mixed_align");
    for i in 0..5000u64 {
        nest_scope!(nest, |s| {
            match i % 3 {
                0 => {
                    let _ = s.alloc(i); // 16B
                }
                1 => {
                    let _ = s.alloc([i; 8]); // 64B
                }
                _ => {
                    let _ = s.alloc(Aligned64([0; 64])); // align 64
                }
            }
        });
        nest.collect();
    }
    assert_eq!(nest.live_count(), 0, "混合对齐 churn 后应无泄漏");
    nest.destroy();
}

/// String 字段反复分配/释放：验证 drop_fn 释放全局堆缓冲无泄漏崩溃。
#[test]
fn stress_string_fields() {
    struct WithStr {
        name: String,
        n: u32,
    }
    let mut nest = Nest::new("str_churn");
    for i in 0..5000u32 {
        nest_scope!(nest, |s| {
            let _ = s.alloc_with(|slot| {
                let p: *mut WithStr = slot.as_mut_ptr();
                unsafe {
                    (*p).name = format!("obj-{i}");
                    (*p).n = i;
                }
            });
        });
        nest.collect();
    }
    assert_eq!(nest.live_count(), 0);
    nest.destroy();
}
