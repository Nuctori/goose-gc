//! C FFI（`gn_` 前缀，PDR §6.2 + §3.3 D3）。
//!
//! 零宏、纯函数 API。`gn_scope_t` 为自包含结构（nest_id + roots + pins），
//! 经全局注册表解析 Nest（MD-2：destroy 后 scope 操作安全返回，不悬垂）。
//!
//! C 侧语义：
//! - scope 内 `gn_alloc` 的对象在 scope 存活期间是 Root，`gn_scope_exit` 注销
//! - `gn_handle_t` 是弱引用（D2）：collect 后 `gn_import` 返回 NULL
//! - `gn_alloc_dtor` 注册 extern "C" 析构（H1）
//! - `gn_root_register` 为 scope 外长期引用显式登记（H2，引用计数）
//! - 所有入口 `catch_unwind`（H-3）；size 预检 + checked（HR-1/H-2）

use std::collections::HashMap;
use std::ffi::CStr;
use std::os::raw::{c_char, c_void};
use std::sync::{LazyLock, Mutex};

use crate::header::DropKind;
use crate::nest::Nest;

/// H-3：panic 跨 extern "C" 边界是 UB——所有 gn_ 入口用此宏兜底（abort）。
macro_rules! gn_guard {
    ($body:expr) => {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| $body)) {
            Ok(v) => v,
            Err(_) => {
                eprintln!("GOOSE: panic 跨 FFI 边界 — abort（H-3）");
                std::process::abort();
            }
        }
    };
}

/// `*mut Nest` 的 Send 包装（注册表存储用；单线程语义下仅解析，不跨线程使用）。
#[derive(Clone, Copy)]
struct NestPtr(*mut Nest);
// SAFETY: 注册表仅在单线程语义下解析；指针生命周期由 register/unregister 配对保证
unsafe impl Send for NestPtr {}

/// 全局 Nest 注册表（nest_id → NestPtr）。destroy 时移除；scope 经 nest_id 解析，
/// destroy 后 scope 操作查表 miss → 安全返回（MD-2，无泄漏）。
static NESTS: LazyLock<Mutex<HashMap<u64, NestPtr>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn register_nest(n: &Nest) {
    NESTS
        .lock()
        .unwrap()
        .insert(n.id(), NestPtr(n as *const Nest as *mut Nest));
}

fn unregister_nest(id: u64) {
    NESTS.lock().unwrap().remove(&id);
}

/// 解析存活 Nest（destroy 后返回 None）。
fn resolve_nest(id: u64) -> Option<&'static Nest> {
    let ptr = NESTS.lock().unwrap().get(&id).copied()?.0;
    // SAFETY: 注册表条目在 destroy 时移除后才 free，故解析到的指针必存活
    Some(unsafe { &*ptr })
}

/// 不透明 Nest 句柄（壳结构）：id 用于注册表解析（destroy 后安全），
/// inner 指向实际 Nest。destroy 释放两者；destroy 后再传本指针 = free 后 use（C 契约）。
#[repr(C)]
pub struct gn_nest_t {
    id: u64,
    inner: *mut Nest,
}

/// 不透明 scope 句柄（自包含：nest_id + 本 scope 的 Root/pin id 列表）。
#[repr(C)]
pub struct gn_scope_t {
    nest_id: u64,
    roots: Vec<u64>,
    /// import 产生的临时 pin id（scope exit 时统一 unpin，引用计数递减）。
    pins: Vec<u64>,
}

/// C 侧跨边界引用：(addr, generation)，弱引用（D2）。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct gn_handle_t {
    pub addr: u64,
    pub generation: u64,
}

type CDtor = unsafe extern "C" fn(*mut u8);

// ---- Nest ----

/// 建巢。`name` 可传 NULL（须 NUL 终止）；`cap` 为 0 时用默认容量。
/// 堆分配失败返回 NULL。
///
/// # Safety
/// 返回的指针须由 [`gn_nest_destroy`] 释放。
#[no_mangle]
pub unsafe extern "C" fn gn_nest_new(name: *const c_char, cap: usize) -> *mut gn_nest_t {
    gn_guard!({
        let name_owned = if name.is_null() {
            String::new()
        } else {
            CStr::from_ptr(name).to_string_lossy().into_owned()
        };
        let cap = if cap == 0 {
            crate::nest::DEFAULT_CAP
        } else {
            cap
        };
        let nest = match Nest::try_with_capacity(&name_owned, cap) {
            Some(n) => n,
            None => return std::ptr::null_mut(),
        };
        // 先装箱（固定地址），再注册——register 存的指针必须指向堆上最终对象
        let inner = Box::into_raw(Box::new(nest));
        let n = unsafe { &*inner };
        register_nest(n);
        let id = n.id();
        let shell = Box::new(gn_nest_t { id, inner });
        Box::into_raw(shell)
    })
}

