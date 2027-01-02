# Repository Guidelines

## Project Overview

OMP Desktop 的 GPUI 原生实现（独立仓库，与 Tauri 版 `ompDesktop` 同级、互不依赖；不再通过分支开发 GPUI 版本）。
应用标识 `com.argustang.ompdesktop`（测试包 `com.argustang.ompdesktop.test`），与 Tauri 版共享 `~/.omp` 配置与会话数据。
版本号唯一来源：`desktop-gpui/Cargo.toml` 的 `package.version`。

## Architecture & Data Flow

两层结构，`omp-core` 无 UI，`desktop-gpui` 只做视图与交互，接口契约集中在 `omp-core/src/host.rs`。

- **启动链**：`desktop-gpui/src/main.rs` 读取 `AppDirs` → `install_runtime`（`events::install` → `app_state::initialize` → `host::install(RuntimeHost)` → `settings::store::install_proxy`）→ `my_gpui_kit::application().run` → `OmpDesktopApp::new`（`app.rs`，根视图与 `UiEvent` 路由，托盘 `TrayMenuView`）。
- **跨层契约**：`host.rs` 的 `RuntimeHost`/`AppDirs`/`Event`/`EventSink`；`app_state.rs` 带单写者锁的 JSON 读写（`read_data`/`update_data`/`require_writer`/`initialize`）；`agent.rs` 的 `start_agent_process(AgentStartOptions, AgentObservers)`、`send_agent_line`、`AgentRegistry`；`session_process.rs` 的 `SessionSpawn`/`spawn_omp_session`/`spawn_remote_omp_session`；`session_transcript.rs` 的 `Transcript::apply_frame`；`sidebar_state.rs` 的 `ProjectsState`。
- **数据流**：`UiEvent`（`workbench.rs`）→ `app.rs:on_ui_event` → `session_actor::Command`（`Open`/`Prompt`/`Stop`/`SetModel`/`Rpc` 等）→ `SessionActor`（独立 `std::thread`，`recv_timeout(200ms)` 循环 + `drain_events()`）→ 经 `agent.rs` 启动 omp 子进程发 JSON 行 RPC → 子进程输出经 `EventSink` 成 `Event::Frame` → `events::drain()`（`OnceLock` + `mpsc::channel`）→ `Transcript::apply_frame` → `Update::Transcript` → `transcript_store::TranscriptStore::sync` 压成 `TranscriptRow`（`Message`/`ToolGroup`/`TurnSummary`/`PlanCard`/`Waiting`）并输出增量 `RowPatch` → `Workbench` drain + `cx.notify()`。
- **状态与异步模式**：actor + `Command`/`Update` 枚举 + 轮询排空；`Actor` 按 `tab_id` 维护 `HashMap` 状态与 `Transcript`（`revision`/`structure_epoch`/`busy`/`queued_count`）；历史恢复走 `restore_history`/`request_history_page`/`restore_messages`。GPUI 侧用 `cx.spawn(...).detach()`、`background_executor().timer(...)`（`app.rs` 每秒 `schedule_frame`）；设置页用 `EventEmitter<SettingsEvent>` + `cx.subscribe`，保存/代理测试用 `mpsc::Receiver` 轮询。`tokio` 用于网络/IO 模块（`proxy.rs`、`session_sync.rs`、`remote_host.rs`、`model_health.rs`、`app_update.rs`、`telemetry_client.rs`、`control_http.rs`、`local_models.rs` 等；多线程 runtime，同步逻辑包 `spawn_blocking` 或独立线程）。
- **设置系统**：`desktop-gpui/src/settings/settings-fields.json`（6 domain / 35 page / 155 field）→ `build.rs` 校验 `version==1` 并合并 `src/settings/labels.json` 写入 `OUT_DIR/settings-fields.json` → `settings/model.rs` 的 `Catalog::get()` 用 `include_str!(concat!(env!("OUT_DIR"), ...))` 读取；`settings/store.rs` 持久化 `settings.json` 的 `gpui` 字段（serde camelCase，兼容旧 `reliability` 扁平键）与 `autoswitch.json`；`settings/state.rs` 维护草稿与已保存值，出错回滚。
- **错误处理**：不用 anyhow/thiserror，统一 `Result<T, String>` 且错误消息为中文；日志 `log::{warn,info,error,debug}!` 格式「中文 + 英文键值」，如 `log::error!("创建 PTY 失败 tab={tab_id}: {e}")`。

