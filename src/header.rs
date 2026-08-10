//! 对象头：元数据唯一载体（PDR §5.2，M5 闭环）。
//! 户籍表只存定位索引，size/mark/generation/drop_fn 全部随对象走。

/// "GOOSE" ASCII 前缀 + 版本字节。高位值避开用户空间低地址区，
/// 且与堆内任意 payload 起始地址撞车的概率可忽略（误标验证）。
pub const MAGIC: u64 = 0x474F_4F53_4500_0001; // "GOOSE\x00\x00\x01"

/// 对象析构函数（sweep/destroy 时调用，释放对象持有的全局堆资源）。
/// Rust 侧为 `drop_in_place`；C 侧为 `gn_alloc_dtor` 注册的 extern "C" dtor。
#[derive(Clone, Copy)]
pub enum DropKind {
    Rust(unsafe fn(*mut u8)),
    C(unsafe extern "C" fn(*mut u8)),
}

/// 对象 trace 函数（混合精确路径：存在则精确遍历字段，否则保守扫描）。
pub type TraceFn = unsafe fn(*mut u8, &mut crate::trace::GcVisitor<'_>);

/// 对象头（`#[repr(C)]`，64 位目标；32 位目标由常量偏移处理，P1）。
///
/// 布局：magic(8) | drop_fn Option<DropKind>(16，无 niche) | size(4) | mark(1) | age(1) | type_tag(4) | generation(8) | trace_fn(8) = 64B
/// 所有代码经 `Header::SIZE` 常量访问，不硬编码字节数。
#[repr(C)]
pub struct Header {
    pub magic: u64,
    pub drop_fn: Option<DropKind>,
    pub size: u32,
    pub mark: u8,
    /// 分代年龄（P4）：0=young0（新分配）、1=young1（存活过一轮 minor）、2=old。
    pub age: u8,
    pub type_tag: u32,
    pub generation: u64,
    pub trace_fn: Option<TraceFn>,
}

impl Header {
    pub const SIZE: usize = std::mem::size_of::<Header>();

    /// 分代常量（与 PDR/测试一致）。
    pub const AGE_YOUNG0: u8 = 0;
    pub const AGE_YOUNG1: u8 = 1;
    pub const AGE_OLD: u8 = 2;

    pub fn new(size: usize) -> Self {
        Header {
            magic: MAGIC,
            drop_fn: None,
            size: size as u32,
            mark: 0,
            age: Header::AGE_YOUNG0,
            type_tag: 0,
            generation: 0,
            trace_fn: None,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.magic == MAGIC
    }
}

/// 从 payload 起始地址反推对象头指针（payload 前紧邻 Header::SIZE 字节）。
///
/// # Safety
/// `payload` 必须指向本库分配、尚未释放的对象 payload 起始。
#[inline]
pub unsafe fn header_of(payload: *const u8) -> *const Header {
    (payload as usize - Header::SIZE) as *const Header
}

/// 从 payload 起始地址反推对象头可变指针。
///
/// # Safety
/// 同 [`header_of`]，且调用方保证独占可变访问。
#[inline]
pub unsafe fn header_of_mut(payload: *mut u8) -> *mut Header {
    (payload as usize - Header::SIZE) as *mut Header
}
