# GPUI 版本开发会话交接

> 整理时间：2027-01-01
> 当前分支：`main`
> 当前版本：`desktop-gpui 2.24.0`（`desktop-gpui/Cargo.toml` 唯一来源）
> 本文用途：接续当前 GPUI 开发，区分已完成实现、未完成验收、未提交改动和下一步操作。

## 0. 2027-01-02 结构治理（本轮）

- 4 个巨型文件拆分为 `#[path]` 子模块（workbench 14,471→1,595、sidebar_view 10,869→582、transcript_view 6,732→1,264、session_actor 6,682→1,126，全部 ≤2000 行）；明细见 `docs/31-error-surface-baseline.md` §6。
- 生产段错误面：P0 路径（进程/PTY/原子写/配置/更新/宿主/RPC 数据边界）清零；新增门禁 `scripts/check-rust-structure.mjs` + `scripts/rust-structure-budget.json`（剩余 9 unwrap / 28 expect / 0 panic，均在 P1/P2 文件）。
- 平台策略：非 Windows 假成功分支改显式 `Err` + `main` 启动直接报错；决策见 `docs/adr/ADR-0003-platform-windows-only.md`。
- 文档：新增 `docs/adr/ADR-0001..0005`、`docs/31-error-surface-baseline.md`；截图分 `docs/screenshots/{reference,evidence,fixtures}/`；`docs/28` 的验签描述已校准（已实现）。
- 依赖：`scripts/gen-sbom.mjs`（`docs/sbom/sbom.cdx.json`，949 组件）、`scripts/verify-offline-build.mjs`、`docs/sbom/README.md`。
- 未做：Linux `cargo check` CI job（本地无 Linux target 无法验证，未引入）；`my-gpui-kit` GitHub 镜像未创建（需人工建仓，见 `docs/sbom/README.md`）。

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
- 已修复（2027-01-01）：`transcript_view` 3 个 UI 断言用例（完全不折叠模式、运行中思考正文、长输出展开）。
- 已接线：更新包 ed25519 验签（`SHA256SUMS.sig`，与 Tauri 版同一把公钥）、开机自启（HKCU Run + 启动自愈）、文档一致性门禁。

## 2. 已验证的基线（2027-01-01 实测）

| 验证项 | 结果 |
| --- | --- |
| `cargo test -p omp-core --locked --offline --lib` | 824 通过，7 忽略 |
| `cargo test -p desktop-gpui --lib --locked --offline` | 776 通过，0 失败 |
| `cargo test -p desktop-gpui --test status_window --locked --offline` | 26 通过，0 失败 |
| `npm run test:scripts` | 61 通过，0 失败 |
| `node scripts/check-doc-consistency.mjs` | 通过（版本 / 字段 / 能力 / QA / 台账） |
| `node scripts/check-app-control.mjs` | 通过 |
| `node scripts/check-rust-warnings.mjs` | 通过（omp-core 25/25，desktop-gpui 162/162） |
| `cargo fmt --all --check` | 失败：仓库未按默认 rustfmt 格式化（约 3.2 万行差异），暂不作为门禁 |
| `docs/manual-qa.json` | 17 passed / 39 pending / 8 blocked |

## 3. 本轮改动（2027-01-01，未提交）

