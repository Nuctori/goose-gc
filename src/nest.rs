//! `Nest`：独立 GC 堆（mmap 专用区域）+ 户籍表 + Root Set（PDR §5.1/§5.5）。
//!
//! P1 落地项：
//! - mmap 专用堆（`ffi::alloc_pages`），固定容量，超限 panic（堆不可移动）
//! - free-list 复用 + generation 递增（地址复用 → 旧 Handle 失效，H-4/H-5）
//! - 高对齐类型支持（M-7）：[pad][Header(40)][payload]，header 紧邻 payload
//! - `alloc_with` 逐字段初始化（CR-2）；`alloc(val)` 保留但标注整值拷贝风险
//! - `enter(&self)`：嵌套 scope 合法（guard 共享借用 + collect(&mut self) 仍被借用检查拦截）

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::mem::MaybeUninit;

use crate::ffi;
use crate::gc::GC;
use crate::handle::Handle;
use crate::header::{header_of, DropKind, Header, TraceFn};
use crate::scan;
use crate::trace::{GcVisitor, Trace};

/// 默认堆容量（字节）。
pub const DEFAULT_CAP: usize = 8 * 1024 * 1024;

/// 户籍条目（M5：元数据全在对象头，此处仅定位索引）。
#[derive(Clone, Copy)]
pub(crate) struct ObjectMeta {
    /// 块起始（含 pad + header）。
    pub obj: usize,
    /// payload 起始（引用地址）。
    pub addr: usize,
    /// 块总大小（obj..obj+size；free-list 复用）。
    pub size: usize,
    pub id: u64,
}

/// 空闲块（地址升序；first-fit）。
#[derive(Clone, Copy)]
pub(crate) struct FreeBlock {
    pub addr: usize,
    pub size: usize,
    /// 下次分配时的 generation（free 时旧 gen + 1，H-4）。
    pub gen: u64,
}

pub(crate) struct NestInner {
    pub base: *mut u8,
    pub cap: usize,
    pub bump: usize,
    pub free_list: Vec<FreeBlock>,
    /// 存活户籍表（保序，M1；sweep 移除不可达条目 = 存活表权威，H-5）。
    pub objects: Vec<ObjectMeta>,
    /// payload 起始 → objects 索引（候选校验 O(1)，M-3 简化版）。
    pub addr_index: HashMap<usize, u32>,
    /// 稳定 id → objects 索引（MD-1）。
    pub id_index: HashMap<u64, u32>,
    /// Root Set（scope 内 GC + with() 临时 pin）。
    pub roots: HashSet<u64>,
    /// 外部 pin（`gn_root_register` / import / with() 临时 pin），独立于 scope 生命周期。
    /// 外部 pin（root 登记 / import / with 临时 pin），**引用计数**（HR-2/HI-C：
    /// 各自 +1、对应 -1，归零才删——with/import/root_register 互不抹除）。
    pub pins: HashMap<u64, usize>,
    /// 对象级借用标志（HR-1/HD-2）：id → 活跃借用（0=无，1=读，2=写独占）。
    pub borrows: HashMap<u64, u8>,
    /// 分代记录集（P4）：被写过（with_mut 出口）的 old 对象 id——
    /// minor 收集时展开这些对象找 young 引用（Lua 5.4 写屏障的保守等价物：
    /// Rust 侧 with_mut 是唯一可拦的写入口；C 侧裸写约束见 PDR）。
    pub dirty: HashSet<u64>,
    /// 上次 collect 的 mark 统计（误标观测，leak_report）。
    pub last_stats: crate::scan::MarkStats,
    pub next_id: u64,
    pub destroyed: bool,
}

/// GOOSE 容器（巢）。外部持有并驱动 `collect()` / `destroy()`。
pub struct Nest {
    nest_id: u64,
    inner: RefCell<NestInner>,
}

impl Nest {
    /// 建巢（默认 8MB 堆）。
    pub fn new(name: &str) -> Self {
        Self::with_capacity(name, DEFAULT_CAP)
    }

    /// 建巢，指定堆容量（字节；固定，不可增长——堆不可移动）。
    pub fn with_capacity(name: &str, cap: usize) -> Self {
        Self::try_with_capacity(name, cap).expect("GOOSE: 专用堆分配失败")
    }

