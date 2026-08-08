# GOOSE C 端到端集成测试（P0-1）

用真实 C 编译器（gcc/mingw）链接 `goose.dll` 验证 ABI、调用约定、结构体布局与运行时语义。

## 前置

- gcc（本机：MSYS2 `C:\msys64\mingw64\bin` 或 ucrt64）
- `goose.dll`：`cargo build --release`（MSVC cdylib）

## 构建链接（gcc 链接 MSVC dll）

```sh
# 1. 从 dll 生成导入库（MSVC dll 需手动 .def → dlltool）
dlltool -d target/release/goose.def -l target/release/libgoose.a -D goose.dll

# 2. 编译 C 测试
gcc -std=c11 -Wall -Wextra -I include ctest/main.c \
    -L target/release -lgoose -o ctest/ctest.exe

# 3. 运行（goose.dll 需在 PATH 或同目录）
cp target/release/goose.dll ctest/
ctest/ctest.exe
```

## 覆盖

| 检查 | 验证 |
|---|---|
| ABI/调用约定 | gcc 调用 MSVC 编译的 extern "C" dll，全部 13 个 gn_ 符号 |
| `gn_handle_t` 16B struct 返回 | x64 ABI（RAX:RDX）两端一致 |
| payload 16 字节对齐 | `((uintptr_t)ptr & 0xF) == 0` |
| 零初始化 | alloc 后字段为 0 |
| 循环引用 + collect 保留 | root pin a + a.next→b 字段边 → collect 后 live=2、环完整 |
| Handle 弱引用 | collect 后 import 返回 NULL |
| root 跨 import 保活 | root_register 不受 scope exit 影响 |
| dtor 调用 | destroy 时 extern "C" dtor 恰好一次 |
| 错误路径 | 超大 size → NULL |

## 注意事项

- `target/release/goose.dll` 必须是最新构建（旧 dll 曾导致 collect 语义不一致的假象）
- `goose.def` 由 objdump 导出表手工生成；Rust 侧若增删 gn_ 符号需同步更新