- `desktop-gpui/src/transcript_view.rs`：`thinking-body` / `tool-output` 外层挂 id/test_support，避开 `overflow_y_scrollbar` 重挂 content id；详情默认状态不再盖掉运行中展开（3 个失败用例修复）。
- `desktop-gpui/src/transcript_store.rs`：新增 `details_default_expanded` 与 `set_details_default_expanded`，补单测。
- `desktop-gpui/src/sidebar_view.rs`：`seed_sidebar_sessions` 标记 `owned = true`，避免并行全量测试时 actor 写桌面会话基线导致种子会话被过滤。
- `desktop-gpui/src/terminal_dock.rs`：shell 提示符用例串行 `project_ops::tests::env_lock()`，超时 30s → 60s。
- `omp-core/src/app_update.rs` + `omp-core/update_pubkey.txt` + `omp-core/Cargo.toml` + `Cargo.lock`：`SHA256SUMS.sig` ed25519 验签（ring，先验签再比哈希）+ 4 个单测。
- `omp-core/src/autostart.rs` + `desktop-gpui/src/settings/state.rs` + `desktop-gpui/src/app.rs` + `desktop-gpui/src/settings/general_view.rs`：开机自启写 `HKCU\...\Run`、启动自愈、构建目录拒绝写入；测试构建不碰注册表。
- `scripts/publish-gitee-release.mjs` + 测试：发布时生成并上传 `SHA256SUMS.sig`（私钥与 `omp-core/update_pubkey.txt` 校验）。
- `scripts/check-doc-consistency.mjs` + 测试 + `package.json` + `.github/workflows/ci.yml`：文档与仓库事实一致性门禁。
- `scripts/check-rust-warnings.mjs` + 测试 + `scripts/rust-warning-budget.json` + CI：Rust 编译警告预算门禁（基线 desktop-gpui 162 / omp-core 25，`--update` 重写）。
- `desktop-gpui/src/app.rs` + `desktop-gpui/src/file_tree_panel.rs`：文件预览头部新增「用默认程序打开」「用 VS Code 打开」（`code -g <path>`），补预览测试断言。
- `desktop-gpui/src/transcript_status_bar.rs`：状态条新增审批档位芯片（逐项确认 / 编辑自动 / 完全访问，完全访问用风险色），补单测。
- `desktop-gpui/src/shortcut_keys.rs` + `desktop-gpui/src/app.rs` + `desktop-gpui/src/settings/{state,view,general_view}.rs`：快捷键录制（点击设置项录制、Esc 取消、非法格式拒绝、全局按设置匹配；默认 Ctrl+N / Ctrl+K / Ctrl+= / Ctrl+- / Ctrl+0），补解析/匹配/持久化单测。
- `omp-core/src/checkpoint_store.rs`：按轮检查点（发送提示前快照 Git 工作区脏文件 + HEAD 基线，统一差异 LCS，回退/删除/批量恢复，路径越界拒绝，30 个上限自动清理）+ 6 个单测。
- `desktop-gpui/src/workbench.rs`：`submit_message` 发送提示前（含排队路径）后台拍检查点；`turn_failed` 供通知分级。
- `desktop-gpui/src/session_changes_pill.rs`：弹层新增「检查点（按轮）」列表（最近 5 个）、「查看本轮 diff」（写 `.diff` 到数据目录并在预览面板打开）、「回退到此处」（二次点击确认，按会话变更账本 + 检查点脏文件回退并刷新 Git 统计）+ 时间标签单测。
- `desktop-gpui/src/notification_center.rs` + `desktop-gpui/Cargo.toml`（`windows 0.57` `Data_Xml_Dom` + `UI_Notifications`）+ `desktop-gpui/src/app.rs`：通知分级（完成 / 失败 / 等待确认 / 定时任务）+ Windows WinRT Toast，失败只记日志；4 个单测。
- `omp-core/src/control_mcp.rs` + `desktop-gpui/src/main.rs`：应用控制 MCP stdio 入口（`control mcp [--no-start]`）：75 项能力（69 项可用）映射为 `omp_*` 工具，JSON-RPC 2.0（initialize 协议协商 / ping / tools/list / tools/call），转发到同一控制传输层；6 个单测；二进制实测 initialize / tools/list / ping / 坏 JSON / 未知工具 / 缺必填参数 / 真实只读调用（`omp_control_status` 连到运行中实例）均正确。
- `docs/25-app-control-contract.md`：新增 §9 MCP stdio 入口（命令、工具名映射、方法、调用语义、客户端配置示例、QA-086 补测要求）。
- `docs/26-omp-feature-integration.md`：字段数 151→155、能力数 72→75；新增桌面自有能力行（应用控制 MCP 入口、检查点/回退、通知中心、快捷键录制、开机自启、外部编辑、审批档位、更新验签、本地模型一键接入）。
- `omp-core/src/local_models.rs` + `omp-core/src/lib.rs` + `desktop-gpui/src/settings/models_view.rs`：本地模型一键接入（探测 Ollama `127.0.0.1:11434/api/tags` 与 LM Studio `127.0.0.1:1234/v1/models`，生成 `ollama` / `lmstudio` 供应商写入 `models.yml`，已有同 id 合并模型并保留既有字段；供应商页「接入 Ollama / 接入 LM Studio」按钮），6 个 core 单测（含 `TcpListener` 桩） + 1 个 UI 渲染断言。
- `desktop-gpui/src/sidebar_view.rs`：`open_dialog_test_window` 关闭桌面会话过滤（`only_desktop_sessions = false`），修复并行全量下 `time_view_shows_project_name_under_title` 偶发会话被过滤。
- `desktop-gpui/src/settings/usage_view.rs`：清理并发改动遗留的 2 条编译警告（`series_color` 未用参数 `p` 改 `_p`、未用 `TestQueryExt` 导入）。
- `desktop-gpui/tests/status_window.rs`：`desktop_session_setting_opens_from_search_and_persists` 去掉依赖页面高度的 -600px 滚动（并发新增 `general.runtime.subagentMaxConcurrency` 字段后页面变长，滚动把 `desktopOnly` 字段滚出视口）。
- `scripts/gpui-perf-baseline.mjs` + `scripts/gpui-perf-baseline.test.mjs` + `scripts/gpui-perf-budget.json` + `docs/perf-baseline.json` + `docs/30-perf-budget.md` + `package.json`（`perf:baseline` / `perf:check`）+ CI `package-test` job：性能基线与体积门禁（release exe 68.9 MiB、zip/setup 23.4 MiB、CLI 冷启动 90ms 中位数；预算 exe ≤76MB、包 ≤26MB、冷启动 ≤3000ms；`--write` 更新基线、`--check` 超预算失败）。

