//! 巢内引用 `GC<'scope, T>`：只在 alloc 返回值与 scope 内出现，
//! 绝不出现在 struct 字段中（PDR §3.2 设计约束）。
//!
//! 访问走闭包 API（C2/HR-1）：`with` / `with_mut` + 运行期借用标志；
//! `as_ptr()` 是 unsafe 逃生口，文档化「禁止 ptr::read 搬走 T」。

use std::cell::RefCell;
use std::marker::PhantomData;
use std::ptr::NonNull;

use crate::nest::Nest;

/// 巢内引用。`'scope` 绑定 scope guard（D1），逃逸被借用检查拦截。
///
/// 非 Copy、非 Clone：每个 GC 是唯一身份（LW-2），避免 Root 注册错位。
pub struct GC<'scope, T> {
    pub(crate) nest: &'scope Nest,
    pub(crate) id: u64,
    pub(crate) addr: usize,
    pub(crate) generation: u64,
    ptr: NonNull<T>,
    /// 运行期借用标志（HR-1 简化：GC 级；对象级 P1）。
    borrow: RefCell<()>,
    _marker: PhantomData<&'scope ()>,
}

impl<'scope, T> GC<'scope, T> {
    pub(crate) fn from_parts(
        nest: &'scope Nest,
        id: u64,
        addr: usize,
        generation: u64,
        ptr: NonNull<T>,
    ) -> Self {
        GC {
            nest,
            id,
            addr,
            generation,
            ptr,
            borrow: RefCell::new(()),
            _marker: PhantomData,
        }
    }

    /// 只读访问。闭包内对象被临时视为存活（根集合已含本对象，PDR §5.3）。
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let _g = self.borrow.try_borrow().unwrap_or_else(|_| {
            panic!("GOOSE: 同一对象并发 with/with_mut 访问（HR-1）")
        });
        // SAFETY: ptr 指向巢内已初始化的 T；借用标志保证无别名 &mut。
        f(unsafe { self.ptr.as_ref() })
    }

    /// 可变访问。同一对象并发可变访问 → panic（HR-1）。
    pub fn with_mut<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let _g = self.borrow.try_borrow_mut().unwrap_or_else(|_| {
            panic!("GOOSE: 同一对象并发 with/with_mut 访问（HR-1）")
        });
        // SAFETY: 借用标志保证互斥；T 在巢内，未被移动（C2：闭包内禁止 ptr::read 搬走）。
        f(unsafe { self.ptr.as_ptr().as_mut().unwrap() })
    }

    /// unsafe 逃生口（C2）。文档化约束：
    /// - 禁止 `ptr::read` 将 T 搬离巢内（否则 destroy 时 double-free）
    /// - 拿到的裸指针不能用于保活对象（H2：Root 只认 GC<T>）
    ///
    /// # Safety
    /// 调用方必须保证：不通过 `ptr::read`/`ptr::copy` 搬走 T；
    /// 裸指针仅用于读写字段，不用于保活对象；
    /// 返回的指针在 scope 结束后失效。
    pub unsafe fn as_ptr(&self) -> *mut T {
        self.ptr.as_ptr()
    }

    /// 唯一合法出口：GC<T> → Handle<T>（跨边界凭证，弱引用，D2）。
    pub fn export(self) -> crate::Handle<T> {
        crate::Handle {
            nest_id: self.nest.id(),
            addr: self.addr,
            generation: self.generation,
            _marker: PhantomData,
        }
    }
}

impl<T> std::fmt::Debug for GC<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GC")
            .field("id", &self.id)
            .field("addr", &self.addr)
            .finish()
    }
}

impl<T> Drop for GC<'_, T> {
    fn drop(&mut self) {
        // HI-B：GC 不再持有引用时注销自身 Root（scope 内直调 alloc 后 drop 的对象
        // 不会永生；guard drop 时的批量注销对已移除 id 是无操作）。
        self.nest.drop_root_id(self.id);
    }
}
