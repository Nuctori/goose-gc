//! 真空层边界：`nest_scope!` 宏 + `ScopeGuard`（PDR §5.7，D1）。

use std::cell::RefCell;
use std::mem::MaybeUninit;

use crate::gc::Gc;
use crate::nest::Nest;

/// 作用域守卫：持有 `&Nest`（共享借用，支持嵌套）+ 本 scope 注册的 Root id 列表。
/// guard drop 时批量注销这些 Root（scope 结束 = 局部 Gc 全部失效）。
pub struct ScopeGuard<'a> {
    nest: &'a Nest,
    roots: RefCell<Vec<u64>>,
}

impl<'a> ScopeGuard<'a> {
    /// 本 scope 所属 Nest（guard 借用的 &'a Nest）。
    pub fn nest(&self) -> &'a Nest {
        self.nest
    }

    pub(crate) fn new(nest: &'a Nest) -> Self {
        ScopeGuard {
            nest,
            roots: RefCell::new(Vec::new()),
        }
    }

    /// 在真空层内分配（D1：'scope 绑定 guard）。
    pub fn alloc<T>(&self, val: T) -> Gc<'a, T> {
        let gc = self.nest.alloc(val);
        self.roots.borrow_mut().push(gc.id);
        gc
    }

    /// 逐字段初始化路径（CR-2，推荐）：闭包内必须初始化 T 的所有字段。
    pub fn alloc_with<T, F>(&self, f: F) -> Gc<'a, T>
    where
        F: FnOnce(&mut MaybeUninit<T>),
    {
        let gc = self.nest.alloc_with(f);
        self.roots.borrow_mut().push(gc.id);
        gc
    }

    /// 混合精确路径（P2）：`T: Trace` 走精确字段遍历。
    pub fn alloc_traced<T: crate::trace::Trace>(&self, val: T) -> Gc<'a, T> {
        let gc = self.nest.alloc_traced(val);
        self.roots.borrow_mut().push(gc.id);
        gc
    }
}

impl Drop for ScopeGuard<'_> {
    fn drop(&mut self) {
        let ids: Vec<u64> = self.roots.borrow().clone();
        self.nest.unregister_roots(&ids);
    }
}

/// 进入语义真空层。
///
/// ```
/// use goose::{Nest, nest_scope};
/// let mut nest = Nest::new("demo");
/// let h = nest_scope!(nest, |scope| {
///     let p = scope.alloc(42i32);
///     p.export()
/// });
/// nest.destroy();
/// ```
#[macro_export]
macro_rules! nest_scope {
    ($nest:expr, |$scope:ident| $body:block) => {{
        let __guard = $nest.enter(); // enter(&self) 共享借用（嵌套合法）
        let $scope = &__guard; // 'scope 绑定 guard，逃逸被借用检查拦截（D1）
        $body // __guard drop 时注销本 scope 全部 Root
    }};
}
