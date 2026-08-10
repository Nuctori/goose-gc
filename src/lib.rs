//! GOOSE — Go-like Operation Over Scope Edges.
//!
//! 保守式、区域化、零侵入的 GC Island（PDR v0.3）。
//!
//! 核心哲学：**分配即户口，扫描即正义**。
//! - 类型定义完全普通（零 derive、零 GC 字段标记）
//! - `nest_scope!` 是唯一边界，巢内只谈字面语义
//! - `collect()` / `destroy()` 由外部驱动
//!
//! 设计文档见 `GOOSE-PDR.md`（v0.3，含 §10 交叉审计记录）。

pub mod c_api;
mod ffi;
mod gc;
mod handle;
mod header;
mod nest;
mod scan;
mod scope;
pub mod trace;

pub use crate::c_api::{
    gn_alloc, gn_alloc_dtor, gn_export, gn_handle_t, gn_import, gn_nest_collect, gn_nest_destroy,
    gn_nest_live_count, gn_nest_new, gn_nest_t, gn_nest_usage, gn_root_register,
    gn_root_unregister, gn_scope_enter, gn_scope_exit, gn_scope_t,
};
pub use crate::gc::GC;
pub use crate::handle::{Handle, H};
pub use crate::nest::{Nest, Root};
pub use crate::scan::MarkStats;
pub use crate::scope::ScopeGuard;
pub use crate::trace::{GcVisitor, Trace};
pub use goose_derive::Trace; // derive 宏（macro namespace，与 trait 同名共存）
