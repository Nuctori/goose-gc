# audit-prod-3：发布就绪审计（crates.io + GitHub CI + 跨平台）

审计对象：D:/goose（GOOSE 保守式 GC，生产就绪批次，单 commit 9e584f3）
审计方式：只读 + 本地可执行验证（stable 1.96 / nightly clippy / mingw gcc 端到端 ctest / crates.io 与 dtolnay action 在线核验）
审计时间：2026-08-09（本机工具链：stable-x86_64-pc-windows-msvc 1.96.0，nightly 同步）

---

## 一、发现分级表

### Critical（阻塞 crates.io 发布 / CI 首次运行）

| # | 发现 | 影响 | 修复建议 |
|---|------|------|----------|
| C1 | **crates.io 包名 `goose` 已被占用**（goose v0.18.1，tag1consulting，Apache-2.0 压测框架；`cargo info goose --registry crates-io` 实测确认） | `cargo publish` 必然被拒（"crate name `goose` is already taken"），发布目标无法达成 | 改名（如 `goose-gc`）；`[lib] name = "goose"` 可保留 cdylib 名（libgoose.so/goose.dll）不变；同步更新 tests/benches 与 README 中的 `use goose::` 路径 |
| C2 | **内部 agent 工件被 git 跟踪并随包发布**：`.pi/decision-auditor/{state.json,convlog.md}`、`.pi-subagents/artifacts/*` 共 8 个文件已提交（`git ls-files` 确认），`cargo package --list` 实测包含它们 | crates.io tarball 泄漏决策审计状态与子代理转录；包内混入无关文件 | `git rm -r --cached .pi .pi-subagents` + 写入 `.gitignore`（cargo package 尊重 .gitignore），或 Cargo.toml `[package] exclude = [".pi/**", ".pi-subagents/**"]` |

### High

| # | 发现 | 影响 | 修复建议 |
|---|------|------|----------|
| H1 | **CI "fmt" 步骤必然失败（首次运行第一个红灯）**：`cargo fmt --check` 本地实测 exit 1，约 20 处格式差异（benches/gc.rs、src/{c_api,ffi,gc,nest,scan}.rs、tests/basic.rs 等；c_api.rs:39/99/269/284、nest.rs:139/151/232/270/280/385/478、scan.rs:34/98/194） | workflow 第 4 步（.github/workflows/ci.yml:29-30）即挂，后续 Miri/C 集成/bench 全部无法到达；CI 从未跑过（无既有绿色记录） | 提交前 `cargo fmt` 并重验 `cargo fmt --check` |
| H2 | **C FFI 内存耗尽 → 进程 abort，违反"失败返回 NULL"契约**：`alloc_block` 的 bump 耗尽 assert（nest.rs:241）与单对象超容 assert（nest.rs:201-203）panic，被 gn_guard 兜底为 `std::process::abort()`（c_api.rs:27-28）。c_api 预检 `size > nest.capacity() - 64`（c_api.rs:253）只挡"单对象超堆"，不挡"堆已满" | 宿主进程在堆耗尽时被整个杀掉（embedding 场景致命）；`include/goose.h` 契约与 c_api.rs 文档均承诺 NULL。现有测试（c_api.rs `c_alloc_oversize_returns_null`）只覆盖超限，未覆盖堆满路径 | `alloc_block` 失败路径改返回 `Option`，`alloc_raw`/`gn_alloc_dtor` 转 NULL；补"小堆分配到耗尽"的 C 测试 |

### Medium