## Key Directories

- `omp-core/` — 无 UI 核心库：会话/进程/PTY/文件/模型/代理/计划/统计/平台适配（`agent.rs`、`session_*`、`model_catalog.rs`、`proxy.rs`、`pty.rs`、`remote_host.rs`、`sidebar_state.rs`、`usage.rs`、`app_update.rs` 等）。
- `desktop-gpui/` — GPUI 桌面壳二进制：`app.rs`、`workbench.rs`、`session_actor.rs`、`transcript_store.rs`、`sidebar_view.rs`、`settings/*`、各 `*_dialog.rs` / `*_panel.rs`；构建脚本 `build.rs`。
- `docs/` — 迁移方法、行为基线、特性台账、真机测试台账与截图。
- `scripts/` — 测试包打包、真机测试台账、影子验收脚本、功能台账生成脚本（含 `*.test.mjs`）。
- `reference/tauri-4f710ca/` — Tauri 冻结源码快照（旧仓 `4f710ca` 的 `src/` + `src-tauri/src/lib.rs`），供台账生成/校验。
- `.omp/workflows/` — 空目录，无文件。

## Development Commands

```bash
cargo build -p desktop-gpui                      # debug
cargo build -p desktop-gpui --release            # release
cargo test -p omp-core
cargo test -p desktop-gpui --lib
cargo test -p desktop-gpui --test status_window
pnpm test:scripts                                # node --test scripts/*.test.mjs
pnpm doc:check                                    # 文档一致性门禁
pnpm doc:sync                                     # 发版文档同步（当前版本引用 + QA 清单版本头）
pnpm control:check                                # 应用控制能力门禁
pnpm ui-scroll:check                              # UI 滚动/浮层门禁
pnpm rust-warnings:check                          # Rust 警告预算门禁
pnpm rust-structure:check                         # 文件行数（≤2000）与生产段错误面预算门禁
pnpm sbom:check                                   # SBOM 与 Cargo.lock 一致性（sbom:gen 重新生成）
pnpm offline:check                                # 离线构建验证（fetch --locked + check --offline）
pnpm test:manual -- --json                       # 列出真机测试项
pnpm test:manual -- record ...                   # 记录结果（需 OMP_DESKTOP_RUNTIME_FILE 或 --runtime）
pnpm test:manual:sync                            # 由 docs/manual-qa.json 生成 docs/15-manual-qa.md
pnpm gpui:build:test                             # 测试包 → artifacts/gpui-test/
```

- 测试包：`scripts/package-gpui-test.mjs` 设 `OMP_BUILD_CHANNEL=test` 跑 `cargo build -p desktop-gpui --release --locked --offline`，产物 `artifacts/gpui-test/OMP-Desktop-GPUI-<ver>-test-windows-x64.zip` + `.sha256`（ZIP 由 `scripts/package-gpui-archive.ps1` 创建/校验/解压，`extract` 带路径穿越防护）。`--locked --offline` 要求本机已缓存 git 依赖与 crates。
- 影子验收：`node scripts/gpui-shadow-verify.mjs fixture|snapshot|compare --expected --actual [--report] [--strict-disk]`（归一化沙箱路径/HOME/动态 ID，逐维比对 commands/rpc/steps/ui.controls/ui.screenshots/persistence/disk）。
- 功能台账：`node scripts/gen-gpui-feature-inventory.mjs [--check|--file <路径>|--init-status|--tauri-root <目录>]`，从 `reference/tauri-4f710ca/` 生成 `docs/gpui-inventory.json` + `docs/20-gpui-feature-inventory.md`，并校验 `docs/gpui-feature-status.json` 主题登记与未分类文件为 0。
- GitHub Actions：`.github/workflows/ci.yml` 在 `push`/`pull_request`（`main`）与 `workflow_dispatch` 时跑 Rust 测试、脚本测试、应用控制门禁与功能台账校验；手动触发额外构建测试包并上传 artifact。

## Code Conventions & Common Patterns