### P1 补齐（2027-01-02，M0–M4）

- M1A 浏览器验证链路：`omp-core/src/external_open.rs`（URL 校验 + 外部打开/资源管理器收敛，非 Windows 显式报错）；`apps.open_url` 能力（能力 76 项）；`transcript_view_tools.rs` 消费 `browser_details`（URL + 打开按钮 + 截图缩略图，本地图片解码 ≤32MiB 魔数校验）；插件页 browser-relay 安装入口（二次确认）。
- M1B 日常控制：插件 doctor/`--fix`（不加载扩展）、后台任务 stop/kill/restart（二次确认）、技能搜索/安装/发布预检、Claude 会话导入（`omp session import-claude`；codex/agy 降级）。
- M2 文件预览与 diff：`omp-core/src/file_edit.rs`（UTF-8 校验、指纹冲突拒绝、选区对话）；文件树文本预览高亮编辑/Ctrl+S/检查点；`.diff` DiffState 标注；`diff_comment` 评论持久化；`checkpoint_store` hunk 级/文件级拒绝与应用（二次确认）。
- M3 工作流与分享：模板库（内置 + 目录覆盖）、运行前参数弹窗、`flow_compose` 侧问生成草稿、分享确认 + `omp share` 链接复制（`extract_share_link`）。
- M4 语音与凭据：系统语音补强（远程隐藏、错误内联、切会话自动停）、Whisper 评估（`docs/32`）、凭据安全评审（`docs/33`）与 `omp secrets` 面板（设置-数据-应用控制页）。
- 文档：`docs/26` 增 P1-C 条目；`docs/manual-qa.json` 新增 QA-092…QA-103（pending 39）；`docs/32-whisper-evaluation.md`、`docs/33-credentials-security-review.md`。

## 4. 未完成内容

### P0：全量测试与 CI 门禁

- 本轮全量 `desktop-gpui --lib` 一次通过；高并发下偶发挂起未再复现，仍需继续观察。
- CI 已加：文档一致性门禁、Rust 警告预算门禁；fmt 因历史未格式化不可直接 blocking，clippy 因 toolchain `profile = "minimal"` 未安装暂不可用。
- 本轮已加：`SHA256SUMS.sig` 验签、开机自启接线。

### 并发阻塞（已解除）

