# GPUI 版本开发会话交接

> 整理时间：2026-12-31
> 当前分支：`main`
> 当前版本：`desktop-gpui 2.21.1`（`desktop-gpui/Cargo.toml` 唯一来源）
> 本文用途：接续当前 GPUI 开发，区分已完成实现、未完成验收、未提交改动和下一步操作。

## 1. 当前结论

- 架构与主要功能可用：`cargo check --workspace --locked --offline` 通过；`omp-core` 测试全绿。
- `desktop-gpui` 库测试与窗口测试此前存在两类不稳定：
  1. **共享宿主测试状态污染**（`status_window.rs` 所有测试共用一个临时宿主，先写会话文件的用例污染后续用例）。
     已在 `tests/status_window.rs` 引入 `fresh_host()`，每个用例前重置 `sessions`、`.ompdesktop`、`AGENTS.md`、设置与项目表；
     全量窗口测试 26/26 通过。
  2. **进程级全局状态竞争**：
     - `project_ops.rs` 的 `GIT_*/HOME` 环境变量锁未覆盖 `workbench.rs` 的 `valid_branch`（会起 `git` 子进程），已共享 `env_lock()`；
     - `settings/models_view.rs` 的 `editor_busy("provider")` 是进程级状态，已给创建 `ModelsPanel` 的 4 个测试加互斥锁；
     - `terminal_dock::tests::spawned_shell_stays_alive_and_prints_prompt` 并行负载下 10 秒等不到 PowerShell 提示符，已放宽到 30 秒。
- 尚未完成：`transcript_view` 的 3 个 UI 断言用例（完全不折叠模式、运行中思考正文、长输出展开）当前失败；
  该文件正被并行会话（滚动跳动修复）改写，本轮未触碰。

## 2. 已验证的基线（2026-12-31 实测）

| 验证项 | 结果 |
| --- | --- |
| `cargo check --workspace --locked --offline` | 通过（`desktop-gpui` 115 条警告） |
| `cargo test -p omp-core --locked --offline` | 786 通过，6 忽略 |
| `cargo test -p desktop-gpui --lib --locked --offline` | 736 通过时 7 失败；修复后最近一版 739 通过 / 5 失败（剩余含 transcript_view 3 个、并行时序用例） |
| `cargo test -p desktop-gpui --test status_window --locked --offline` | 26 通过，0 失败（修复共享宿主污染后） |
| `cargo fmt --all --check` | 失败：仓库未按默认 rustfmt 格式化（约 3.2 万行差异），暂不作为门禁 |
| `docs/manual-qa.json` | 17 passed / 27 pending / 8 blocked |

## 3. 本轮改动（未提交）

- `desktop-gpui/tests/status_window.rs`：新增 `host_dirs()`、`fresh_host()`，24 个用例改用 `fresh_host()`。
- `desktop-gpui/src/project_ops.rs`：`tests` 模块改为 `pub(crate)`，新增 `env_lock()`，`isolated_env` 复用它。
- `desktop-gpui/src/workbench.rs`：`worktree_owner_registration_and_branch_validation_follow_ledger` 获取 `env_lock()`。
- `desktop-gpui/src/settings/models_view.rs`：新增 `PROVIDER_EDITOR_LOCK`，4 个创建 `ModelsPanel` 的测试串行。
- `desktop-gpui/src/terminal_dock.rs`：shell 提示符等待超时 10s → 30s。
- `docs/29-platform-policy.md`：新增平台支持策略 ADR（Windows-only）。
- `README.md`：补充支持平台、当前状态说明。

## 4. 未完成内容

### P0：transcript_view 3 个 UI 用例

- `完全不折叠模式不显示摘要行且过程平铺`：`thinking-body-think-1` 未出现。
- `运行中思考正文默认展开且正文出现后收起`：运行中思考正文未默认展开。
- `长输出展开全文点击后显示输出内容`：点击展开按钮后 `tool-output-t1` 未出现。
- 该文件与 `transcript_store.rs` 正被另一会话修改（会话窗口滚动跳动问题），需等其收口后一并验证。

### P0：全量测试与 CI 门禁

- 全量测试在并行线程数较大时偶发挂起（`cargo test -p desktop-gpui --lib` 日志无 `test result` 即进程终止/卡住），需要继续排查。
- CI 缺 fmt/clippy/warning 预算；fmt 因历史未格式化不可直接 blocking。

### P1：结构治理与平台策略落地

- 4 个巨型文件拆分（`workbench.rs` 13,667 行、`sidebar_view.rs` 10,614 行、`transcript_view.rs` 6,217 行、`session_actor.rs` 6,085 行）。
- 非 Windows 分支的显式 `Err("当前平台暂不支持")`（当前仅文档声明 Windows-only）。
- 更新包 ed25519 验签（`omp-core/src/app_update.rs` 目前只校验 `SHA256SUMS`）。

### P2：功能收口

- 影子验收 5 条 MVP、真机 QA pending/blocked 收口、远程能力范围冻结、文档证据治理。

## 5. 建议接续顺序

1. 等并行会话把 `transcript_view.rs` / `transcript_store.rs` 改完，修复剩余 3 个 UI 用例，全量测试跑绿。
2. 给 `cargo test -p desktop-gpui --lib` 增加串行/超时保护，定位偶发挂起。
3. 引入 clippy 预算门禁（分期收敛 115 条警告），不做全量 fmt。
4. 落地 P1：非 Windows 分支显式失败、错误处理收敛、上帝文件按职责拆分。
5. 按 `docs/28-gpui-optimization-plan.md` 推进 P0-3（更新验签）与 P2。

## 6. 主要文件与入口

| 用途 | 文件 |
| --- | --- |
| GPUI 应用外壳 | `desktop-gpui/src/app.rs` |
| GPUI 工作台 | `desktop-gpui/src/workbench.rs` |
| 会话 actor 与可靠性执行链 | `desktop-gpui/src/session_actor.rs` |
| 设置状态与保存事件 | `desktop-gpui/src/settings/state.rs` |
| 模型与供应商面板 | `desktop-gpui/src/settings/models_view.rs` |
| 会话消息流 | `desktop-gpui/src/transcript_view.rs` |
| 窗口测试 | `desktop-gpui/tests/status_window.rs` |
| 优化路线 | `docs/28-gpui-optimization-plan.md` |
| 平台策略 | `docs/29-platform-policy.md` |
| QA 清单 | `docs/manual-qa.json` |

## 7. 风险与执行约束

- 工作树有大量未提交改动，且存在并发会话同时编辑；禁止 `git stash` / `reset --hard`，提交按路径筛选。
- `transcript_view.rs`、`transcript_store.rs`、`session_actor.rs` 当前有并行写者，改动前先确认已收口。
- 不覆盖用户真实配置；验收使用隔离目录与夹具。
- 不修改 `docs/15-manual-qa.md` 生成内容；用 `pnpm test:manual:sync`。
- sccache 端口被 Windows 端口排除占用时，用 `RUSTC_WRAPPER=` 跑 cargo。