- 模块 `snake_case`、功能单一；结构体 `PascalCase`；枚举变体表达事件语义（`Command::AbortAndPrompt`、`Update::RpcResult`）；私有辅助函数放测试模块之前。
- 注释与用户可见文案中文为主，少量 doc comment 英文。
- 内联测试 `#[cfg(test)] mod tests { use super::*; }` 很普遍（`omp-core/src` 35 个文件、`desktop-gpui/src` 38 个文件），测试函数名常用中文；纯逻辑用 `#[test]`，涉及界面交互用 `#[my_gpui_kit::test]` + `TestAppContext`/`TestWindowExt`/`TestQueryExt`。
- 新增会话 actor 命令需同步 `Command`、`Update`、`handle` 三处；`session_actor.rs` 的 `Actor` 状态以字符串 ID 为键。
- 平台差异用 `#[cfg(target_os = "windows")]` 隔离；`windows-sys 0.61.2` 为 Windows 专属依赖。
- 测试 fixture：`tempfile::tempdir()` + `AppDirs::new("test", temp/data, config, local, Some(temp))`；`model_health` 用 `127.0.0.1:0` 本地 `TcpListener` 桩；`agent` 测试会调 `node`；`project_ops` 测试改 `USERPROFILE`/`HOME`/`GIT_CONFIG_*` 全局环境变量；`omp_bin`/`omp_env`/`session_process` 启真实进程（cmd/PowerShell/Job Objects）。

## Important Files

- `desktop-gpui/src/main.rs` — 应用入口、窗口与托盘装配。
- `desktop-gpui/src/lib.rs` — 模块声明与 `APP_VERSION`/`APP_IDENTIFIER`/`APP_TITLE`（`env!` 读取 `build.rs` 注入值）、`install_runtime`。
- `desktop-gpui/src/app.rs` — 根视图 `OmpDesktopApp`、`StatusSnapshot::probe`、`on_ui_event` 分发。
- `desktop-gpui/src/session_actor.rs` — 会话 actor：命令、RPC、可靠性、历史恢复。
- `desktop-gpui/src/workbench.rs` — 会话工作区状态与交互逻辑。
- `desktop-gpui/src/transcript_store.rs` — `Transcript` → UI 行模型的增量层。
- `desktop-gpui/src/settings/store.rs` — 设置读写与代理安装；`settings/model.rs` — 字段目录。
- `desktop-gpui/build.rs` — 版本/标识注入、`settings-fields.json` 校验与规范化。
- `omp-core/src/host.rs` — `RuntimeHost`/`AppDirs`/`Event`/`EventSink` 契约。
- `omp-core/src/agent.rs` — omp 子进程与 JSON 行 RPC 帧管道。
- `omp-core/src/session_transcript.rs` — frame → `Transcript` 归并。
- `omp-core/src/app_state.rs` — 带单写者锁的数据持久化。
- `omp-core/src/remote_host.rs` — `include_str!("../../omp-recommended.json")` 内嵌建议 omp 版本（当前 `19.9.0`）。
- `omp-core/src/manual_qa_runtime.rs` — 写运行版本元数据 `runtimes/com.argustang.ompdesktop.json`。
- `desktop-gpui/tests/status_window.rs` — 唯一集成测试（26 个窗口渲染/设置页/持久化测试，`fresh_host()` 每用例重置共享临时宿主 + `TEST_LOCK` 串行）。
- `scripts/package-gpui-test.mjs`、`scripts/package-gpui-archive.ps1`、`scripts/manual-qa.mjs`、`scripts/gpui-shadow-verify.mjs`。
- `docs/README.md` — 文档总索引（分类、维护方式、维护命令）。
- `docs/23-gpui-migration-method.md` — 迁移工作法（冻结基线、功能台账、影子验收、垂直切片、降级登记、禁止项）。
- `docs/25-app-control-contract.md` — 应用控制接口契约（127.0.0.1 HTTP + 隐藏 `control` 子命令、权限/确认/审计、作业、批量回滚、回收站、门禁）；能力目录 `docs/app-control/capabilities.json`，校验 `node scripts/check-app-control.mjs`。
- `docs/18-home-behavior-baseline.md`、`docs/21-gpui-new-session-baseline.md`、`docs/22-gpui-session-baseline.md` — 主题行为基线（语义验收依据）；`docs/19-gpui-home-parity.md` — 主页差异台账；`docs/16-settings-redesign.md` — 设置中心 6 域 35 子页规范。
- `docs/17-logging-telemetry.md` — 日志与遥测（本地日志、脱敏、遥测契约、编译期配置）。
- `docs/20-gpui-feature-inventory.md` + `docs/gpui-inventory.json` — 自动生成功能台账（8 主题：主页/新建会话/侧栏/会话/设置中心/独立窗口/业务服务与配置/壳层与移动端；411 文件、1434 交互点、451 v-model、3683 i18n 键、333 注册命令）；生成/校验脚本 `scripts/gen-gpui-feature-inventory.mjs`（测试 `scripts/gen-gpui-feature-inventory.test.mjs`）。
- `docs/gpui-feature-status.json` — 人工维护特性状态（`migrated|partial|todo|degraded|not-applicable` + gpui 落点）；`docs/gpui-session-handoff.md` — 会话交接记录（当前分支 `main`，版本 2.24.0；QA 统计 17 passed / 27 pending / 8 blocked，以 `pnpm doc:check` 输出为准）。
- `docs/manual-qa.json` — 真机测试唯一真相源；`docs/15-manual-qa.md` 由 `pnpm test:manual:sync` 生成，**勿手改**。`docs/screenshots/{reference,evidence,fixtures}/` 分三类存图（约定见 `docs/screenshots/README.md`）。
- `docs/adr/` — 架构决策记录（ADR-0001 core/UI 边界、ADR-0002 actor、ADR-0003 平台策略、ADR-0004 更新验签、ADR-0005 远程范围）；`docs/29-platform-policy.md` 只留指针。
- `docs/31-error-surface-baseline.md` — 生产段错误面与文件行数基线（口径脚本 `scripts/check-rust-structure.mjs`，预算 `scripts/rust-structure-budget.json`）。
- 注意：`RELEASE_NOTES_STAGING.md` 存在（发布流程待发布条目，发布后清空）；`pnpm test:typecheck` 在本仓不存在。

