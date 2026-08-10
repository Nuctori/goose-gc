//! AST 节点：**精确路径**（P2）——`#[derive(Trace)]` + `GC<'a, Node<'a>>` 字段。
//! 子节点引用是 GC（自包含 nest，`with` 安全解引用）——渲染/求值全程**零 unsafe**
//! （唯一 unsafe 点：岛内字符串缓冲读取 `str_of`，集中一处）。
//!
//! 兄弟链表用 `children: Vec<GC>`（GC 非 Copy——链表 next 无法双持；Vec 天然有序）。

use goose::Trace;
use goose::GC;

// 模板节点 tag
pub const T_TEXT: i32 = 0; // 文本（s）
pub const T_VAR: i32 = 1; // 变量输出（a = 表达式根）
pub const T_IF: i32 = 2; // 条件（a = 条件表达式, children = body, c = else body 首节点）
pub const T_FOR: i32 = 3; // 循环（s = 变量名, children = body, b = 可迭代表达式, c = empty body 首节点）
pub const T_BLOCK: i32 = 4; // 块定义（s = 块名, children = body）
pub const T_EXTENDS: i32 = 5; // 继承（s = 父模板名）
pub const T_INCLUDE: i32 = 6; // 包含（s = 模板名）
pub const T_COMMENT: i32 = 7;
pub const T_SET: i32 = 8; // set 变量（s = 名, a = 值表达式 或 children = body）
pub const T_WITH: i32 = 9; // with 作用域（children = 变量对节点链表, a = body）
pub const T_SPACELESS: i32 = 10; // 去空白（children = body）
pub const T_VERBATIM: i32 = 11; // 原样输出（s = 内容）
pub const T_FILTER_BLOCK: i32 = 12; // {% filter upper %}（s = 过滤器名, children = body）
pub const T_FIRSTOF: i32 = 13; // 首个 truthy（children = 候选表达式）
pub const T_CYCLE: i32 = 14; // 循环值（children = 候选）
pub const T_NOW: i32 = 15; // 当前时间（简化固定）
pub const T_IFCHANGED: i32 = 16; // 值变化才输出（a = 表达式, children = body）
pub const T_AUTOESCAPE: i32 = 17; // 转义开关（op, children = body）
pub const T_MACRO: i32 = 18; // 宏定义（s = 名, children = body, b = 参数名链表首节点）
pub const T_MACRO_CALL: i32 = 19; // 宏调用（s = 宏名, children = 实参表达式）
pub const T_CSRF: i32 = 20; // csrf_token（no-op）
pub const T_WITHRATIO: i32 = 22; // widthratio（a=分子, b=分母, c=宽度）
pub const T_WITH_PAIR: i32 = 21; // with 变量对（s = 名, a = 值表达式）

// 表达式 tag
pub const E_INT: i32 = 100;
pub const E_FLOAT: i32 = 101;
pub const E_STR: i32 = 102;
pub const E_BOOL: i32 = 103;
pub const E_IDENT: i32 = 104;
pub const E_ATTR: i32 = 105; // a.b（a = 左, s = 字段）
pub const E_INDEX: i32 = 106; // a[b]（a = 左, b = 索引）
pub const E_BIN: i32 = 107; // a op b
pub const E_UNARY: i32 = 108; // -a / not a（a = 操作数）
pub const E_FILTER: i32 = 109; // a|name[:arg]（a = 值, s = 过滤器名, b = 参数）
pub const E_LIST: i32 = 110; // [a, b, c]（children = 元素）

// 二元操作符
pub const OP_ADD: i32 = 0;
pub const OP_SUB: i32 = 1;
pub const OP_MUL: i32 = 2;
pub const OP_DIV: i32 = 3;
pub const OP_MOD: i32 = 4;
pub const OP_EQ: i32 = 5;
pub const OP_NE: i32 = 6;
pub const OP_LT: i32 = 7;
pub const OP_LE: i32 = 8;
pub const OP_GT: i32 = 9;
pub const OP_GE: i32 = 10;
pub const OP_AND: i32 = 11;
pub const OP_OR: i32 = 12;
pub const OP_NEG: i32 = 20;
pub const OP_NOT: i32 = 21;

/// 节点（精确路径）：子节点为 `GC<'a, Node<'a>>`——`with` 安全解引用，编译期验证存活。
/// `s` 为岛内字符串缓冲地址（usize——避免 derive 的 *mut 分支；str_of 集中读取）。
#[derive(Trace)]
pub struct Node<'a> {
    pub tag: i32,
    pub op: i32,
    pub i: i64,
    pub f: f64,
    pub s: usize,
    pub s_len: u32,
    pub a: Option<GC<'a, Node<'a>>>,
    pub b: Option<GC<'a, Node<'a>>>,
    pub c: Option<GC<'a, Node<'a>>>,
    /// 顺序子节点（模板 body / 列表元素 / 实参等）。
    pub children: Vec<GC<'a, Node<'a>>>,
}

impl<'a> Node<'a> {
    /// 读取岛内字符串缓冲（s 指向 alloc_raw_str 分配的缓冲，对象存活期有效）。
    pub fn str_of(&self) -> String {
        if self.s == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(unsafe {
                std::slice::from_raw_parts(self.s as *const u8, self.s_len as usize)
            })
            .into_owned()
        }
    }

    /// 顺序遍历子节点（安全：GC::with 嵌套闭包；`f` 收到 `&Node<'a>`——HRTB 瞬时引用）。
    pub fn for_each<R>(&self, mut f: impl FnMut(&Node<'a>) -> R) {
        for child in &self.children {
            child.with(|c| f(c));
        }
    }
}