    /// 建巢（不 panic 版本：堆分配失败返回 None，供 C FFI 用）。
    pub(crate) fn try_with_capacity(name: &str, cap: usize) -> Option<Nest> {
        let _ = name; // MVP 不存储，P1 入诊断结构
        let base = unsafe { ffi::alloc_pages(cap) };
        if base.is_null() {
            return None;
        }
        Some(Nest {
            nest_id: Self::next_nest_id(),
            inner: RefCell::new(NestInner {
                base,
                cap,
                bump: 0,
                free_list: Vec::new(),
                objects: Vec::new(),
                addr_index: HashMap::new(),
                id_index: HashMap::new(),
                roots: HashSet::new(),
                pins: HashMap::new(),
                borrows: HashMap::new(),
                dirty: HashSet::new(),
                last_stats: crate::scan::MarkStats::default(),
                next_id: 1, // id 从 1 开始：0 保留为 C 侧失败哨兵
                destroyed: false,
            }),
        })
    }

    /// 对象级借用开始（HR-1/HD-2：同一对象禁止并发写或 写+读）。
    pub(crate) fn begin_borrow(&self, id: u64, write: bool) {
        let mut b = self.inner.borrow_mut();
        let e = b.borrows.entry(id).or_insert(0);
        if write {
            assert!(*e == 0, "GOOSE: 同一对象并发写访问（对象级借用，HR-1）");
            *e = 2;
        } else {
            assert!(*e != 2, "GOOSE: 同一对象并发读写访问（对象级借用，HR-1）");
            *e += 1;
        }
    }

    /// 对象级借用结束（panic 路径也保证调用）。归零即删（L-1：borrows 不累积）。
    pub(crate) fn end_borrow(&self, id: u64, write: bool) {
        let mut b = self.inner.borrow_mut();
        let e = b.borrows.entry(id).or_insert(0);
        if write {
            *e = 0;
        } else {
            *e = e.saturating_sub(1);
        }
        if *e == 0 {
            b.borrows.remove(&id); // L-1：归零即删，防元数据单调增长
        }
    }

    /// 最大连续可用（free-list 最大块 vs bump 剩余；P6-B2：碎片化时预检
    /// 必须比对连续块——available() 总量会让碎片堆预检通过但实际分配失败）。
    pub(crate) fn max_contiguous(&self) -> usize {
        let b = self.inner.borrow();
        let free_max = b.free_list.iter().map(|f| f.size).max().unwrap_or(0);
        let bump_left = b.cap.saturating_sub(b.bump);
        free_max.max(bump_left)
    }