- 上一轮的 `omp-core/src/usage.rs`（`pivot` 4 参数）与 `usage_view.rs` 编译阻塞已由并发会话收口；本轮顺带清理该文件遗留的 2 条编译警告（`series_color` 未用参数 `p` 改 `_p`、未用 `TestQueryExt` 导入）。
- 本轮并发会话又引入并已收口：`SettingsEvent::ModelsChanged`（`on_event` 空分支，事件未转发给 `app.rs` 订阅者，工作台模型选择器刷新可能不触发，需并发方确认）；`models_view.rs` 供应商/模型拖动排序；`workbench.rs` `scan_pending` 重构；`general.runtime.subagentMaxConcurrency` 字段（由 `workspace.ompConfig.taskConcurrency` 迁移，字段总数仍 155）与设置页滑块。顺带清理并发遗留的 2 条警告（`models_view.rs` 未用 `StatefulInteractiveElement` 导入、`workbench.rs` 死函数 `pending_plan_anchor`）。
- 并行全量下 `queue_panel_renders_icon_actions_without_reorder_buttons` 偶发缺 `queue-drag-{id}`（单跑与复跑均通过，未定位根因，疑似 gpui 观察表与高负载时序）。

### P1：结构治理与平台策略落地

- 4 个巨型文件拆分（`workbench.rs` 13,906 行、`sidebar_view.rs` 10,862 行、`transcript_view.rs` 6,699 行、`session_actor.rs` 6,582 行）。
- 非 Windows 分支的显式 `Err("当前平台暂不支持")`（当前仅文档声明 Windows-only）。
- 更新验签剩余：Authenticode 代码签名、升级失败回滚测试；发布脚本签名已就绪（私钥需在发布机配置）。
- 阶段 1 信任闭环已落地：检查点/回退 + 按轮 diff（`checkpoint_store.rs` + 变更胶囊弹层）；限制：仅 Git 工作区，bash 间接写入不在会话账本内的文件不覆盖，Toast AUMID 未注册时系统可能不显示。
- 阶段 2 日常体验已落地：通知中心（WinRT Toast + 提示音/闪烁）、快捷键录制、开机自启。
- 阶段 1 剩余：Windows 沙箱（受限执行/命令白名单）、按轮 diff 的逐行评论注入（当前仅查看 + 回退）。
- 阶段 3 已落地本地模型一键接入：`omp-core/src/local_models.rs`（Ollama `127.0.0.1:11434/api/tags` / LM Studio `127.0.0.1:1234/v1/models` 探测，写 `models.yml`，已有同 id 合并模型并保留 apiKey）+ `settings/models_view.rs` 供应商页「接入 Ollama / 接入 LM Studio」按钮；6 个 core 单测 + 1 个 UI 渲染断言。

### P2：功能收口

- 影子验收 5 条 MVP、真机 QA pending/blocked 收口、远程能力范围冻结、文档证据治理。

## 5. 建议接续顺序

1. 落地 P1 剩余：错误处理收敛、上帝文件按职责拆分；警告预算逐项下调（`node scripts/check-rust-warnings.mjs --update`）；非 Windows 分支显式失败暂缓（CI 仅 Windows，改后无法编译验证，需 Linux/macOS runner 或本地交叉检查）。
2. 阶段 1 信任闭环剩余：Windows 沙箱（受限执行/命令白名单）、按轮 diff 逐行评论注入；真机验证检查点快照/回退、Toast 显示与 `control mcp` 写能力确认弹窗。
3. 性能预算未自动化项：UI 冷启动到可交互、空闲内存、1000 条消息会话、10 MB 工具输出、10 会话并发（需真实启动窗口的基准，见 `docs/30-perf-budget.md`）；体积目标 exe < 55 MB、包 < 20 MB（`lto = "fat"`/`opt-level = "z"`/特性裁剪）。
4. 按 `docs/28-gpui-optimization-plan.md` 推进发布安全剩余项（Authenticode、回滚测试）、统一 Agent 面板与 P2。
5. 真机验证本地模型接入（Ollama / LM Studio 实机探测与保存）与并发会话的 `ModelsChanged` 转发语义。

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

- 工作树有本轮未提交改动；禁止 `git stash` / `reset --hard`，提交按路径筛选。
- `transcript_view.rs`、`transcript_store.rs`、`session_actor.rs` 改动前先确认没有并行写者。
- 不覆盖用户真实配置；验收使用隔离目录与夹具。
- 不修改 `docs/15-manual-qa.md` 生成内容；用 `pnpm test:manual:sync`。
- sccache 端口被 Windows 端口排除占用时，用 `RUSTC_WRAPPER=` 跑 cargo。
