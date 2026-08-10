//! P6：审计发现修复的回归测试（T3-B1 分代漏标 UAF 等）。
//!
//! B1 复现：X 在 young1 时 with_mut 写入 young 目标 Y（此时 X 未晋升，
//! mark_dirty 只记 age >= OLD → 不记 dirty）；下一轮 minor X 晋升 OLD、
//! Y 存活晋升 young1；再下一轮 minor X 非 dirty 跳过展开 → Y 被 sweep——
//! 活对象 Y 被错误销毁，X.next 悬垂。

use goose::{nest_scope, Nest};

#[repr(C)]
struct Node {
    val: u64,
    next: *mut Node,
}

fn alloc_node(s: &goose::ScopeGuard<'_>, val: u64) -> *mut Node {
    let gc = s.alloc_with(|slot: &mut std::mem::MaybeUninit<Node>| {
        let p = slot.as_mut_ptr();
        unsafe {
            (*p).val = val;
            (*p).next = std::ptr::null_mut();
        }
    });
    unsafe { gc.as_ptr() }
}

/// B1：young→young 写边在晋升后必须仍保活目标（mark_dirty 覆盖 young1）。
#[test]
fn young_to_young_write_survives_promotion() {
    let mut nest = Nest::new("p6-b1");
    // X（将晋升）+ Y（被 X 写）
    let h_x = nest_scope!(nest, |s| {
        let x = alloc_node(s, 1);
        nest.export_raw::<Node>(x as usize).unwrap()
    });
    let pin_x = unsafe { nest.pin(&h_x) };
    // 第一轮 minor：X young0 → young1
    nest.collect_minor();
    assert_eq!(nest.object_age(h_x.addr()), Some(1), "X 应为 young1");

    // 关键：X(young1) 经 with_mut 写入 young Y（mark_dirty 不记 young1）
    let h_y = nest_scope!(nest, |s| {
        let y = alloc_node(s, 2);
        nest.export_raw::<Node>(y as usize).unwrap()
    });
    let y_addr = h_y.addr();
    nest.with(&h_x, |gc| {
        gc.with_mut(|x| {
            x.next = y_addr as *mut Node;
        });
    });

    // 第二轮 minor：X young1 → OLD（晋升），Y 经 X 展开存活 → young1
    nest.collect_minor();
    assert_eq!(nest.object_age(h_x.addr()), Some(2), "X 应晋升 OLD");
    assert!(
        nest.object_age(h_y.addr()).is_some(),
        "Y 应存活（X 展开保活）"
    );

    // 第三轮 minor：X OLD——若未记 dirty 则不展开 → Y 被误回收（UAF）
    nest.collect_minor();
    assert!(
        nest.object_age(h_y.addr()).is_some(),
        "Y 必须存活——晋升后的 X 仍指向它（漏标 = UAF）"
    );

    drop(pin_x);
    nest.destroy();
}
