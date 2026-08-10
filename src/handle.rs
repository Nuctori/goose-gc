//! 跨边界引用 `Handle<T>`：弱引用（D2），`(nest_id, addr, generation)` 三重校验（HR-3/H-4/H-5）。

use std::marker::PhantomData;

/// 跨边界引用。**弱引用**：不保活对象，`collect()` 后可能失效（`with` 返回 `None`）。
/// `T` 仅为类型标记（防错用）：`PhantomData<fn(T)>`（逆变）不传播 `T` 的生命周期——
/// Handle 是值（nest_id+addr+generation），与 scope 生命周期无关。
pub struct Handle<T> {
    pub(crate) nest_id: u64,
    pub(crate) addr: usize,
    pub(crate) generation: u64,
    pub(crate) _marker: PhantomData<fn(T)>,
}

// 手动 Clone/Copy：无条件（derive 会对 PhantomData<fn(T)> 误传播 T: Clone——
// Handle 是纯值（nest_id+addr+generation），与 T 的任何 trait 无关）。
impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Handle<T> {}

impl<T> Handle<T> {
    /// 被引用对象的 payload 地址（诊断/测试/export_raw 反向用）。
    pub fn addr(&self) -> usize {
        self.addr
    }

    /// 对象驻留代数（地址复用后递增；弱引用校验用）。
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 以不透明形式传给 C FFI（`gn_handle_t`）。
    pub fn raw(&self) -> u64 {
        // 压缩：高 32 位 generation，低 32 位为 addr 低 32 位（MVP 诊断用途，P1 定案二进制格式）。
        (self.generation << 32) | (self.addr as u64 & 0xFFFF_FFFF)
    }
}

/// 生命周期委托句柄（P5）：持 `&'a Nest` + `Handle<T>`——self-contained 的 monad 化操作。
///
/// 与 `Handle` 的区别：`Handle` 是纯值（弱引用，需外部 `nest.with` 两层闭包）；
/// `H` 委托 nest 的生命周期——`h.map(|v| ...)` 一层闭包取值，内部完成 pin 校验 + 借用。
///
/// 权衡（生命周期委托的对称性）：
/// - 委托期内 `collect(&mut self)` 被借用检查冻结（对象稳定，map 必成功——若创建时存活）
/// - `collect_minor(&self)` 兼容（分代工作流不受影响）
/// - 可 `handle()` 降级回弱引用世界
pub struct H<'a, T> {
    nest: &'a crate::nest::Nest,
    handle: Handle<T>,
}

impl<'a, T> H<'a, T> {
    pub fn new(nest: &'a crate::nest::Nest, handle: Handle<T>) -> Self {
        H { nest, handle }
    }

    /// 进入对象（monad map）：闭包内 `&T` 安全（对象级借用 + pin 校验）。
    /// 返回 `None` = Handle 已失效（创建委托时对象已回收/地址复用）。
    pub fn map<R>(&self, f: impl FnOnce(&T) -> R) -> Option<R> {
        self.nest.with(&self.handle, |gc| gc.with(f))
    }

    /// monad flat_map：闭包内 `&T`，返回 `Option<U>`（链式组合多对象）。
    pub fn flat_map<U>(&self, f: impl FnOnce(&T) -> Option<U>) -> Option<U> {
        self.nest.with(&self.handle, |gc| gc.with(f)).flatten()
    }

    /// 降级回弱引用 Handle（可存储/跨委托传递）。
    pub fn handle(&self) -> Handle<T> {
        self.handle
    }

    /// 被委托对象的 payload 地址。
    pub fn addr(&self) -> usize {
        self.handle.addr()
    }
}

// 手动 Copy/Clone：`&'a Nest` + `Handle`（均 Copy），与 T 的 trait 无关。
impl<T> Copy for H<'_, T> {}
impl<T> Clone for H<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> std::fmt::Debug for Handle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handle")
            .field("nest_id", &self.nest_id)
            .field("addr", &format_args!("{:#x}", self.addr))
            .field("generation", &self.generation)
            .finish()
    }
}
