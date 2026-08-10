//! 随机 API 序列 fuzz：字节流驱动 Nest 操作序列（new/alloc/collect/collect_minor/destroy/pin/with）。
//! 目标：任意序列不产生未捕获崩溃 / UB（Miri 会另行验证）/ 泄漏。
//!
//! 注意：catch_unwind 只吞「设计内 panic」（如容量 assert）——segfault/abort（UB 的实机形态）仍会炸进程，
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
        // 至多 4 个 Nest（字节驱动 create/destroy）
        let mut nests: Vec<goose::Nest> = Vec::new();
        let mut handles: Vec<goose::Handle<Node>> = Vec::new();
        for &b in data.iter().take(512) {
            let op = b % 8;
            match op {
                0 => {
                    // new（随机容量：1KB..64MB）
                    let cap = 1024usize << (b % 17);
                    let n = goose::Nest::with_capacity("fuzz", cap);
                    if nests.len() < 4 {
                        nests.push(n);
                    } else {
                        n.destroy();
                    }
                }
                1 => {
                    // alloc + export（随机 val）
                    if let Some(nest) = nests.first() {
                        let h = goose::nest_scope!(nest, |s| {
                            let gc = s.alloc_with(|slot: &mut std::mem::MaybeUninit<Node>| {
                                let p = slot.as_mut_ptr();
                                unsafe {
                                    (*p).val = b as u64;
                                    (*p).next = std::ptr::null_mut();
                                }
                            });
                            nest.export_raw::<Node>(gc.as_ptr() as usize).unwrap()
                        });
                        if handles.len() < 64 {
                            handles.push(h);
                        }
                    }
                }
                2 => {
                    // collect（major）
                    for nest in &nests {
                        nest.collect();
                    }
                }
                3 => {
                    // collect_minor（分代）
                    for nest in &nests {
                        nest.collect_minor();
                    }
                }
                4 => {
                    // with（Handle 弱引用——可能失效，必须安全）
                    if let Some(nest) = nests.first() {
                        if let Some(h) = handles.first() {
                            let _ = nest.with(h, |gc| {
                                gc.with(|n| {
                                    let _ = n.val;
                                });
                            });
                        }
                    }
                }
                5 => {
                    // pin + drop（pin 生命周期）
                    if let Some(nest) = nests.first() {
                        if let Some(h) = handles.first() {
                            let _pin = nest.pin(h);
                            nest.collect_minor();
                        }
                    }
                }
                6 => {
                    // destroy 第一个（后续操作必须安全失败/幂等）
                    if !nests.is_empty() {
                        let mut n = nests.remove(0);
                        n.destroy();
                    }
                }
                7 => {
                    // live_count / object_age 内省
                    if let Some(nest) = nests.first() {
                        let _ = nest.live_count();
                        if let Some(h) = handles.first() {
                            let _ = nest.object_age(h.addr());
                        }
                    }
                }
                _ => {}
            }
        }
        for mut nest in nests {
            nest.destroy();
        }
    }));
});