| # | 发现 | 影响 | 修复建议 |
|---|------|------|----------|
| M1 | **工具链步骤顺序使默认工具链变为 nightly**：dtolnay/rust-toolchain 每次调用执行 `rustup default <toolchain>`（action 源码实测；`@nightly` 分支 action.yml 声明 `toolchain: {required:false, default: nightly}`，update-revs.sh 证实分支机制）。ci.yml:24-27 的第二个 toolchain 步骤把 fmt/clippy/test/build/bench 全部推到 nightly 上（本意仅 Miri 用 nightly） | 本地实测当前 stable 与 nightly 均绿（clippy 0 警告、38 测试全过），但 nightly 是移动靶：新 clippy lint、nightly 回归会不定期挂 CI，且与"stable 门禁"设计意图不符 | Miri 步骤保留 `cargo +nightly miri` 即可；把 miri/rust-src 组件并入第一个步骤或把 Miri 拆独立 job；fmt/clippy/test/build/bench 显式 `cargo +stable` |
| M2 | **ctest/main.c 第 7 步 use-after-free（UB）**：`gn_alloc(s3 == NULL ? s3 : s1, (size_t)-1)`（main.c:73）在 s1 已被 `gn_scope_exit` 释放（步骤 4）后解引用悬垂指针，靠"释放内存未被复用/复用后 nest_id 恰好仍解析"碰巧通过（本机实测通过，Rust 侧等价测试 c_api.rs 用的是存活 scope） | 测试 UB；allocator 行为变化、ASAN/gcc -fsanitize、碎片化时可能 flaky，污染 CI 信号 | 改用存活 scope（或重新 `gn_scope_enter`）构造失败用例 |
| M3 | **Windows C 集成路径无 CI 覆盖**：dlltool/gendef 手工流程仅文档化（ctest/README.md），CI 只跑 ubuntu；`goose.def` 由 objdump 导出表手工维护，增删 gn_ 符号易漏 | Windows ABI 回归无自动防线（本次审计实测该路径全过：gendef → dlltool → gcc → 运行 ✓，13 符号导出完整） | 增加 windows runner job 复刻 ctest/README 流程，或将 def 生成脚本化 |

### Low

| # | 发现 | 影响 | 修复建议 |
|---|------|------|----------|
| L1 | `#[cfg(not(target_os = "linux"))]` 一刀切 `MAP_ANONYMOUS = 0x1000`（ffi.rs:46-47）：BSD/macOS 正确（0x1000），Solaris/illumos 应为 0x100 | 非目标平台，无实际影响 | 按需拆分 cfg 或声明支持范围 |
| L2 | Cargo.toml 缺 `repository`/`readme`/`homepage`/`documentation`/`keywords`/`categories`（`cargo package` 警告实测："manifest has no documentation, homepage or repository"）。description/license=MIT/edition=2021 均已有（任务预设的"缺失"部分不成立） | crates.io 页面元数据不完整；repository 缺失影响溯源 | 补全元数据字段 |
| L3 | 过期注释：nest.rs:6 模块注释 "[pad][Header(32)]"、nest.rs:269 "header_of(payload)=payload-32"（实际 64 位 Header::SIZE=40）；README 声称"32 测试"，本地实测 37 test + 1 doc-test = 38 | 文档漂移，代码本身用 `Header::SIZE` 常量无误 | 同步注释与 README 数字 |
| L4 | `Header::new` 的 `size as u32`（header.rs:37）依赖 MD-4 assert（nest.rs:201-205 `payload_size < u32::MAX`）保护；C 路径 cap 可 >4GB 时该 assert 失败走 H2 的 abort 路径而非 NULL | 与 H2 同源，属 H2 的特例 | 随 H2 一并修复 |
| L5 | mmap 第 6 参声明为 `isize`（ffi.rs:16）而非 `off_t`：64 位平台一致；32 位 + `_FILE_OFFSET_BITS=64` 场景错位（32 位目标已在 README 声明 out-of-scope） | 无实际影响 | 文档注明即可 |

---

## 二、CI 首次运行分步预测（ubuntu-latest，按 ci.yml 顺序）