    /// 在岛内分配字符串缓冲（零填充 + 拷贝）。
    ///
    /// 契约（构建期专用）：返回的裸指针指向未注册户籍表的字节块——`collect` 永不回收
    /// （不可被 Handle 管理），`destroy` 才释放；调用方须保证在 Nest 存活期内使用，
    /// 且不将指针用于保活对象（与 `GC::as_ptr` 同约束）。示例（模板引擎）用它存字符串字面量。
    pub fn alloc_raw_str(&self, s: &str) -> *mut u8 {
        let bytes = s.as_bytes();
        let (_obj, payload, _total, _gen) = self.alloc_block(1, bytes.len(), None, None);
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), payload as *mut u8, bytes.len());
        }
        payload as *mut u8
    }

    /// 从裸指针导出 Handle（示例/FFI 用；`addr` 必须指向存活对象 payload）。
    pub fn export_raw<T>(&self, addr: usize) -> Option<Handle<T>> {
        let (_id, gen) = self.resolve_addr(addr)?;
        Some(Handle {
            nest_id: self.nest_id,
            addr,
            generation: gen,
            _marker: std::marker::PhantomData,
        })
    }

    /// P4：with_mut 出口把 old 对象记入 dirty 记录集（minor 展开找 young 引用）。
    /// young 对象无需记录（minor 总是展开 young）；无分代使用时不产生开销。
    pub(crate) fn mark_dirty(&self, id: u64, addr: usize) {
        let mut b = self.inner.borrow_mut();
        if !b.dirty.contains(&id) {
            let hdr = unsafe { &*header_of(addr as *const u8) };
            if hdr.age >= crate::header::Header::AGE_OLD {
                b.dirty.insert(id);
            }
        }
    }

    /// P5：生命周期委托——Handle → `H<'a, T>`（self-contained monad 化操作）。
    /// 委托期持有 `&'a Nest`：`collect_minor` 兼容，`collect(&mut self)` 被借用检查冻结。
    pub fn delegate<T>(&self, h: &Handle<T>) -> crate::handle::H<'_, T> {
        crate::handle::H::new(self, *h)
    }

    /// P4：持续 pin（对应 C 侧 `gn_root_register`/import）。Handle 是弱引用，
    /// pin 使对象进入 pins 集（引用计数），跨 collect 存活。返回守卫，drop 时解除。
    ///
    /// 用途：Rust 侧长生命周期引用（old 骨架、跨请求缓存）。
    /// # Safety
    /// 调用方必须保证 `PinGuard` 的 drop 先于 `Nest` 结构体的 drop
    /// （守卫持 `*const Nest`，Nest 先 drop 后解引用 = UB）。
    /// `destroy()` 是安全的（守卫以 is_alive 防御）；违反的是「Nest 结构体先于守卫 drop」。
    pub unsafe fn pin<T>(&self, h: &Handle<T>) -> PinGuard<T> {
        match self.resolve_addr(h.addr) {
            Some((id, _gen)) => {
                *self.inner.borrow_mut().pins.entry(id).or_insert(0) += 1; // 引用计数 +1（HR-2）
                PinGuard {
                    nest: self as *const Nest,
                    id,
                    addr: h.addr,
                    _marker: std::marker::PhantomData,
                }
            }
            // 失效 Handle（已回收/地址复用）：no-op 守卫（与 Handle 弱引用语义一致，
            // 生产请求循环中 pin 可能遇到已回收目标——不应 panic）。
            None => PinGuard {
                nest: std::ptr::null(),
                id: 0,
                addr: h.addr,
                _marker: std::marker::PhantomData,
            },
        }
    }

    /// P4：对象分代年龄内省（测试/诊断）。`None` = 地址无存活对象。
    pub fn object_age(&self, addr: usize) -> Option<u8> {
        let b = self.inner.borrow();
        if !b.addr_index.contains_key(&addr) {
            return None;
        }
        let hdr = unsafe { &*header_of(addr as *const u8) };
        hdr.is_valid().then_some(hdr.age)
    }

    /// P4：分代 minor 收集——只回收不可达 young（age < old），old 不动。
    /// old→young 引用经记录集（with_mut 出口）保活。
    /// 无 young 时等效 no-op。长命堆工作流：每帧 `collect_minor()` + 周期 `collect()`（major）。
    pub fn collect_minor(&self) {
        let mut inner = self.inner.borrow_mut();
        crate::scan::collect_minor(&mut inner);
    }

    /// Nest 是否存活（未 destroy）。C 侧 destroy 后操作守卫（MD-2）。
    pub(crate) fn is_alive(&self) -> bool {
        !self.inner.borrow().destroyed
    }

    /// Nest 唯一标识（Handle 跨巢校验，HR-3）。
    pub fn id(&self) -> u64 {
        self.nest_id
    }

    fn next_nest_id() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// 进入真空层（D1/嵌套：`&self` 共享借用；scope 内 collect 仍被 `&mut self` 拦截）。
    pub fn enter(&self) -> crate::ScopeGuard<'_> {
        crate::ScopeGuard::new(self)
    }

    // ---- 分配 ----

    /// 整值路径（CR-2 记录：`ptr::write` 拷贝源值未初始化 padding。
    /// 推荐用 [`Self::alloc_with`] 逐字段初始化）。
    pub fn alloc<T>(&self, val: T) -> GC<'_, T> {
        let drop_fn = Self::drop_fn_of::<T>();
        let (obj, payload, total, gen) = self.alloc_block(
            std::mem::align_of::<T>(),
            std::mem::size_of::<T>(),
            drop_fn,
            None,
        );
        unsafe { std::ptr::write(payload as *mut T, val) };
        self.register(obj, payload, total, gen, payload as *mut T)
    }

    /// 逐字段初始化路径（CR-2 修复，推荐）：
    /// 块已零填充（padding 确定，扫描读取合法），闭包内**必须初始化 T 的所有字段**。
    pub fn alloc_with<T, F>(&self, f: F) -> GC<'_, T>
    where
        F: FnOnce(&mut MaybeUninit<T>),
    {
        let drop_fn = Self::drop_fn_of::<T>();
        let (obj, payload, total, gen) = self.alloc_block(
            std::mem::align_of::<T>(),
            std::mem::size_of::<T>(),
            drop_fn,
            None,
        );
        let slot = unsafe { &mut *(payload as *mut MaybeUninit<T>) };
        f(slot);
        self.register(obj, payload, total, gen, payload as *mut T)
    }

    /// 混合精确路径（P2）：分配并注册 trace_fn——mark 对 `T: Trace` 走精确字段遍历。
    /// 整值路径（CR-2：仅适用 POD/全字段初始化类型）。
    pub fn alloc_traced<T: Trace>(&self, val: T) -> GC<'_, T> {
        let drop_fn = Self::drop_fn_of::<T>();
        let trace_fn: Option<TraceFn> =
            Some(|p: *mut u8, v: &mut GcVisitor<'_>| unsafe { (&*(p as *const T)).trace(v) });
        let (obj, payload, total, gen) = self.alloc_block(
            std::mem::align_of::<T>(),
            std::mem::size_of::<T>(),
            drop_fn,
            trace_fn,
        );
        unsafe { std::ptr::write(payload as *mut T, val) };
        self.register(obj, payload, total, gen, payload as *mut T)
    }

    fn drop_fn_of<T>() -> Option<DropKind> {
        if std::mem::needs_drop::<T>() {
            Some(DropKind::Rust(|p: *mut u8| unsafe {
                std::ptr::drop_in_place(p as *mut T)
            }))
        } else {
            None
        }
    }

    /// 分配一块：free-list first-fit 优先，否则 bump。
    /// 返回 (块起始, payload 起始, 块总大小, generation)，均为**绝对地址**。
    /// 布局：[pad][Header(40)][payload]，header 紧邻 payload（header_of(payload)=payload-40 恒成立）。
    fn alloc_block(
        &self,
        t_align: usize,
        payload_size: usize,
        drop_fn: Option<DropKind>,
        trace_fn: Option<TraceFn>,
    ) -> (usize, usize, usize, u64) {
        let align = t_align.max(16);
        // CR-A 修复：pad 必须使 payload ≡ 0 (mod 16)——扫描器 16 对齐过滤是硬前提。
        let header_off = (align - (Header::SIZE % align)) % align;
        let total = header_off
            .checked_add(Header::SIZE)
            .and_then(|v| v.checked_add(payload_size))
            .expect("GOOSE: 分配尺寸溢出（HR-1）");
        // 块大小上取整 16 对齐（ME-A：相邻 freed 块无缝合并）
        let total = (total + 15) & !15;
        let base = {
            let r = self.inner.borrow();
            r.base as usize
        };

        let mut inner = self.inner.borrow_mut();
        assert!(!inner.destroyed, "GOOSE: Nest 已销毁");
        // MD-4：payload 上限（hdr.size 为 u32；超过拒绝）
        assert!(
            payload_size < u32::MAX as usize,
            "GOOSE: 单对象超过 u32::MAX 字节（MD-4）"
        );
        assert!(
            total <= inner.cap,
            "GOOSE: 单对象超堆容量（cap={}），请用 Nest::with_capacity 调大",
            inner.cap
        );
        // 1) free-list first-fit（块内偏移均为绝对地址）
        let mut hit: Option<(usize, usize, u64, usize)> = None; // (obj, blk_end, gen, idx)
        let mut hit_i = usize::MAX;
        for i in 0..inner.free_list.len() {
            let blk = inner.free_list[i];
            let obj = (blk.addr + align - 1) & !(align - 1);
            if obj + total <= blk.addr + blk.size {
                hit = Some((obj, blk.addr + blk.size, blk.gen, i));
                hit_i = i;
                break;
            }
        }
        if let Some((obj, blk_end, gen, _i)) = hit {
            inner.free_list.swap_remove(hit_i);
            // 剩余块（≥16 且 16 对齐）
            let rem_start = (obj + total + 15) & !15;
            if rem_start < blk_end {
                inner.free_list.push(FreeBlock {
                    addr: rem_start,
                    size: blk_end - rem_start,
                    gen, // 沿袭（保守偏高，安全）
                });
                inner.free_list.sort_by_key(|b| b.addr);
            }
            let payload = obj + header_off + Header::SIZE;
            Self::init_block(
                &mut inner,
                obj,
                header_off,
                total,
                payload_size,
                gen,
                drop_fn,
                trace_fn,
            );
            return (obj, payload, total, gen);
        }

        // 2) bump（obj 为相对偏移，转绝对地址）
        let obj_off = (inner.bump + align - 1) & !(align - 1);
        assert!(
            obj_off
                .checked_add(total)
                .is_some_and(|end| end <= inner.cap),
            "GOOSE: 堆容量耗尽（cap={}），请用 Nest::with_capacity 调大",
            inner.cap
        );
        inner.bump = obj_off + total;
        let obj = base + obj_off;
        let payload = obj + header_off + Header::SIZE;
        Self::init_block(
            &mut inner,
            obj,
            header_off,
            total,
            payload_size,
            0,
            drop_fn,
            trace_fn,
        );
        (obj, payload, total, 0)
    }

    #[allow(clippy::too_many_arguments)]
    fn init_block(
        _inner: &mut NestInner,
        obj: usize,        // 块起始（绝对地址）
        header_off: usize, // obj → header 的偏移（pad）
        total: usize,      // 块总大小
        payload_size: usize,
        gen: u64,
        drop_fn: Option<DropKind>,
        trace_fn: Option<TraceFn>,
    ) {
        // C1：整块零填充（obj..obj+total，含 pad；free-list 复用块同样先清）
        unsafe { std::ptr::write_bytes(obj as *mut u8, 0, total) };
        let mut hdr = Header::new(payload_size);
        hdr.generation = gen;
        hdr.drop_fn = drop_fn;
        hdr.trace_fn = trace_fn;
        // header 写在 obj+header_off，紧邻 payload（header_of(payload)=payload-Header::SIZE 恒成立）
        unsafe { std::ptr::write((obj + header_off) as *mut Header, hdr) };
    }

    fn register<T>(
        &self,
        obj: usize,
        payload: usize,
        total: usize,
        gen: u64,
        ptr: *mut T,
    ) -> GC<'_, T> {
        let mut inner = self.inner.borrow_mut();
        let id = inner.next_id;
        inner.next_id += 1;
        // MD-4：对象数上限（u32 索引）
        assert!(
            inner.objects.len() < u32::MAX as usize,
            "GOOSE: 对象数超过 u32::MAX（MD-4）"
        );
        let idx = inner.objects.len() as u32;
        inner.objects.push(ObjectMeta {
            obj,
            addr: payload,
            size: total,
            id,
        });
        inner.addr_index.insert(payload, idx);
        inner.id_index.insert(id, idx);
        inner.roots.insert(id);
        GC::from_parts(self, id, payload, gen, std::ptr::NonNull::new(ptr).unwrap())
    }

    // ---- 外部驱动 ----

    /// 外部驱动回收（`&mut self`：scope 内/闭包内调用被借用检查拦截，HR-2）。
    pub fn collect(&mut self) {
        let mut inner = self.inner.borrow_mut();
        if inner.destroyed {
            return;
        }
        scan::collect(&mut inner);
    }

    /// 外部驱动拆巢。**幂等**（CR-1）：恰好执行一次，重复调用 no-op；
    /// `Drop` 仅当未销毁时执行。
    pub fn destroy(&mut self) {
        let mut inner = self.inner.borrow_mut();
        if inner.destroyed {
            return;
        }
        inner.destroyed = true;
        scan::destroy_all(&mut inner);
        // 释放 mmap 区域
        unsafe { ffi::free_pages(inner.base, inner.cap) };
        inner.base = std::ptr::null_mut();
    }

    /// 从 Handle 进入巢内（D2 弱引用：collect 后可能返回 None）。
    /// 期间对象临时 pin（引用计数）；闭包 panic 也保证 unpin（MD-3）。
    /// 三段式：校验/登记后释放内部借用 → 闭包内可再入其他 with/alloc（HI-A）。
    pub fn with<T, F, R>(&self, handle: &Handle<T>, f: F) -> Option<R>
    where
        F: FnOnce(&GC<'_, T>) -> R,
    {
        let (id, addr, generation) = {
            let mut inner = self.inner.borrow_mut();
            if inner.destroyed || handle.nest_id != self.nest_id {
                return None;
            }
            // (a) 存活表命中 + magic 校验（H-5）
            let idx = *inner.addr_index.get(&handle.addr)?;
            let meta = inner.objects[idx as usize];
            let hdr = unsafe { &*header_of(handle.addr as *const u8) };
            if !hdr.is_valid() {
                return None;
            }
            // (b) generation 匹配（H-4）
            if hdr.generation != handle.generation {
                return None;
            }
            *inner.pins.entry(meta.id).or_insert(0) += 1;
            (meta.id, meta.addr, handle.generation)
        }; // 借用在此释放（HI-A：闭包内可再入）

        let gc = GC::from_parts(
            self,
            id,
            addr,
            generation,
            std::ptr::NonNull::new(addr as *mut T).unwrap(),
        );
        // catch_unwind 保证 panic 路径也 unpin（MD-3）
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&gc)));
        self.unpin_id(id);
        match r {
            Ok(v) => Some(v),
            Err(p) => std::panic::resume_unwind(p),
        }
    }

    /// 从 Handle 只读访问对象。
    pub fn get<T, F, R>(&self, handle: &Handle<T>, f: F) -> Option<R>
    where
        F: FnOnce(&T) -> R,
    {
        self.with(handle, |gc| gc.with(f))
    }

    /// 注销一批 Root（scope guard drop 时调用）。
    pub(crate) fn unregister_roots(&self, ids: &[u64]) {
        let mut inner = self.inner.borrow_mut();
        for id in ids {
            inner.roots.remove(id);
        }
    }

    // ---- C FFI 原始路径（无泛型；由 c_api 层包装为 gn_ API）----

    /// 原始分配：不要求 T 类型，返回 (payload 绝对地址, id, generation)，并注册为 Root。
    pub(crate) fn alloc_raw(
        &self,
        payload_size: usize,
        t_align: usize,
        drop_fn: Option<DropKind>,
    ) -> (usize, u64, u64) {
        let (obj, payload, _total, gen) = self.alloc_block(t_align, payload_size, drop_fn, None);
        let mut inner = self.inner.borrow_mut();
        let id = inner.next_id;
        inner.next_id += 1;
        let idx = inner.objects.len() as u32;
        inner.objects.push(ObjectMeta {
            obj,
            addr: payload,
            size: _total,
            id,
        });
        inner.addr_index.insert(payload, idx);
        inner.id_index.insert(id, idx);
        inner.roots.insert(id);
        (payload, id, gen)
    }

    /// 从 (addr, generation) 解析存活对象（C 侧 import 校验）；成功返回 id。
    pub(crate) fn resolve_raw(&self, addr: usize, generation: u64) -> Option<u64> {
        self.resolve_addr(addr)
            .filter(|&(_, gen)| gen == generation)
            .map(|(id, _)| id)
    }

    /// 从地址解析存活对象（export/root_register 用）：返回 (id, generation)。
    /// 先存活表命中再读头（LW-3：非法指针不读头）。
    pub(crate) fn resolve_addr(&self, addr: usize) -> Option<(u64, u64)> {
        let inner = self.inner.borrow();
        if inner.destroyed {
            return None;
        }
        let idx = *inner.addr_index.get(&addr)?;
        let meta = inner.objects[idx as usize];
        let hdr = unsafe { &*header_of(addr as *const u8) };
        if !hdr.is_valid() {
            return None;
        }
        Some((meta.id, hdr.generation))
    }

    /// 按 id pin（C 侧 root 登记 / import / with 临时 pin），引用计数（HR-2）。
    pub(crate) fn pin_id(&self, id: u64) {
        *self.inner.borrow_mut().pins.entry(id).or_insert(0) += 1;
    }

    /// 按 id unpin（引用计数递减，归零才移除）。
    pub(crate) fn unpin_id(&self, id: u64) {
        let mut inner = self.inner.borrow_mut();
        if let Some(c) = inner.pins.get_mut(&id) {
            *c -= 1;
            if *c == 0 {
                inner.pins.remove(&id);
            }
        }
    }

    /// 从 GC 移除其 root（`GC::drop` 调用；scope 内直接 alloc 后 drop 的场景，HI-B）。
    pub(crate) fn drop_root_id(&self, id: u64) {
        // try_borrow_mut：对象在 sweep/destroy 期间被 drop_in_place 时（内嵌 GC 字段），
        // collect/destroy 正持有 RefMut——对象已不可达，root 移除无意义，安全跳过（HI-B）。
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.roots.remove(&id);
        }
    }

    /// Rust 侧外部 Root（H2）：`let r = unsafe { nest.root(&gc) };` —— guard drop 时自动 unpin。
    /// 不借用 Nest（与 Handle 同级），可在 scope 外跨 collect 保活。
    ///
    /// # Safety
    /// 约束：`r` 存活期间 Nest 必须存活（drop 顺序：先 r 后 nest）。
    /// 违反（先 drop Nest 再 drop Root）→ `Root::drop` 解引用已释放内存 = UB（F-C）。
    /// destroy 后 drop Root 安全（pins 已清，unpin no-op）。
    pub unsafe fn root<T>(&self, gc: &GC<'_, T>) -> Root {
        self.pin_id(gc.id);
        Root::new(self, gc.id)
    }

    /// 存活对象数（诊断/测试）。
    pub fn live_count(&self) -> usize {
        self.inner.borrow().objects.len()
    }

    /// 上次 collect 的 mark 统计（误标观测，PDR §8.2 leak_report）。
    /// `magic_rejected` = 命中存活表但 magic 失败的候选字——保守扫描的误标面。
    pub fn leak_report(&self) -> crate::scan::MarkStats {
        self.inner.borrow().last_stats
    }

    /// 堆占用（bump 高水位 + 已分配块）。
    pub fn heap_usage(&self) -> usize {
        self.inner.borrow().bump
    }
}