/// 拆巢。语义 = free（调用一次）：释放堆资源与句柄。
/// destroy 之后：**已存在**的 scope 的 alloc/import/exit 经注册表查不到 → 安全返回 NULL/no-op；
/// **不得再调用**：以 nest 指针为参数的 API（collect/live_count/usage/scope_enter/root_register/root_unregister）
/// 及二次 destroy（free 后 use）。
///
/// # Safety
/// `nest` 必须是 [`gn_nest_new`] 返回的指针，调用一次。
#[no_mangle]
pub unsafe extern "C" fn gn_nest_destroy(nest: *mut gn_nest_t) {
    gn_guard!({
        if nest.is_null() {
            return;
        }
        let shell = Box::from_raw(nest);
        if !shell.inner.is_null() {
            let mut n = Box::from_raw(shell.inner);
            unregister_nest(n.id());
            if n.is_alive() {
                n.destroy();
            }
        }
        // shell（gn_nest_t）随之释放
    })
}

/// 外部驱动回收（`nest` 必须未 destroy）。
///
/// # Safety
/// `nest` 必须有效且未 destroy。
#[no_mangle]
pub unsafe extern "C" fn gn_nest_collect(nest: *mut gn_nest_t) {
    gn_guard!({
        if !nest.is_null() {
            let n = &mut *(*nest).inner;
            if n.is_alive() {
                n.collect();
            }
        }
    })
}

/// 存活对象数（诊断；`nest` 必须未 destroy）。
///
/// # Safety
/// `nest` 必须有效且未 destroy。
#[no_mangle]
pub unsafe extern "C" fn gn_nest_live_count(nest: *const gn_nest_t) -> usize {
    gn_guard!({
        if nest.is_null() {
            0
        } else {
            (*(*(nest as *mut gn_nest_t)).inner).live_count()
        }
    })
}

// ---- Scope ----

/// 进入真空层。
///
/// # Safety
/// `nest` 必须有效；返回的 scope 须由 [`gn_scope_exit`] 释放（调用一次）。
#[no_mangle]
pub unsafe extern "C" fn gn_scope_enter(nest: *mut gn_nest_t) -> *mut gn_scope_t {
    gn_guard!({
        if nest.is_null() {
            return std::ptr::null_mut();
        }
        let shell = &*nest;
        let scope = Box::new(gn_scope_t {
            nest_id: shell.id,
            roots: Vec::new(),
            pins: Vec::new(),
        });
        Box::into_raw(scope)
    })
}

/// 离开真空层：注销本 scope 全部 Root 与 import 临时 pin（调用一次）。
/// destroy 后调用：查表 miss，直接释放 scope（安全，MD-2）。
///
/// # Safety
/// `scope` 必须是 [`gn_scope_enter`] 返回且未释放的指针；调用后失效。
#[no_mangle]
pub unsafe extern "C" fn gn_scope_exit(scope: *mut gn_scope_t) {
    gn_guard!({
        if scope.is_null() {
            return;
        }
        let scope = Box::from_raw(scope);
        if let Some(nest) = resolve_nest(scope.nest_id) {
            if nest.is_alive() {
                nest.unregister_roots(&scope.roots);
                for id in &scope.pins {
                    nest.unpin_id(*id);
                }
            }
        }
        // nest 已销毁：直接释放 scope（MD-2）
    })
}

// ---- 分配 ----

/// 在 scope 内分配（零初始化；scope 存活期间为 Root）。
/// 失败（null scope / size=0 / 超容量 / 溢出 / nest 已毁）返回 NULL。
///
/// # Safety
/// `scope` 必须有效；返回指针在 scope exit 后失效。
#[no_mangle]
pub unsafe extern "C" fn gn_alloc(scope: *mut gn_scope_t, size: usize) -> *mut u8 {
    gn_alloc_dtor(scope, size, None)
}

/// 带析构的分配（H1：C 侧泄漏闭环）。
///
/// # Safety
/// 同 [`gn_alloc`]；`dtor` 会在 sweep/destroy 时以 payload 指针调用，
/// dtor 内不得访问其他巢内对象、不得调用 gn_ 任何函数。
#[no_mangle]
pub unsafe extern "C" fn gn_alloc_dtor(
    scope: *mut gn_scope_t,
    size: usize,
    dtor: Option<CDtor>,
) -> *mut u8 {
    gn_guard!({
        if scope.is_null() || size == 0 {
            return std::ptr::null_mut();
        }
        let scope_ref = &mut *scope;
        let Some(nest) = resolve_nest(scope_ref.nest_id) else {
            return std::ptr::null_mut(); // destroy 后（MD-2）
        };
        if !nest.is_alive() {
            return std::ptr::null_mut();
        }
        // HR-1/H-2 + F-O：size 预检（含 header_off+Header::SIZE+对齐余量 ≈ size+72），
        // 溢出/超限/堆满返回 NULL（碎片化下 available 可能 ≥ size 但无整块容纳 total）
        if size.saturating_add(crate::header::Header::SIZE + 16) > nest.available() {
            return std::ptr::null_mut();
        }
        let drop_fn = dtor.map(DropKind::C);
        let (payload, id, _gen) = nest.alloc_raw(size, 16, drop_fn);
        scope_ref.roots.push(id);
        payload as *mut u8
    })
}