| 步骤 | 预测 | 依据 |
|------|------|------|
| checkout@v4 | ✅ 通过 | 标准 action |
| Install Rust (stable)（L18-22） | ✅ 通过 | `@master` + `toolchain: stable` 为文档化模式（action.yml 实测 toolchain 必填、master 分支存在） |
| Install nightly + Miri（L24-27） | ✅ 通过 | `@nightly` 分支 action.yml 实测含 `default: nightly`；`components: miri, rust-src` 有效。**副作用：`rustup default nightly` → 后续步骤全走 nightly（M1）** |
| **fmt（L29-30）** | ❌ **必然失败（首个红灯）** | 本地 `cargo fmt --check` exit 1，约 20 处差异（H1） |
| clippy（L32-33） | ✅（修复 fmt 后） | 本地 stable 与当前 nightly 均 0 警告；nightly lint 漂移风险见 M1 |
| test --release（L35-36） | ✅（修复 fmt 后） | 本地 stable + nightly 全绿 38 项 |
| Miri（L38-41） | ⚠️ 未能本地验证（Miri 不支持 Windows host）；命令语法正确（5 个 `--test` 目标全部存在），README 声称此前 Miri (Tree Borrows) 32/32 绿 | 残留风险：fresh runner 首次 std 构建耗时；TB 对 scan.rs 的 raw 指针模式理论无冲突 |
| Build cdylib（L43-44） | ✅ | 本地 `cargo build --release` 产出 goose.dll ✓ |
| C 集成（L46-50） | ✅（修复 fmt 后） | `-L target/release -lgoose` 匹配 Linux cdylib 产物 libgoose.so；`LD_LIBRARY_PATH=target/release` 相对路径按 runner CWD（仓库根）解析正确；链接序正确。Windows 等价流程本机实测端到端通过。main.c:73 有 UB（M2）但实机稳定通过 |
| bench 冒烟（L52-53） | ✅（修复 fmt 后） | 本地 `cargo bench --bench gc` exit 0（3.08M obj/s / STW 13.7ms / churn 4.1M obj/s） |

**结论：CI 首次运行唯一必失败步骤 = "fmt"（H1）。** M1 使工具链语义偏离设计意图（当前不挂、未来漂移）。

---

## 三、任务点对点核验（正确项 = 通过）

### (1) Linux/macOS 平台代码（src/ffi.rs）— **通过**
- MAP_ANONYMOUS：Linux `0x20`（ffi.rs:45）✓、BSD/macOS `0x1000`（ffi.rs:47）✓，注释与实现一致（任务预设正确）
- mmap 返回值：`MAP_FAILED(-1)` 判断（ffi.rs:58）✓，失败返回 `null_mut()` ✓；PROT_READ/WRITE、MAP_PRIVATE 常量跨平台一致 ✓
- Windows 侧 VirtualAlloc(MEM_RESERVE|MEM_COMMIT)+VirtualFree(MEM_RELEASE, size=0) 用法正确 ✓
- header 布局跨平台：repr(C)，64 位 40B（magic8+Option<DropKind>16+size4+mark1+pad3+gen8），全部经 `Header::SIZE`/`header_off` 常量推导（nest.rs:183），32 位由公式自然适配 ✓
- payload 16 对齐：`header_off=(16-(40%16))%16=8` → payload=obj+48≡0 mod 16 ✓，ctest 断言实测通过 ✓

### (2) .github/workflows/ci.yml — **除 H1（fmt 必失败）与 M1（工具链语义）外，链接/路径/目标均正确**
- gcc 链：`-L target/release -lgoose` ↔ cdylib 产物 `libgoose.so`（Linux）✓；`LD_LIBRARY_PATH=target/release` 相对 CWD 解析 ✓；`-l` 在 object 之后顺序正确 ✓
- Miri nightly 安装：`@nightly` 分支 + `components: miri, rust-src` 机制核验无误（action.yml/update-revs.sh 在线取证）✓
- bench 步骤：`[[bench]] name="gc"` + `harness=false` + main（benches/gc.rs）匹配 ✓，本地实测 exit 0 ✓
- `push.branches: [main]` 与默认分支 main 一致 ✓

### (3) Cargo.toml 发布元数据 — **部分通过**
- 已有：name/version/edition=2021/description/license=MIT ✓；LICENSE 文件存在且 cargo 自动打包 ✓
- 缺失：repository/readme/homepage/documentation/keywords/categories（L2）；**name="goose" 已被占用（C1，发布阻塞）**；**包内混入 .pi/.pi-subagents 内部文件（C2）**

### (4) ctest/ 跨平台 — **通过（本次实测验证）**
- Linux：CI gcc 链正确（见上）
- Windows：按 ctest/README 流程本机端到端实测：`gendef goose.dll` → `dlltool -d goose.def -l libgoose.a` → `gcc -std=c11 -Wall -Wextra -I include ctest/main.c -L target/release -lgoose` → 运行 `C 端到端集成测试通过`（exit 0；仅 1 个良性 unused-parameter 警告）✓
- 已提交的 ctest.exe/goose.dll 被 .gitignore 覆盖、未跟踪，不会进包 ✓；无 CI Windows job 覆盖（M3）

