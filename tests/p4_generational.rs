//! P4：分代 GC（参考 Lua 5.4/5.5——age 分代 + 写记录集 + minor/major）。
//!
//! 设计：Header.age（0=young0, 1=young1, 2=old）；minor 只回收 young；
//! old→young 引用由 with_mut 出口记 dirty（记录集）；存活晋升 old；
//! major 全量标记并重置存活者 age=young1（下轮 minor 可展开全部，防漏标）。

use goose::{nest_scope, Nest};

/// 年龄常量（与实现一致，测试内省用）。
const AGE_YOUNG1: u8 = 1;
const AGE_OLD: u8 = 2;

/// 自引用节点（保守路径：裸指针互连，零侵入）。
#[repr(C)]
struct Node {
    val: u64,
    next: *mut Node,
}

fn alloc_node(s: &goose::ScopeGuard<'_>, val: u64, next: *mut Node) -> *mut Node {
    let gc = s.alloc_with(|slot: &mut std::mem::MaybeUninit<Node>| {
        let p = slot.as_mut_ptr();
        unsafe {
            (*p).val = val;
            (*p).next = next;
        }
    });
    unsafe { gc.as_ptr() }
}

// ============ 红测试（先写，编译失败 = 分代 API 尚未存在） ============

/// 1. minor 回收不可达 young，保留可达 old 骨架。
#[test]
fn minor_reclaims_dead_young_keeps_old() {
    let mut nest = Nest::new("gen-1");
    // 建 old 骨架：A 经 pin 保活，B 被 A 引用（保守边）
    let a_ptr = {
        let h = nest_scope!(nest, |s| {
            let b = alloc_node(s, 2, std::ptr::null_mut());
            let a = alloc_node(s, 1, b);
            nest.export_raw::<Node>(a as usize).unwrap()
        });
        let _pin = unsafe { nest.pin(&h) };
        // 多轮 minor 让 A/B 晋升 old
        for _ in 0..3 {
            nest.collect_minor();
        }
        assert_eq!(nest.object_age(h.addr()), Some(AGE_OLD), "A 应晋升 old");
        h.addr()
    };
    // 每轮：新 young（不可达）→ minor 回收；骨架经 pin 存活
    for _ in 0..5 {
        let young = {
            let h = nest_scope!(nest, |s| {
                let y = alloc_node(s, 99, std::ptr::null_mut());
                nest.export_raw::<Node>(y as usize).unwrap()
            });
            h.addr()
        };
        nest.collect_minor();
        // young 已回收（无 pin 无引用）
        assert_eq!(nest.object_age(young), None, "不可达 young 应被 minor 回收");
    }
    // 骨架仍活
    assert!(nest.object_age(a_ptr).is_some(), "pin 的 old 骨架应存活");
    assert!(nest.live_count() >= 2);
    nest.destroy();
}

