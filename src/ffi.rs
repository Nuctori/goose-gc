//! 平台内存原语：匿名 mmap（Unix）/ VirtualAlloc（Windows）。
//!
//! 提供**不可移动的专用堆区域**（PDR §5.1：独立区域，不混用全局堆）。
//! mmap/VirtualAlloc 返回页对齐（≥16）零初始化内存，满足 C1 零填充前提。

use std::os::raw::{c_int, c_void};

#[cfg(unix)]
extern "C" {
    fn mmap(
        addr: *mut c_void,
        length: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        offset: isize,
    ) -> *mut c_void;
    fn munmap(addr: *mut c_void, length: usize) -> c_int;
}

#[cfg(windows)]
extern "system" {
    fn VirtualAlloc(
        lp_address: *mut c_void,
        dw_size: usize,
        fl_allocation_type: u32,
        fl_protect: u32,
    ) -> *mut c_void;
    fn VirtualFree(lp_address: *mut c_void, dw_size: usize, dw_free_type: u32) -> c_int;
}

/// 分配 `size` 字节匿名内存（页对齐，零初始化）。失败返回 `null_mut()`。
///
/// # Safety
/// 调用方负责 `free_pages` 配对；返回指针不可移动。
#[cfg(not(miri))]
pub unsafe fn alloc_pages(size: usize) -> *mut u8 {
    #[cfg(unix)]
    {
        const PROT_READ: c_int = 0x1;
        const PROT_WRITE: c_int = 0x2;
        const MAP_PRIVATE: c_int = 0x02;
        // MAP_ANONYMOUS 平台差异：Linux 0x20，BSD/macOS 0x1000
        #[cfg(target_os = "linux")]
        const MAP_ANONYMOUS: c_int = 0x20;
        #[cfg(not(target_os = "linux"))]
        const MAP_ANONYMOUS: c_int = 0x1000;
        const MAP_FAILED: isize = -1;

        let p = mmap(
            std::ptr::null_mut(),
            size,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            -1,
            0,
        );
        if p as isize == MAP_FAILED {
            std::ptr::null_mut()
        } else {
            p as *mut u8
        }
    }
    #[cfg(windows)]
    {
        const MEM_RESERVE: u32 = 0x2000;
        const MEM_COMMIT: u32 = 0x1000;
        const PAGE_READWRITE: u32 = 0x04;
        VirtualAlloc(
            std::ptr::null_mut(),
            size,
            MEM_RESERVE | MEM_COMMIT,
            PAGE_READWRITE,
        ) as *mut u8
    }
}

/// 释放 `alloc_pages` 返回的区域。
///
/// # Safety
/// `ptr` 必须是 `alloc_pages` 的返回值且未释放过。
#[cfg(not(miri))]
pub unsafe fn free_pages(ptr: *mut u8, size: usize) {
    #[cfg(unix)]
    {
        munmap(ptr as *mut c_void, size);
    }
    #[cfg(windows)]
    {
        let _ = size;
        const MEM_RELEASE: u32 = 0x8000;
        VirtualFree(ptr as *mut c_void, 0, MEM_RELEASE);
    }
}

/// Miri 分支：不支持 FFI（VirtualAlloc/mmap），用 std::alloc 模拟
/// （64 字节对齐 + 零初始化，与页对齐语义对齐；Miri 支持 std::alloc）。
#[cfg(miri)]
pub unsafe fn alloc_pages(size: usize) -> *mut u8 {
    let layout = std::alloc::Layout::from_size_align(size, 64).unwrap();
    std::alloc::alloc_zeroed(layout)
}

#[cfg(miri)]
pub unsafe fn free_pages(ptr: *mut u8, size: usize) {
    let layout = std::alloc::Layout::from_size_align(size, 64).unwrap();
    std::alloc::dealloc(ptr, layout);
}
