//! 混合精确路径（P2）：`Trace` trait + `GcVisitor`。
//!
//! 可选 opt-in：类型实现 `Trace`（用 `#[derive(Trace)]` 或手写）后，
//! 经 `alloc_traced` 分配，mark 走**精确字段遍历**（替代保守逐字扫描）。
//! 未实现 `Trace` 的类型继续走保守路径——零侵入承诺不变。

use crate::header::header_of;
use crate::nest::NestInner;
use crate::GC;

/// 精确 trace 契约：把本对象的所有 GC 引用字段报告给 visitor。
///
/// # Safety
/// 实现必须：只访问 `&self`（不可变），仅通过 `visitor` 报告引用，
/// 不搬走/修改巢内对象。derive 宏生成的实现满足这些约束。
pub unsafe trait Trace {
    fn trace(&self, visitor: &mut GcVisitor<'_>);
}

/// mark 期间的引用报告器：`visit`/`visit_raw` 把候选地址压入 mark 工作栈
/// （含 16 对齐 / 堆区间 / 存活表 / magic 四重验证，与保守扫描一致）。
pub struct GcVisitor<'a> {
    pub(crate) stack: &'a mut Vec<u64>,
    pub(crate) inner: &'a NestInner,
    /// 本次 trace 报告的确认边数（L-2：leak_report 对精确路径也统计）。
    pub(crate) edges: u64,
}

impl GcVisitor<'_> {
    /// 报告一个 GC 引用（精确路径的推荐方式）。携带 generation 校验（H-3：
    /// 陈旧 GC 字段（子对象已 sweep、地址被新对象复用）不误报为新对象）。
    pub fn visit<T>(&mut self, gc: &GC<'_, T>) {
        self.push_addr(gc.addr, Some(gc.generation));
    }

    /// 报告一个裸指针（保守方式：把值当潜在地址，无 generation 信息）。
    pub fn visit_raw(&mut self, ptr: *mut u8) {
        self.push_addr(ptr as usize, None);
    }

    fn push_addr(&mut self, addr: usize, generation: Option<u64>) {
        let heap_base = self.inner.base as usize;
        let heap_end = heap_base + self.inner.cap;
        if addr & 0xF != 0 || addr < heap_base || addr >= heap_end {
            return;
        }
        let Some(&idx) = self.inner.addr_index.get(&addr) else {
            return;
        };
        let hdr = unsafe { &*header_of(addr as *const u8) };
        if !hdr.is_valid() {
            return;
        }
        // H-3：精确路径的 generation 校验（GC 字段自带的 gen 与对象头一致才压栈）
        if let Some(gen) = generation {
            if hdr.generation != gen {
                return;
            }
        }
        let child_id = self.inner.objects[idx as usize].id;
        self.edges += 1; // L-2：精确路径边计数（leak_report）
        self.stack.push(child_id);
    }
}

unsafe impl<T> Trace for GC<'_, T> {
    fn trace(&self, visitor: &mut GcVisitor<'_>) {
        visitor.visit(self);
    }
}