/// 2. 存活 young 多轮 minor 后晋升 old（行为验证）。
#[test]
fn minor_promotes_surviving_young() {
    let mut nest = Nest::new("gen-2");
    let h = nest_scope!(nest, |s| {
        let n = alloc_node(s, 7, std::ptr::null_mut());
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    let pin = unsafe { nest.pin(&h) };
    for _ in 0..2 {
        nest.collect_minor();
    }
    assert_eq!(
        nest.object_age(h.addr()),
        Some(AGE_OLD),
        "存活两轮应晋升 old"
    );
    assert!(nest.live_count() >= 1);
    drop(pin);
    // minor 不回收 old（Lua 语义：old 由 major 回收）——major 才回收
    nest.collect_minor();
    assert!(
        nest.object_age(h.addr()).is_some(),
        "minor 不 sweep old——解除 pin 的 OLD 仍存活"
    );
    nest.collect(); // major 全量
    assert_eq!(nest.object_age(h.addr()), None, "major 应回收不可达 old");
    nest.destroy();
}

/// 3. 【关键】old→young 写边（with_mut）记 dirty → young 保活。
#[test]
fn old_to_young_write_keeps_young_alive() {
    let mut nest = Nest::new("gen-3");
    // old 骨架 A
    let h_a = nest_scope!(nest, |s| {
        let a = alloc_node(s, 1, std::ptr::null_mut());
        nest.export_raw::<Node>(a as usize).unwrap()
    });
    let _pin_a = unsafe { nest.pin(&h_a) };
    for _ in 0..3 {
        nest.collect_minor();
    }
    assert_eq!(nest.object_age(h_a.addr()), Some(AGE_OLD));

    // 新 young C，写入 A.next（with_mut → dirty 记录集）
    let h_c = nest_scope!(nest, |s| {
        let c = alloc_node(s, 3, std::ptr::null_mut());
        nest.export_raw::<Node>(c as usize).unwrap()
    });
    let c_addr = h_c.addr();
    nest.with(&h_a, |gc| {
        gc.with_mut(|a| {
            a.next = c_addr as *mut Node;
        });
    });
    // 关键：A.with_mut 后 C 无独立 pin——仅 A→C 边保活
    nest.collect_minor();
    assert!(
        nest.object_age(h_c.addr()).is_some(),
        "old→young 引用（dirty 记录集）应保活 young"
    );
    nest.destroy();
}

/// 4. major 后存活者 age 重置 young1——下轮 minor 展开全部对象，不漏 young。
#[test]
fn major_resets_survivors_so_next_minor_expands_all() {
    let mut nest = Nest::new("gen-4");
    let h_a = nest_scope!(nest, |s| {
        let a = alloc_node(s, 1, std::ptr::null_mut());
        nest.export_raw::<Node>(a as usize).unwrap()
    });
    let pin = unsafe { nest.pin(&h_a) };
    nest.collect(); // major
                    // major 后存活者 age = young1（不是 old）——保证下轮 minor 可展开
    let age = nest.object_age(h_a.addr());
    assert_eq!(age, Some(AGE_YOUNG1), "major 后存活者应重置为 young1");

    // 新 young B 挂在 A 上（不经 with_mut——用对象图：B 独立，A 不指它——B 应被回收）
    let h_b = nest_scope!(nest, |s| {
        let b = alloc_node(s, 2, std::ptr::null_mut());
        nest.export_raw::<Node>(b as usize).unwrap()
    });
    nest.collect_minor();
    assert_eq!(nest.object_age(h_b.addr()), None, "不可达 young 应回收");
    assert!(nest.object_age(h_a.addr()).is_some(), "A 应存活");
    drop(pin);
    nest.destroy();
}

/// 5. 无 young 时 minor 无副作用（不破坏 old）。
#[test]
fn minor_without_young_is_noop() {
    let mut nest = Nest::new("gen-5");
    let h = nest_scope!(nest, |s| {
        let n = alloc_node(s, 5, std::ptr::null_mut());
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    let pin = unsafe { nest.pin(&h) };
    for _ in 0..3 {
        nest.collect_minor();
    }
    assert_eq!(nest.object_age(h.addr()), Some(AGE_OLD));
    // 无 young：minor 不动 old
    nest.collect_minor();
    assert!(nest.object_age(h.addr()).is_some());
    // major 后一切仍对
    nest.collect();
    assert!(nest.object_age(h.addr()).is_some());
    drop(pin);
    nest.destroy();
}

/// 6. minor 回收后地址复用 generation 递增（Handle 失效）。
#[test]
fn minor_reuse_increments_generation() {
    let mut nest = Nest::new("gen-6");
    let h = nest_scope!(nest, |s| {
        let n = alloc_node(s, 42, std::ptr::null_mut());
        nest.export_raw::<Node>(n as usize).unwrap()
    });
    let gen0 = h.generation();
    nest.collect_minor(); // 不可达 → 回收 → 地址进 free-list
    assert_eq!(nest.object_age(h.addr()), None);
    // 复用同地址（可能）：再分配
    for _ in 0..8 {
        let h2 = nest_scope!(nest, |s| {
            let n = alloc_node(s, 43, std::ptr::null_mut());
            nest.export_raw::<Node>(n as usize).unwrap()
        });
        if h2.addr() == h.addr() {
            assert!(h2.generation() > gen0, "地址复用必须 generation 递增");
            break;
        }
        nest.collect_minor();
    }
    nest.destroy();
}