## Runtime/Tooling Preferences

- Rust：`rust-toolchain.toml` 固定 `1.101.0-x86_64-pc-windows-msvc`，`profile = "minimal"`（仅 Windows MSVC）。
- Node：`package.json` engines `^22.12.0 || ^24.0.0 || >=26.0.0`；无 dependencies、无 JS lockfile，脚本只用 Node 内置模块；文档用 `pnpm`，npm 亦可。仅 `Cargo.lock` 入库。
- 依赖来源：`my-gpui-kit`（features `syntax`/`speech`/`test-support`）与 `my-gpui-shell` 均为 `git = https://gitee.com/argustang/my-gpui-kit, tag = "v0.14.0"`；`gpui` 实为 `gpui-kit =1.2.0`（features `gpui-pre`，dev 加 `test-support`）。
- `build.rs` 注入 `OMP_APP_VERSION`/`OMP_APP_IDENTIFIER`/`OMP_APP_TITLE`；`OMP_BUILD_CHANNEL=test` 时版本加 `-test`、标识切 `com.argustang.ompdesktop.test`、标题 `OMP Desktop Test`，其他非空值直接 panic。
- Workspace profile：dev/test `debug-assertions = false`、dev `incremental = true`；release `lto = "thin"`、`codegen-units = 16`、`strip = true`、`panic = "unwind"`。
- `.gitignore`：`/target`、`/omp-core/target`、`/desktop-gpui/target`、`node_modules`、`/artifacts`、`/.tmp/`、`*.log`、`.DS_Store`。

## Testing & QA

- Rust 测试：`cargo test -p omp-core`、`cargo test -p desktop-gpui --lib`、`cargo test -p desktop-gpui --test status_window`（单测加 `<filter>`）。`omp-core/tests/` 为空目录，测试全在 `#[cfg(test)]` 内联模块；`desktop-gpui/tests/status_window.rs` 是唯一集成测试。`#[ignore]` 测试 1 个：`omp-core/src/telemetry_client.rs` 的 `live_flush_reaches_collector`（真实上报，需 `--ignored` 显式运行）。
- Node 脚本测试：`pnpm test:scripts` 运行 `package.json` 中 `test:scripts` 列出的全部脚本测试（当前 10 个文件），用 `node:test` + `node:assert/strict`；`package-gpui-test.test.mjs` 会调 `powershell` 跑 `package-gpui-archive.ps1`。
- 真机 QA：`docs/manual-qa.json` 唯一数据源，`record` 必须匹配运行时版本文件（`OMP_DESKTOP_RUNTIME_FILE` 或默认 `APPDATA`/`LOCALAPPDATA` 路径）；`canTestVersion` 规则：正式版登记版本须严格小于测试版本，`X.Y.Z-test` 测试包可测同核心版本 `X.Y.Z`。
- 测试注意：部分测试仅 Windows 可跑；窗口测试必须串行；git 依赖首次构建需联网或已有缓存；`project_ops` 测试改全局环境变量，勿并发。
