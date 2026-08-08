//! C FFI 测试：直接调用 `gn_` 前缀函数（模拟 C 用户视角）。

use goose::c_api::*;

#[test]
fn c_new_scope_alloc_export_import() {
    unsafe {
        let nest = gn_nest_new(std::ptr::null(), 0);
        assert!(!nest.is_null());

        // 进入真空层
        let scope = gn_scope_enter(nest);
        assert!(!scope.is_null());

        // 分配两个节点，裸指针互连（C 风格）
        let a = gn_alloc(scope, 16);
        let b = gn_alloc(scope, 16);
        assert!(!a.is_null() && !b.is_null());
        *(a as *mut u64) = 1;
        *(b as *mut u64) = 2;

        // 导出 a
        let h = gn_export(scope, a);
        assert!(h.addr != 0);

        // 离开真空层（a、b 失去 Root）
        gn_scope_exit(scope);

        // collect 前：import 仍有效（对象尚未回收）
        let scope2 = gn_scope_enter(nest);
        let back = gn_import(scope2, h);
        assert!(!back.is_null());
        assert_eq!(*(back as *const u64), 1);
        gn_scope_exit(scope2);

        // collect → 弱引用失效（D2）
        gn_nest_collect(nest);
        let scope3 = gn_scope_enter(nest);
        let dead = gn_import(scope3, h);
        assert!(dead.is_null());
        gn_scope_exit(scope3);

        gn_nest_destroy(nest);
    }
}