### (5) include/goose.h 与实现 ABI 一致性 — **通过（Windows 端到端实测 + 静态比对）**
- `gn_handle_t`：C `{uint64_t addr; uint64_t generation}` = 16B ↔ Rust `#[repr(C)]{addr:u64,generation:u64}`（c_api.rs:73-78）完全一致；x64 返回值 ABI（SysV: RAX:RDX / Win: sret）两端由 extern "C" 自动对齐，Windows 实测 export/import 全链通过 ✓
- size_t ↔ usize：64 位平台一致（gn_nest_new/gn_alloc 等签名逐项比对）✓
- 13 个 gn_ 符号：头文件声明与实现一一对应，DLL 导出表实测 13 符号齐全（gendef/objdump）✓
- `gn_alloc_dtor` 的 `Option<extern "C" fn>`：None=NULL niche 表示，C NULL 传参 ABI 正确 ✓
- 头文件契约（16 对齐、零初始化、dtor 语义、destroy 后安全返回）与实现一致 ✓（H2 的 OOM→abort 除外，见 High）

---

## 四、执行证据（本机实测命令）

| 命令 | 结果 |
|------|------|
| `cargo fmt --check` | ❌ exit 1，约 20 处差异（H1 直接证据） |
| `cargo clippy --all-targets -- -D warnings`（stable 1.96） | ✅ exit 0 |
| `cargo +nightly clippy --all-targets -- -D warnings` | ✅ exit 0 |
| `cargo test --release`（stable） | ✅ 38/38（37 test + 1 doc-test） |
| `cargo +nightly test --release` | ✅ 全绿 |
| `cargo bench --bench gc` | ✅ exit 0 |
| `cargo build --release`（cdylib） | ✅ 产出 goose.dll |
| `cargo package --list` | ⚠️ 含 .pi/.pi-subagents 8 个内部文件（C2）；元数据警告（L2） |
| `cargo info goose --registry crates-io` | ⚠️ 已存在 v0.18.1（C1） |
| Windows C 集成（gendef+dlltool+gcc+run） | ✅ 端到端通过 |
| dtolnay/rust-toolchain 源码核验（action.yml @nightly 分支、update-revs.sh、commit 历史、issue #138/#161） | ✅ 确认 `rustup default <toolchain>` 机制（M1 依据） |
| `git status` / `git ls-files` / 默认分支 | ✅ 干净；.pi 已跟踪（C2）；main 匹配 workflow |

## 五、残留风险
- **Miri（Tree Borrows）**：本机（Windows host）无法运行 Miri，CI 首跑 Miri 步骤未经真实执行验证；README 声称此前 32/32 绿。若 CI 挂，优先怀疑 scan.rs 的 raw 指针 + Tree Borrows 交互与 fuzz 类测试时间
- **crates.io 改名波及面**：C1 修复需同步 tests/benches/README/cdylib 命名决策（`[lib] name` 保持 goose 的取舍）
- **nightly 漂移**（M1）：今天两边全绿，未来 clippy/fmt/test 在 nightly 上可能不定期红

## 六、验收报告

