/*
 * goose.h — GOOSE C FFI (PDR v0.3, §6.2 + D3)
 *
 * GOOSE: Go-like Operation Over Scope Edges — 保守式、区域化、零侵入 GC Island。
 *
 * 生命周期契约：
 *  - scope 内 gn_alloc 的对象在 scope 存活期间是 Root，gn_scope_exit 注销
 *  - gn_handle_t 是弱引用（D2）：gn_nest_collect 后可能失效，gn_import 返回 NULL
 *  - gn_alloc_dtor 的 dtor 在 sweep/destroy 时以 payload 指针调用；
 *    dtor 内不得访问其他巢内对象、不得调用 gn_ 任何函数
 *  - gn_scope_exit 调用一次，调用后 scope 失效
 *  - gn_nest_destroy 调用一次：释放堆、全部句柄与 scope 失效；
 *    destroy 后：已存在的 scope 的 alloc/import/exit 安全返回 NULL/no-op；
 *    **不得再调用**以 nest 指针为参数的 API（collect/live_count/usage/scope_enter/root_register/root_unregister）
 *  - **Nest/scope 非线程安全**：单 Nest 限单线程（多线程各自独立 Nest）
 *  - 巢内指针必须以 16 字节对齐偏移存储（保守扫描要求）
 *  - gn_alloc 的 payload 对齐上限 16 字节（对齐 >16 的 C 类型需自行填充）
 *  - gn_nest_new 的 name 必须为 NUL 终止（可传 NULL）
 *
 * 错误约定：gn_alloc/gn_alloc_dtor/gn_import/gn_nest_new 失败返回 NULL；
 *           gn_root_register 失败返回 0；堆满/超限同样返回 NULL（不 abort）；
 *           其余 void 函数在非法状态为 no-op。
 */
#ifndef GOOSE_H
#define GOOSE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ---- 不透明句柄 ---- */
typedef struct gn_nest_t gn_nest_t;
typedef struct gn_scope_t gn_scope_t;

/* 跨边界弱引用 (addr, generation) */
typedef struct gn_handle_t {
    uint64_t addr;
    uint64_t generation;
} gn_handle_t;

/* ---- Nest 生命周期（外部驱动） ---- */
gn_nest_t *gn_nest_new(const char *name, size_t cap); /* cap=0 用默认 8MB */
void       gn_nest_destroy(gn_nest_t *nest);          /* 语义 = free，调用一次 */
void       gn_nest_collect(gn_nest_t *nest);          /* 外部驱动回收 */
size_t     gn_nest_live_count(const gn_nest_t *nest); /* 诊断 */
size_t     gn_nest_usage(const gn_nest_t *nest);      /* 诊断 */

/* ---- 真空层边界 ---- */
gn_scope_t *gn_scope_enter(gn_nest_t *nest);
void        gn_scope_exit(gn_scope_t *scope); /* 注销本 scope 全部 Root */

/* ---- 分配 ---- */
void *gn_alloc(gn_scope_t *scope, size_t size);              /* 零初始化 */
void *gn_alloc_dtor(gn_scope_t *scope, size_t size,
                    void (*dtor)(void *)); /* 显式析构（C 侧泄漏闭环） */

/* ---- 跨边界 Handle ---- */
gn_handle_t gn_export(gn_scope_t *scope, void *ptr); /* 对象 → 弱引用 */
void       *gn_import(gn_scope_t *scope,
                      gn_handle_t h); /* 弱引用 → 对象（失败返回 NULL） */

/* ---- 外部 Root 登记（scope 外长期引用） ---- */
uint64_t gn_root_register(gn_nest_t *nest, void *ptr); /* 返回 root id，0=失败 */
void     gn_root_unregister(gn_nest_t *nest, uint64_t root);

#ifdef __cplusplus
}
#endif

#endif /* GOOSE_H */
