//! 随机 API 序列 fuzz：字节流驱动单 Nest 操作序列（new/alloc/collect/collect_minor/destroy/pin/with）。
//! 目标：任意序列不产生未捕获崩溃 / UB（Miri 另行验证）/ 泄漏。
//!
//! catch_unwind 只吞「设计内 panic」（容量 assert 等）——segfault/abort（UB 实机形态）仍炸进程，
//! libFuzzer 捕获即发现。运行：cargo +nightly fuzz run ffi_seq（CI 冒烟 -runs=2000）

#![no_main]

use libfuzzer_sys::fuzz_target;
use std::panic::{catch_unwind, AssertUnwindSafe};

#[repr(C)]
struct Node {
    val: u64,
    next: *mut Node,
}

fuzz_target!(|data: &[u8]| {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut nest: Option<goose::Nest> = None;
        let mut handles: Vec<goose::Handle<Node>> = Vec::new();
        for &b in data.iter().take(512) {
            let op = b % 8;
            match op {
                0 => {
                    // new（或重建：先 destroy 旧）
                    if let Some(mut n) = nest.take() {
                        n.destroy();
                    }
                    let cap = 1024usize << (b % 17);
                    nest = Some(goose::Nest::with_capacity("fuzz", cap));
                }
                1 => {
                    // alloc + export（随机 val）
                    if let Some(n) = &nest {
                        let h = goose::nest_scope!(n, |s| {
                            let gc = s.alloc_with(|slot: &mut std::mem::MaybeUninit<Node>| {
                                let p = slot.as_mut_ptr();
                                unsafe {
                                    (*p).val = b as u64;
                                    (*p).next = std::ptr::null_mut();
                                }
                            });
                            n.export_raw::<Node>(unsafe { gc.as_ptr() } as usize).unwrap()
                        });
                        if handles.len() < 64 {
                            handles.push(h);
                        }
                    }
                }
                2 => {
                    // collect（major）
                    if let Some(n) = &mut nest {
                        n.collect();
                    }
                }
                3 => {
                    // collect_minor（分代）
                    if let Some(n) = &nest {
                        n.collect_minor();
                    }
                }
                4 => {
                    // with（Handle 弱引用——可能失效，必须安全）
                    if let (Some(n), Some(h)) = (&nest, handles.first()) {
                        let _ = n.with(h, |gc| {
                            gc.with(|node| {
                                let _ = node.val;
                            });
                        });
                    }
                }
                5 => {
                    // pin + minor（pin 生命周期）
                    if let (Some(n), Some(h)) = (&nest, handles.first()) {
                        let _pin = unsafe { n.pin(h) };
                        n.collect_minor();
                    }
                }
                6 => {
                    // destroy（后续操作安全失败/幂等）
                    if let Some(mut n) = nest.take() {
                        n.destroy();
                    }
                    handles.clear();
                }
                7 => {
                    // 内省
                    if let Some(n) = &nest {
                        let _ = n.live_count();
                        if let Some(h) = handles.first() {
                            let _ = n.object_age(h.addr());
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(mut n) = nest {
            n.destroy();
        }
    }));
});