```acceptance-report
{
  "criteriaSatisfied": [
    {
      "id": "criterion-1",
      "status": "satisfied",
      "evidence": "分级发现表含文件路径与行号：C1(Cargo.toml name=goose，crates.io v0.18.1 已占用，cargo info 实测)、C2(.pi/.pi-subagents 8 文件被跟踪且进入 cargo package --list)、H1(ci.yml:29-30 fmt，cargo fmt --check 本地 exit 1)、H2(c_api.rs:253+27-28、nest.rs:201-205/241 OOM→abort)、M1(ci.yml:24-27，dtolnay action 源码+nightly 分支 action.yml 取证)、M2(ctest/main.c:73 UAF)、M3(Windows ctest 无 CI)、L1-L5；CI 分步预测表给出唯一必失败步骤=fmt"
    }
  ],
  "changedFiles": [],
  "testsAddedOrUpdated": [],
  "commandsRun": [
    {"command": "cargo fmt --check", "result": "failed", "summary": "exit 1，约 20 处格式差异（H1，CI fmt 步骤必失败的直接证据）"},
    {"command": "cargo clippy --all-targets -- -D warnings", "result": "passed", "summary": "stable 1.96 零警告"},
    {"command": "cargo +nightly clippy --all-targets -- -D warnings", "result": "passed", "summary": "当前 nightly 零警告"},
    {"command": "cargo test --release", "result": "passed", "summary": "38/38（37 test + 1 doc-test）"},
    {"command": "cargo +nightly test --release", "result": "passed", "summary": "全绿（CI 因 rustup default nightly 实际跑 nightly）"},
    {"command": "cargo bench --bench gc", "result": "passed", "summary": "alloc 3.08M obj/s / STW 13.7ms / churn 4.1M obj/s"},
    {"command": "cargo build --release", "result": "passed", "summary": "cdylib 产出 goose.dll"},
    {"command": "cargo package --list", "result": "passed", "summary": "列出 .pi/.pi-subagents 8 个内部文件（C2）与元数据警告（L2）"},
    {"command": "cargo info goose --registry crates-io", "result": "passed", "summary": "goose v0.18.1 已存在（C1 发布阻塞）"},
    {"command": "gendef + dlltool + gcc 链接 + 运行 ctest（Windows C 集成）", "result": "passed", "summary": "端到端通过，13 符号导出完整，ABI/对齐/循环引用/dtor 全部验证"},
    {"command": "dtolnay/rust-toolchain action.yml(@nightly 分支)+update-revs.sh+issue 取证", "result": "passed", "summary": "确认每次调用执行 rustup default，@nightly 默认 toolchain=nightly（M1 依据）"},
    {"command": "cargo +nightly miri test ...", "result": "not-run", "summary": "Miri 不支持 Windows host，无法本地验证（残留风险）"}
  ],
  "validationOutput": "CI 分步预测：唯一必失败步骤 = fmt（H1）；工具链步骤使后续全走 nightly（M1，当前不挂、未来漂移）；Miri/C 集成/bench 语法与产物核对正确，本地等价验证全过",
  "residualRisks": [
    "Miri(Tree Borrows) 首跑未在真实 CI 环境执行验证（Windows host 无法运行 Miri；README 声称此前 32/32 绿）",
    "crates.io 改名波及 tests/benches/README/cdylib 命名，需统一决策",
    "nightly 漂移：clippy/fmt/test 在 future nightly 上可能不定期挂 CI（M1 修复前）",
    "ctest/main.c:73 的 UAF 依赖实机行为，ASAN/allocator 变化下可能 flaky（M2）"
  ],
  "noStagedFiles": true,
  "diffSummary": "只读审计，未改动任何代码/配置；仅产出本报告 docs/audit-prod/audit-prod-3-release-readiness.md",
  "reviewFindings": [
    "critical: Cargo.toml name=goose 已被 crates.io 占用（v0.18.1）→ cargo publish 必然被拒，需改名",
    "critical: .pi/.pi-subagents 8 个内部 agent 文件已 git 跟踪并进入 cargo package → 随包泄漏，需排除",
    "high: ci.yml:29-30 cargo fmt --check 本地 exit 1（约 20 处）→ CI 首次运行必失败步骤",
    "high: C FFI 堆耗尽路径 panic→abort（c_api.rs:27-28/nest.rs:201-205,241），违反 NULL 契约",
    "medium: ci.yml:24-27 双 toolchain 步骤使默认工具链变 nightly（action 源码取证），语义漂移",
    "medium: ctest/main.c:73 use-after-free UB",
    "medium: Windows ctest 路径无 CI 覆盖（本次实测通过）",
    "low: 元数据缺 repository/readme 等；MAP_ANONYMOUS Solaris 例外；过期注释（nest.rs:6/269）；README 测试数 32 vs 38",
    "通过项：ffi.rs MAP_ANONYMOUS 0x20/0x1000 与 MAP_FAILED 判断、header 40B 布局与 16 对齐公式、gn_handle_t 16B ABI 两端一致（Windows 端到端实测）、size_t/usize、13 符号对齐、gcc -L/-l 与 LD_LIBRARY_PATH、Miri nightly 安装机制、bench 步骤"
  ],
  "manualNotes": "plan.md/progress.md 在 C:\\Users\\Nuctori 下不存在（ENOENT），审计直接从 D:/goose 仓库执行。完成前审计提醒：本轮为只读审计子任务，未 spawn decision-auditor（本会话无 subagent 工具），建议父会话在合并本报告后补做决策链交叉审计与 signature 签名（C:\\Users\\Nuctori\\.pi\\decision-auditor\\state.json）。"
}
```
