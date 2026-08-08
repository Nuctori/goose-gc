//! fuzz-lite：确定性随机 FFI 输入压力（无外部依赖的轻量 fuzz）。
//! 用固定种子随机调用 gn_ API（随机 size/ptr/handle/顺序），验证不崩溃。
//! 完整 fuzzing 用 cargo-fuzz（P2 评估文档）。

use goose::c_api::*;

/// 伪随机数生成器（xorshift64，确定性）。
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn usize(&mut self, max: usize) -> usize {
        (self.next() % max as u64) as usize
    }
}

#[test]
fn fuzz_random_ffi_sequence() {
    let mut rng = Rng(0x474F_4F53_4500_0001);
    for _seed in 0..50 {
        unsafe {
            let nest = gn_nest_new(std::ptr::null(), 64 * 1024); // 64KB 小堆
            if nest.is_null() {
                continue;
            }
            let mut ptrs: Vec<*mut u8> = Vec::new();
            let mut handles: Vec<gn_handle_t> = Vec::new();
            let mut roots: Vec<u64> = Vec::new();

            for _ in 0..200 {
                match rng.usize(8) {
                    0 => {
                        // alloc 随机 size（含 0 / 超大）
                        let s = match rng.usize(4) {
                            0 => 0,
                            1 => usize::MAX,
                            2 => rng.usize(1024),
                            _ => rng.usize(128) + 1,
                        };
                        let scope = if ptrs.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            gn_scope_enter(nest)
                        };
                        let p = gn_alloc(scope, s);
                        if !p.is_null() && s != 0 && s < 1024 {
                            ptrs.push(p);
                        }
                        if !scope.is_null() {
                            gn_scope_exit(scope);
                        }
                    }
                    1 => {
                        // export
                        if !ptrs.is_empty() {
                            let i = rng.usize(ptrs.len());
                            let scope = gn_scope_enter(nest);
                            handles.push(gn_export(scope, ptrs[i]));
                            gn_scope_exit(scope);
                        }
                    }
                    2 => {
                        // import（随机 handle，含零值）
                        let scope = gn_scope_enter(nest);
                        let h = if handles.is_empty() || rng.usize(2) == 0 {
                            gn_handle_t {
                                addr: 0,
                                generation: 0,
                            }
                        } else {
                            handles[rng.usize(handles.len())]
                        };
                        let _ = gn_import(scope, h);
                        gn_scope_exit(scope);
                    }
                    3 => {
                        // root_register（随机 ptr，含野指针）
                        let p = if ptrs.is_empty() || rng.usize(2) == 0 {
                            rng.usize(0x1000) as *mut u8 // 野指针
                        } else {
                            ptrs[rng.usize(ptrs.len())]
                        };
                        let r = gn_root_register(nest, p);
                        if r != 0 {
                            roots.push(r);
                        }
                    }
                    4 => {
                        // root_unregister
                        if !roots.is_empty() {
                            let i = rng.usize(roots.len());
                            gn_root_unregister(nest, roots.remove(i));
                        }
                    }
                    5 => gn_nest_collect(nest),
                    6 => {
                        // alloc_dtor
                        let scope = gn_scope_enter(nest);
                        let p = gn_alloc_dtor(scope, rng.usize(64) + 1, Some(fuzz_dtor));
                        if !p.is_null() {
                            ptrs.push(p);
                        }
                        gn_scope_exit(scope);
                    }
                    _ => {
                        let _ = gn_nest_live_count(nest);
                        let _ = gn_nest_usage(nest);
                    }
                }
            }

            gn_nest_destroy(nest);
        }
    }
}

unsafe extern "C" fn fuzz_dtor(_p: *mut u8) {
    // 空 dtor：验证注册/调用路径不崩
}
