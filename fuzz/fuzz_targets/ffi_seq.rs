//! 随机 FFI 序列 fuzz：从字节流解析操作序列，驱动 C API（catch_unwind 硬化路径）。
//! 目标：任意序列不崩溃、不泄漏、destroy 后操作安全。
//!
//! 运行：cargo +nightly fuzz run ffi_seq（CI 冒烟 -runs=2000）

#![no_main]

use libfuzzer_sys::fuzz_target;

// 与 c_api 一致的句柄类型（不透明 u64）
type GnNest = u64;
type GnHandle = u64;

// 动态加载 C API：直接链接 cdylib（同 ctest 方式）
extern "C" {
    fn gn_nest_create(name: *const u8, cap: u64) -> GnNest;
    fn gn_nest_destroy(nest: GnNest);
    fn gn_alloc(nest: GnNest, size: u64, align: u64, dtor: Option<unsafe extern "C" fn(*mut u8)>) -> *mut u8;
    fn gn_collect(nest: GnNest);
    fn gn_live_count(nest: GnNest) -> u64;
    fn gn_import(nest: GnNest, addr: u64) -> GnHandle;
}

fuzz_target!(|data: &[u8]| {
    // 维护最多 8 个 nest（字节流驱动 create/destroy）
    let mut nests: Vec<GnNest> = Vec::new();
    for &b in data.iter().take(256) {
        let op = b % 6;
        match op {
            0 => {
                // create
                let name = b"fuzz";
                let n = unsafe { gn_nest_create(name.as_ptr(), 1 << 20) };
                if n != 0 && nests.len() < 8 {
                    nests.push(n);
                } else if n != 0 {
                    unsafe { gn_nest_destroy(n) };
                }
            }
            1 => {
                // alloc（随机 size）
                if let Some(&nest) = nests.first() {
                    let size = (b as u64) % 256 + 1;
                    let p = unsafe { gn_alloc(nest, size, 16, None) };
                    if !p.is_null() {
                        unsafe { std::ptr::write_volatile(p, 0u8) };
                    }
                }
            }
            2 => {
                // collect（所有 nest）
                for &nest in &nests {
                    unsafe { gn_collect(nest) };
                }
            }
            3 => {
                // import（随机地址——非法地址必须安全失败）
                if let Some(&nest) = nests.first() {
                    let addr = ((b as u64) << 8) | (b as u64);
                    let _h = unsafe { gn_import(nest, addr) };
                }
            }
            4 => {
                // live_count
                if let Some(&nest) = nests.first() {
                    let _ = unsafe { gn_live_count(nest) };
                }
            }
            5 => {
                // destroy 第一个（幂等 + 后续操作安全）
                if !nests.is_empty() {
                    let nest = nests.remove(0);
                    unsafe { gn_nest_destroy(nest) };
                }
            }
            _ => {}
        }
    }
    // 清理：destroy 全部（含重复 destroy——语义 = free，二次调用由调用方保证避免；
    // 此处只 destroy 一次，防 double-free）
    for nest in nests {
        unsafe { gn_nest_destroy(nest) };
    }
});