impl Drop for Nest {
    fn drop(&mut self) {
        // M4/CR-1：Drop = destroy（幂等检查）
        self.destroy();
    }
}

/// 外部 Root guard（H2 Rust 侧）：drop 时自动 unpin。
/// 持 `*const Nest`（不借用，与 Handle 同级）：允许 Nest 被 `&mut` collect；
/// 约束：`Root` 存活期间 Nest 必须存活（drop 顺序：先 Root 后 Nest）。
pub struct Root {
    nest: *const Nest,
    id: u64,
}

impl Root {
    pub(crate) fn new(nest: &Nest, id: u64) -> Self {
        Root {
            nest: nest as *const Nest,
            id,
        }
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        if !self.nest.is_null() {
            // F-C 防御：Nest 存活时执行 unpin（destroy 后 pins 已清，unpin no-op）；
            // 若 Nest 结构体已 drop（违反 unsafe 契约）则此处悬垂——由调用方保证顺序。
            let n = unsafe { &*self.nest };
            if n.is_alive() {
                n.unpin_id(self.id);
            }
        }
    }
}

/// P4：持续 pin 守卫（`Nest::pin` 返回）。drop 时解除 pin（引用计数 -1，归零删除）。
/// 持有 raw 指针而非 `&'a Nest`——允许 pin 与 `collect(&mut self)` 共存
/// （分代工作流：old 骨架 pin + 每帧 collect_minor）。drop 时以 is_alive 防御（同 Root）。
pub struct PinGuard<T> {
    nest: *const Nest,
    id: u64,
    addr: usize,
    _marker: std::marker::PhantomData<fn() -> T>,
}

impl<T> Drop for PinGuard<T> {
    fn drop(&mut self) {
        if self.nest.is_null() {
            return;
        }
        let n = unsafe { &*self.nest };
        if n.is_alive() {
            let mut b = n.inner.borrow_mut();
            if let Some(cnt) = b.pins.get_mut(&self.id) {
                *cnt -= 1;
                if *cnt == 0 {
                    b.pins.remove(&self.id);
                }
            }
        }
    }
}

impl<T> PinGuard<T> {
    /// 被 pin 对象的 payload 地址（诊断/测试）。
    pub fn addr(&self) -> usize {
        self.addr
    }
}