/// H1：gn_alloc_dtor 注册 C dtor，sweep/destroy 时被调用。
#[test]
fn c_dtor_called_on_sweep() {
    static DTOR_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    unsafe extern "C" fn dtor(_p: *mut u8) {
        DTOR_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    unsafe {
        let nest = gn_nest_new(std::ptr::null(), 0);
        let scope = gn_scope_enter(nest);
        let obj = gn_alloc_dtor(scope, 8, Some(dtor));
        assert!(!obj.is_null());
        gn_scope_exit(scope);

        // 无 Root → collect 时 sweep 调 dtor
        gn_nest_collect(nest);
        assert_eq!(
            DTOR_CALLS.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "dtor 应在 sweep 时调用一次"
        );

        gn_nest_destroy(nest);
        // destroy 时无存活对象，不重复调用
        assert_eq!(DTOR_CALLS.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}

/// H2：gn_root_register 跨 collect 保活。
#[test]
fn c_root_register_keeps_alive() {
    unsafe {
        let nest = gn_nest_new(std::ptr::null(), 0);
        let scope = gn_scope_enter(nest);
        let obj = gn_alloc(scope, 8);
        *(obj as *mut u64) = 42;

        // 登记外部 Root
        let root = gn_root_register(nest, obj);
        assert!(root != 0);
        gn_scope_exit(scope);

        // collect：对象因 root 保活
        gn_nest_collect(nest);
        assert_eq!(*(obj as *const u64), 42, "root 登记后对象应存活");

        // 注销 → collect → 回收
        gn_root_unregister(nest, root);
        gn_nest_collect(nest);
        assert_eq!(gn_nest_live_count(nest), 0);

        gn_nest_destroy(nest);
    }
}

/// C 侧 destroy 语义 = free（与 Rust 侧幂等不同）：调用一次后指针失效。
/// 幂等保证属于 Rust `Nest::destroy`（destroyed 标志）。
#[test]
fn c_destroy_once() {
    unsafe {
        let nest = gn_nest_new(std::ptr::null(), 0);
        let scope = gn_scope_enter(nest);
        let _ = gn_alloc(scope, 8);
        gn_scope_exit(scope);
        gn_nest_destroy(nest);
    }
}

/// MD-2：destroy 后 scope 操作安全返回（不悬垂 UAF）。
/// 注：destroy 后再传 nest 指针的 API（collect/live_count/二次 destroy）是 free 后 use（文档违约）。
#[test]
fn c_scope_ops_after_destroy_safe() {
    unsafe {
        let nest = gn_nest_new(std::ptr::null(), 0);
        let scope = gn_scope_enter(nest);
        let _ = gn_alloc(scope, 8);
        // destroy 前：collect 正常
        gn_nest_collect(nest);
        // destroy：释放堆 + 句柄
        gn_nest_destroy(nest);
        // destroy 后：scope 操作经注册表 miss → 安全返回
        assert!(gn_alloc(scope, 8).is_null());
        gn_scope_exit(scope);
    }
}

/// HR-1/H-2：超大 size → NULL（不溢出越界写）。
#[test]
fn c_alloc_oversize_returns_null() {
    unsafe {
        let nest = gn_nest_new(std::ptr::null(), 0);
        let scope = gn_scope_enter(nest);
        let p = gn_alloc(scope, usize::MAX);
        assert!(p.is_null(), "usize::MAX size 应返回 NULL");
        let p2 = gn_alloc(scope, 1 << 40); // 1TB > 8MB 默认堆
        assert!(p2.is_null());
        gn_scope_exit(scope);
        gn_nest_destroy(nest);
    }
}

/// HR-2/HI-C：root_register + import + scope_exit → root 保活不受 import 注销影响（引用计数）。
#[test]
fn c_root_survives_import_scope_exit() {
    unsafe {
        let nest = gn_nest_new(std::ptr::null(), 0);

        // 建对象（scope1）并导出
        let s1 = gn_scope_enter(nest);
        let obj = gn_alloc(s1, 8);
        *obj = 42;
        let h = gn_export(s1, obj);
        assert!(h.addr != 0);

        // 长期 Root 登记
        let root = gn_root_register(nest, obj);
        assert!(root != 0);

        // 另一 scope import（临时 pin）后退出
        let s2 = gn_scope_enter(nest);
        let back = gn_import(s2, h);
        assert!(!back.is_null());
        gn_scope_exit(s2); // 应只递减 import 的 pin，不动 root 的 pin

        // 退出 s1：obj 失去 scope root，仅剩 root pin
        gn_scope_exit(s1);

        // collect：root pin 保活 obj
        gn_nest_collect(nest);
        assert_eq!(gn_nest_live_count(nest), 1);
        assert_eq!(*obj, 42, "root 登记应跨 import scope 保活");

        // 注销 root → collect → 回收
        gn_root_unregister(nest, root);
        gn_nest_collect(nest);
        assert_eq!(gn_nest_live_count(nest), 0);

        gn_nest_destroy(nest);
    }
}

/// H1 补充：dtor 在 destroy 路径被调用（现有测试只覆盖 sweep 路径）。
#[test]
fn c_dtor_called_on_destroy() {
    static DTOR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    unsafe extern "C" fn d(_p: *mut u8) {
        DTOR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    unsafe {
        let nest = gn_nest_new(std::ptr::null(), 0);
        let scope = gn_scope_enter(nest);
        // root 保活 → 不 sweep；destroy 时 dtor 应被调用
        let obj = gn_alloc_dtor(scope, 8, Some(d));
        let _r = gn_root_register(nest, obj);
        gn_scope_exit(scope);
        gn_nest_destroy(nest);
        assert_eq!(
            DTOR.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "dtor 应在 destroy 时调用一次"
        );
    }
}

/// 大对象 + 容量参数。
#[test]
fn c_custom_capacity() {
    unsafe {
        let nest = gn_nest_new(std::ptr::null(), 1 << 20); // 1MB
        assert!(!nest.is_null());
        let scope = gn_scope_enter(nest);
        let big = gn_alloc(scope, 512 * 1024);
        assert!(!big.is_null());
        *big = 0xAB;
        assert_eq!(*big, 0xAB);
        gn_scope_exit(scope);
        gn_nest_destroy(nest);
    }
}
