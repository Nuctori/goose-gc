/* GOOSE C 端到端集成测试（P0-1）
 * 编译：gcc -I include main.c -L target/release -lgoose -o ctest.exe
 * 运行：goose.dll 需在 PATH 或 ctest.exe 同目录
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <assert.h>
#include "goose.h"

/* 节点：裸指针互连（16 字节对齐存储约束） */
typedef struct Node {
    int64_t val;
    struct Node *next;
} Node;

static int dtor_calls = 0;
static void node_dtor(void *p) { dtor_calls++; }

int main(void) {
    /* 1. 建巢 + scope + 分配 + 裸指针互连 + 导出 */
    gn_nest_t *nest = gn_nest_new("ctest", 0);
    assert(nest != NULL);

    gn_scope_t *s1 = gn_scope_enter(nest);
    assert(s1 != NULL);

    Node *a = (Node *)gn_alloc(s1, sizeof(Node));
    Node *b = (Node *)gn_alloc(s1, sizeof(Node));
    assert(a && b);
    /* payload 16 字节对齐 */
    assert(((uintptr_t)a & 0xF) == 0 && ((uintptr_t)b & 0xF) == 0);
    /* 零初始化 */
    assert(a->val == 0 && a->next == NULL);

    a->val = 1; a->next = b;   /* a -> b */
    b->val = 2; b->next = a;   /* b -> a 循环 */

    gn_handle_t h = gn_export(s1, a);
    assert(h.addr != 0);

    /* 2. 长期 Root 登记（H2） */
    uint64_t root = gn_root_register(nest, a);
    assert(root != 0);

    /* 3. 另一 scope import（弱引用校验 + 临时 pin）后退出 */
    gn_scope_t *s2 = gn_scope_enter(nest);
    Node *back = (Node *)gn_import(s2, h);
    assert(back != NULL && back->val == 1);
    gn_scope_exit(s2);          /* import 临时 pin 注销，root pin 保留 */

    /* 4. 退出 s1：a/b 失去 scope root，a 仅剩 root pin */
    gn_scope_exit(s1);

    /* 5. collect：root pin 保活 a，a.next 字段边保活 b（保守扫描） */
    /* 验证：collect 前 a 在存活表（import 应成功） */
    gn_scope_t *s_check = gn_scope_enter(nest);
    Node *pre = (Node *)gn_import(s_check, h);
    assert(pre == a);
    gn_scope_exit(s_check);
    gn_nest_collect(nest);
    assert(gn_nest_live_count(nest) == 2);
    assert(a->val == 1 && b->val == 2 && a->next == b);  /* 环完整 */

    /* 6. 销毁路径 dtor：dtor 对象 + root 保活 → destroy 时调用 */
    gn_scope_t *s3 = gn_scope_enter(nest);
    void *dt = gn_alloc_dtor(s3, 8, node_dtor);
    assert(dt != NULL);
    gn_root_register(nest, dt);
    gn_scope_exit(s3);

    /* 7. 错误路径：超大 size → NULL（用存活 scope；不得用已 exit 的 scope） */
    gn_scope_t *s_err = gn_scope_enter(nest);
    assert(s_err != NULL);
    assert(gn_alloc(s_err, (size_t)-1) == NULL);
    assert(gn_alloc(s_err, 1u << 40) == NULL);
    gn_scope_exit(s_err);

    /* 8. destroy：dtor 调用 + 堆释放（语义 = free，调用一次） */
    gn_nest_destroy(nest);
    assert(dtor_calls == 1 && "destroy 应调用 dtor");

    printf("C 端到端集成测试通过：alloc/对齐/零初始化/循环引用/export/import/root/collect 保留/dtor\n");
    return 0;
}