// ---- Handle ----

/// 导出：对象 → 弱引用 handle（D2，不保活）。
///
/// # Safety
/// `ptr` 必须是本 scope 内 `gn_alloc*` 返回且仍存活的对象指针。
#[no_mangle]
pub unsafe extern "C" fn gn_export(scope: *mut gn_scope_t, ptr: *mut u8) -> gn_handle_t {
    gn_guard!({
        let zero = gn_handle_t {
            addr: 0,
            generation: 0,
        };
        if scope.is_null() || ptr.is_null() {
            return zero;
        }
        let Some(nest) = resolve_nest((*scope).nest_id) else {
            return zero;
        };
        if !nest.is_alive() {
            return zero;
        }
        let addr = ptr as usize;
        // 先校验存活表命中再读头（LW-3）
        match nest.resolve_addr(addr) {
            Some((id, gen)) if id != 0 => {
                let _ = id;
                gn_handle_t {
                    addr: addr as u64,
                    generation: gen,
                }
            }
            _ => zero,
        }
    })
}

/// 导入：handle → 对象指针（弱引用校验 + 临时 pin 到 scope，引用计数）。
/// 失败（已回收 / 跨巢 / generation 不匹配 / nest 已毁）返回 NULL。
///
/// # Safety
/// `scope` 必须有效；返回指针在 scope exit 后失效。
#[no_mangle]
pub unsafe extern "C" fn gn_import(scope: *mut gn_scope_t, handle: gn_handle_t) -> *mut u8 {
    gn_guard!({
        if scope.is_null() {
            return std::ptr::null_mut();
        }
        let scope_ref = &mut *scope;
        let Some(nest) = resolve_nest(scope_ref.nest_id) else {
            return std::ptr::null_mut();
        };
        if !nest.is_alive() {
            return std::ptr::null_mut();
        }
        let addr = handle.addr as usize;
        match nest.resolve_raw(addr, handle.generation) {
            Some(id) => {
                nest.pin_id(id);
                scope_ref.pins.push(id); // scope exit 时 unpin（引用计数递减）
                addr as *mut u8
            }
            None => std::ptr::null_mut(),
        }
    })
}

// ---- Root 登记（scope 外长期引用，H2）----

/// 登记一个外部引用为 Root（返回 root id，0 表示失败）。引用计数：可多次登记。
///
/// # Safety
/// `ptr` 必须是本 nest 内 `gn_alloc*` 返回且仍存活的对象指针。
#[no_mangle]
pub unsafe extern "C" fn gn_root_register(nest: *mut gn_nest_t, ptr: *mut u8) -> u64 {
    gn_guard!({
        if nest.is_null() || ptr.is_null() {
            return 0;
        }
        let n = &*(*nest).inner;
        if !n.is_alive() {
            return 0;
        }
        let addr = ptr as usize;
        match n.resolve_addr(addr) {
            Some((id, _gen)) => {
                n.pin_id(id);
                id
            }
            None => 0,
        }
    })
}

/// 注销一个 Root（引用计数递减；与每次 [`gn_root_register`] 配对）。
///
/// # Safety
/// `root` 必须是 [`gn_root_register`] 的返回值。
#[no_mangle]
pub unsafe extern "C" fn gn_root_unregister(nest: *mut gn_nest_t, root: u64) {
    gn_guard!({
        if !nest.is_null() && root != 0 {
            let n = &*(*nest).inner;
            if n.is_alive() {
                n.unpin_id(root);
            }
        }
    })
}

/// 堆占用（诊断；`nest` 必须未 destroy）。
///
/// # Safety
/// `nest` 必须有效且未 destroy。
#[no_mangle]
pub unsafe extern "C" fn gn_nest_usage(nest: *const gn_nest_t) -> usize {
    gn_guard!({
        if nest.is_null() {
            0
        } else {
            (*(*(nest as *mut gn_nest_t)).inner).heap_usage()
        }
    })
}

// 抑制未使用警告（c_void 保留给未来 API 扩展）
#[allow(unused)]
fn _keep(_: *mut c_void) {}
