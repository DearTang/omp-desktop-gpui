# 26 · omp 功能集成对照（omp 19.9.0 基线）

> 用途：以 omp 19.9.0 的完整功能面为基线，对照 GPUI 版 OMP Desktop 的集成现状，给出集成建议。
> 基线来源：本机 `omp 19.9.0` 的 `omp --help`、安装包 `@oh-my-pi/pi-coding-agent` 源码（`src/commands/`、`src/slash-commands/`、`src/modes/rpc/rpc-types.ts`、`src/tools/`）与 `CHANGELOG.md`（19.8.0 → 19.9.0）。
> 相关：[24 RPC 兼容与能力缺口台账](./24-rpc-compat.md)、[23 迁移工作法](./23-gpui-migration-method.md)、[25 应用控制接口契约](./25-app-control-contract.md)。
> 复核：见文末 §13。

## 1. 判定口径

| 状态 | 含义 |
| --- | --- |
| 已集成 | GPUI 有专用 UI/入口且已接线，或桌面自有等价实现 |
| 部分集成 | 协议/斜杠透传可用但无专用 UI，或只有部分入口（含已登记降级） |
| 未集成 | omp 有且协议支持，桌面无入口 |
| 不适用 | 终端专属/开发基准命令（bench、gallery、play、render、spot 等），不计缺口 |

每条结论附代码落点或 RPC 命令名作证据；`docs/gpui-feature-status.json` 是 Tauri 源文件维度台账（411 文件），不是 omp 功能台账，本报告不修改它。

## 2. 概览

omp 19.9.0 功能面规模：

| 面 | 数量 | 来源 |
| --- | ---: | --- |
| CLI 子命令 | 61 | `omp --help` |
| 启动 flags | ~79 | `omp --help` |
| 内置工具（默认） | 16 | `omp --help` Built-in Tools |
| 可选工具（默认关） | 14 | `omp --help` Optional |
| slash 命令（含别名/子命令条目） | ~99 | `src/slash-commands/builtin-*.ts` |
| RPC 命令 | 80 | `src/modes/rpc/rpc-types.ts` `RpcCommand` union |
| 输出模式 | 5 | `--mode text/json/rpc/acp/rpc-ui`（桌面用 `rpc-ui`） |
| 扩展点 | extensions / plugins / skills / MCP / LSP / subagents / settings | `src/`、`~/.omp/agent` |

GPUI 侧已接的面：`omp-core/src` 60+ 模块、`desktop-gpui/src` 80+ 模块、设置中心 6 域 35 页 155 字段、应用控制 76 项能力（`docs/app-control/capabilities.json`）、主窗动作 48 个（`app_ui_actions.rs`）。

## 3. 会话与消息

| 功能 | omp 入口 | 状态 | 证据 / 落点 |
| --- | --- | --- | --- |
| 发送提示词（含图片、`streamingBehavior`） | RPC `prompt` | 已集成 | `desktop-gpui/src/session_actor.rs:1637`、`workbench.rs::submit_message` |
| steer / follow_up 队列 | RPC `steer`/`follow_up`、`prompt.streamingBehavior` | 已集成 | `session_actor.rs:2246`、`queue_panel.rs`、`queue_consolidation.rs` |
| 中止 / 中止并发送 | RPC `abort`/`abort_and_prompt` | 已集成 | `session_actor.rs:2306`、`Command::Stop` |
| 中止 bash / 中止重试 | RPC `abort_bash`/`abort_retry` | 已集成 | `session_actor.rs:2335,3242`、`transcript_status_bar.rs` |
| 中止并恢复服务端队列 | RPC `abort_and_restore_queue` | 已集成 | `session_actor.rs:2334` |
| 原生队列移除 / 提升 | RPC `remove_queued_message`/`promote_queued_message` | 已集成 | `queue_panel.rs` 原生行（非 live）提供移除/提前按钮，发 RPC（`workbench.rs::remove_native_queued/promote_native_queued`）；本地队列 + `abort_and_restore_queue` 路径保留 |
| 侧问 btw | RPC `btw`/`btw_cancel`/`get_btw_history` | 已集成 | `btw_dialog.rs`、`session_actor.rs` |
| 目标 goal | RPC `goal`、事件 `goal_updated` | 已集成 | `goal_dialog.rs`、`session_actor.rs:2491` |
| 计划模式 plan | slash `/plan`、`get_state.planModeEnabled` | 已集成 | 规划档与 `/plan` 合并（`planModeMinVersion` 19.8.3+）：档位切换经 `session_actor::Command::SetPlanMode` 发 `/plan on|off`，待确认计划自动进入规划、审批后退出并恢复原档位；旧引擎退回 `DIRECTIVE_PLAN` 前缀；`transcript_status_bar.rs` 不再有独立「计划模式」按钮；`plan_detect.rs`、`session_plan.rs` 计划卡片 |
| 压缩 / 交接 | RPC `compact`/`handoff` | 已集成 | `session_panels.rs:847,875`、`context_guard.rs` |
| 清空上下文 | RPC `clear_context`（≥19.4.1 门控） | 已集成 | `session_panels.rs:631`、`workbench.rs:5128` |
| 历史分页 | RPC `get_messages_page` | 已集成 | `session_actor.rs`、`session_transcript.rs` |
| 会话树 / 导航 | RPC `get_tree`/`navigate_tree`/`get_branch_messages` | 已集成 | 历史问题面板打开时发 `get_tree`（`workbench.rs::request_question_tree`）；「从此问题开新分支」与用户消息「撤回」均走 `navigate_tree`（`workbench.rs::navigate_tree_from_entry`，老 omp 回退 `fork`）；`get_branch_messages` 提供 user 消息 → entryId 映射；最新一条用户消息「撤回并添加闲时」先撤回成功再写入闲时任务 |
| 重命名 | RPC `set_session_name` | 已集成 | `session_actor.rs:2391`、`session_namer.rs` |
| 导出 HTML | RPC `export_html` | 已集成 | 应用控制 `sessions.active.export_html`（`app_ui_actions.rs:392`，需 `outputPath`）；命令面板「导出会话 HTML」→ `workbench.rs::export_active_session_html`（省略 `outputPath` 由 omp 取默认文件名，成功路径复制到剪贴板）；顶栏「导出会话」仍只复制会话 jsonl（`workbench.rs:4841`） |
| 分享（加密链接） | slash `/share`、CLI `omp share` | 部分集成 | `/share` 已由 omp ACP 内置命令实现，可经斜杠透传由引擎回传链接；顶栏「分享」仅复制会话 jsonl（`workbench.rs:4872`），无专用加密链接按钮与 gist 选项 |
| 删除 / 归档 / 置顶 | 桌面自有 | 已集成 | `sidebar_actions.rs`、`sidebar_state.rs` |
| 恢复 / 继续 | CLI `--resume` | 已集成 | `agent.rs:858`、`sidebar_view.rs` |
| fork / `--restore` / `--from-claude\|codex\|agy` | CLI | 部分集成 | RPC `fork` 已通（主窗动作 `sessions.active.fork` 与历史问题面板分支）；`--restore` 经命令面板「恢复上次中断」下发（`agent.rs` 受 `--help` 探测门控，不支持退 `--resume`）；`--from-claude\|codex\|agy` 未接 |

## 4. 模型与思考

| 功能 | omp 入口 | 状态 | 证据 / 落点 |
| --- | --- | --- | --- |
| 模型列表 / 切换 | RPC `get_available_models`/`set_model`、CLI `omp models` | 已集成 | `model_picker.rs`、`model_catalog.rs:975`、`session_actor.rs:1809` |
| 思考等级 | RPC `set_thinking_level`、`get_state.thinkingLevels` | 已集成 | `session_actor.rs:2275,2514`、`model_catalog.rs` |
| fast / slow 模式 | RPC `set_fast_mode`/`set_slow_mode` | 已集成 | `session_actor.rs:2559` |
| 模型循环 cycle | RPC `cycle_model`/`cycle_thinking_level` | 未集成 | 直接 `set_*`，未用 cycle |
| 模型预设 | slash `/modelpreset`、CLI `--preset`、`get_state` 19.9.0 新字段 | 已集成 | `session_transcript.rs` 解析 `modelPresets`；模型选择器展示预设并切换/「管理预设…」弹窗（保存/删除，`model_preset_dialog.rs`）；`--preset` 启动参数未用 |
| 供应商 / 模型配置 | 桌面读写 `models.yml` | 已集成 | `settings/models_view.rs`、`omp_config.rs`、`model_discovery.rs` |
| 本地模型一键接入 | 桌面自有 | 已集成 | `omp-core/src/local_models.rs`（探测 Ollama `127.0.0.1:11434/api/tags` 与 LM Studio `127.0.0.1:1234/v1/models`，生成 `ollama` / `lmstudio` 供应商写入 `models.yml`，已有同 id 时合并模型、保留既有字段）+ `settings/models_view.rs` 供应商页「接入 Ollama / 接入 LM Studio」按钮 |
| 模型健康检查 | 桌面自有 | 已集成 | `model_health.rs` |
| 用量限制 | `get_state.usageLimit` | 已集成 | `transcript_status_bar.rs`、`quota_store.rs` |
| 费用上限 | CLI `--max-cost` | 已集成 | `agent.rs:878` |
| advisor | 事件 `advisor_catchup_*`、slash `/advisor` | 部分集成 | `session_transcript.rs:605` 订阅；斜杠透传 |

## 5. 工具与终端

| 功能 | omp 入口 | 状态 | 证据 / 落点 |
| --- | --- | --- | --- |
| 内置工具 16（read/edit/write/bash/grep/glob/find/eval/task/wait/todo/ask/web_search/lsp/ast_edit/debug） | 引擎内建 | 已集成（桌面渲染/审批） | `transcript_view.rs:1860` `tool_category_of`、`approval_overlay.rs`、`ui_request_dialog.rs`、`set_ask_dialog`（`session_actor.rs:1814`） |
| 可选工具 14（ast_grep/github/gitlab/checkpoint/rewind/context_notes/new_context/retain/recall/reflect/memory_edit/learn/manage_skill/security_scan） | 引擎内建 | 部分集成 | 通用工具卡片渲染；无专用 UI（checkpoint/rewind 无界面）；memory 工具名在 `agent.rs:93` |
| eval 内 browser / computer | eval prelude | 已集成 | `session_transcript.rs` 解析 `browser_details`；`transcript_view_tools.rs` 展示截图缩略图与「在浏览器打开」；外部打开统一走 `omp-core/src/external_open.rs`（仅 http/https）；`apps.open_url` 控制能力；设置-插件页 browser-relay 安装入口（不内嵌网页预览） |
| 终端 PTY | 桌面自有 | 已集成 | `pty.rs`、`terminal_dock.rs`、`terminal_emulator.rs` |
| 文件树 / 预览 | 桌面自有 | 已集成 | `file_tree_panel.rs` |
| Git 面板 | CLI `omp git` / git | 已集成 | `git_ops.rs`、`git_panel.rs`、`git_dialog.rs` |
| worktree | CLI `omp worktree` / git | 已集成 | `project_ops.rs`、`worktree_owners.rs` |
| 审批档位 | CLI `--approval-mode` / `--config` | 已集成 | `approval_overlay.rs`（走 `--config` overlay） |
| 扩展 UI 六类弹窗 | RPC `extension_ui_request`/`extension_ui_response` | 已集成 | `ui_request.rs`、`ui_request_dialog.rs` |
| 扩展状态卡 / 挂件 | RPC | 已集成 | `extension_widgets.rs` |
| 子智能体 | RPC `get_subagents`/`cancel_subagent`/`steer_subagent`/`get_subagent_messages`、事件 `subagent_*` | 已集成 | `agent_panels.rs`、`session_actor.rs` |
| 后台任务 / `omp ps` | CLI `omp ps`、slash `/jobs` | 已集成 | `perf.rs` 用 `omp ps --all --plain --json` 做性能面板；命令面板「后台任务 / 服务」打开 daemon 单元列表（`jobs_panel.rs`），逐单元停止/重启/终止（二次确认，project scope 带 `--dir`，`perf::control_daemon_unit`）；`/jobs` 斜杠仍由引擎处理 |
| 媒体生成 `media.*`（19.9.0） | eval `media.*` | 部分集成 | `transcript_view.rs::tool_category_of` 归 `ToolCategory::Media`（图标/动词/摘要键）；生成能力由引擎 eval 提供 |
| 听写 `dictation_*` | RPC `dictation_start/stop`、事件 `dictation_*` | 部分集成（降级） | 用系统 Speech（`welcome_view.rs`）；docs/23 §6 降级登记 |
| TTS / `omp say` | CLI | 未集成 | 无引用 |
| 安全扫描 security_scan / `/security` | 工具、slash | 部分集成 | 仅斜杠透传；无专用 UI |
| DAP debug | 工具 | 部分集成 | 工具卡片渲染；无调试 UI |
| 会话计划落盘 | 桌面自有 | 已集成 | `session_plan.rs` |

## 6. 扩展、插件、技能与 MCP/LSP

| 功能 | omp 入口 | 状态 | 证据 / 落点 |
| --- | --- | --- | --- |
| 插件列表 / 启停 / 市场源 | 桌面读 `~/.omp/plugins` | 已集成 | `plugin_market.rs`、`settings/extensions_view.rs` |
| 插件安装 / 卸载 / doctor | CLI `omp plugin` | 已集成 | `extensions_view.rs` PluginsPanel 安装/卸载（确认后后台 `omp plugin install|uninstall`）；`doctor --json` 展示 + `--fix` 二次确认（不加载扩展代码，`plugin_market::parse_plugin_doctor`） |
| 技能列表 / 删除 / 市场 | 桌面读 | 已集成 | `skill_market.rs`、`settings/extensions_view.rs` |
| 技能安装 / 发布 | CLI `omp skill` | 已集成 | SkillsPanel「从注册表安装」（后台 `omp skill install -g -y <spec>`）；注册表搜索（`omp skill search --json`，`skill_market::parse_skill_search`）；发布预检（`--dry-run`）→ 二次确认发布，缺 token 明示 |
| MCP 配置读写 | 桌面读写 `mcp.json` | 已集成 | `mcp_config.rs`、`settings/extensions_view.rs` |
| MCP 会话级开关 / 热重载 | overlay + `/mcp reload` | 已集成 | `mcp_pending.rs` 待应用表 + 1s 轮询空闲；`workbench.rs::drain_pending_mcp` 按 `liveMcpReloadMinVersion`（19.9.0）判定：满足发 `/mcp reload`，旧版退回 `--resume` 重启 |
| 扩展 / hooks 发现 | omp 启动加载 | 部分集成 | `capabilities.rs` 读插件/agent 定义；无 hooks 管理 UI |
| LSP | 引擎内建 | 已集成（引擎侧） | `--no-lsp` 用于 lean/oneshot/namer（`session_actor.rs:3807`）；无 LSP UI（正常） |
| 子代理定义 / `omp agents unpack` | CLI | 部分集成 | `capabilities.rs` 列名称；无 unpack UI |
| 工作流 / 流程库 | 桌面自有 + `/workflows` | 已集成 | `flow_library.rs`、`workflow_dag.rs`、`flow_panel.rs` |
| 专家团 | 桌面自有 | 已集成 | `expert_teams.rs` |
| 定时任务 | 桌面自有 | 已集成 | `management.rs`、`sidebar_view.rs` |

## 7. 记忆、提示词与人格

| 功能 | omp 入口 | 状态 | 证据 / 落点 |
| --- | --- | --- | --- |
| 提示词管理 | 桌面 | 已集成 | `prompt_data.rs`、`settings/prompts_view.rs` |
| 人格 | 桌面 | 已集成 | `prompt_data.rs`、`session_prompt.rs` |
| 会话记忆 / 路径护栏 | 桌面 | 已集成 | `memories_panel.rs`、`path_guard.rs`、`guard_injection.rs` |
| 上下文文件（AGENTS.md 等） | 桌面 | 已集成 | `context_files.rs`、`settings/context_view.rs` |
| 长期记忆 memory 工具 / `/memory` | 工具、slash | 部分集成 | `agent.rs:93` 工具名处理；无专用管理 UI |

## 8. 协作、远程与分享

| 功能 | omp 入口 | 状态 | 证据 / 落点 |
| --- | --- | --- | --- |
| 跨项目协作会话 | 扩展桥 | 已集成（未影子验收） | `cross_session.rs`、`cross_session_bridge.rs` |
| 远程主机 SSH | 桌面自有 | 已集成 | `remote_host.rs`、`home_dialogs.rs` |
| 远程访问 relay | relay | 部分集成（降级） | `remote_access.rs` 只读；docs/23 §6 |
| 会话同步 pack/unpack | CLI `omp session pack\|unpack` | 部分集成 | `session_sync.rs`；主窗动作 `sessions.sync.configure/remote_list/push_project/pull` 已接通（`app_ui_actions.rs`；`configure` 仅持久化配置、无后台定时推送） |
| 运行中会话面板 | 桌面自有 | 已集成 | `live_sessions.rs` |
| `/live` / `omp stream` / `omp collab` / `omp join` / `omp clip` | CLI/slash | 未集成 | 无引用 |
| 应用控制接口 | 桌面自有 | 已集成 | `control.rs`、`control_http.rs`、`control_store.rs`、`app_control.rs`、`app_control_dialog.rs`；能力 76 项（`docs/app-control/capabilities.json`）；主窗动作 48 个全部接通（`sessions.active.branch/fork` 走 RPC `branch`/`fork` 并刷新状态；`sessions.sync.*` 调 `session_sync`，`configure` 仅持久化自动同步配置、无后台定时推送） |
| 应用控制 MCP 入口 | 桌面自有 | 已集成 | `omp-core/src/control_mcp.rs` + `desktop-gpui/src/main.rs`（`control mcp [--no-start]`）：76 项能力映射为 `omp_*` 工具，JSON-RPC 2.0 stdio（initialize / ping / tools/list / tools/call），转发到同一控制传输层，权限/确认/审计/作业不变 |
| 按轮检查点 / 回退 | 桌面自有 | 已集成 | `omp-core/src/checkpoint_store.rs`（每轮发送提示前快照工作区脏文件 + HEAD 基线，回退/统一差异）、`desktop-gpui/src/session_changes_pill.rs`（弹层列检查点：查看本轮 diff / 回退到此处，二次确认）；仅 Git 工作区，bash 间接写入不在账本内的文件不覆盖 |
| 通知中心 | 桌面自有 | 已集成 | `desktop-gpui/src/notification_center.rs`（完成 / 失败 / 等待确认 / 定时任务分级，Windows WinRT Toast + 既有提示音与窗口闪烁；`done_notice_enabled` 开关，AUMID 未注册时 Toast 可能不显示，失败只记日志） |
| 全局快捷键录制 | 桌面自有 | 已集成 | `desktop-gpui/src/shortcut_keys.rs`、`settings/{state,view,general_view}.rs`（点击设置项录制、Esc 取消、非法格式拒绝、全局按设置匹配；默认 Ctrl+N / Ctrl+K / Ctrl+= / Ctrl+- / Ctrl+0） |
| 开机自启动 | 桌面自有 | 已集成 | `omp-core/src/autostart.rs`（`HKCU\...\Run`，标准 `"<exe>" --autostart`，启动自愈，构建目录拒绝写入） |
| 文件预览外部编辑 | 桌面自有 | 已集成 | `file_tree_panel.rs` 预览头部「用默认程序打开」「用 VS Code 打开」（`code -g <path>`） |
| 文件预览增强 | 桌面自有 | 已集成 | `file_tree_panel.rs` 文本用 `Editor` 语法高亮（`syntax-rust/typescript/javascript/python/toml/bash/markdown/diff`）；显式编辑模式 + Ctrl+S 保存（`omp-core/src/file_edit.rs` 严格 UTF-8、mtime+size+hash 冲突拒绝、保存前检查点）；选中代码对话（`selection_prompt` → `focus_draft`）；`.diff` 文件用 kit `Diff` 组件渲染 + 行注释槽填草稿；Git 面板评论按会话持久化（`diff_comment::load/save_comments`） |
| 检查点 hunk 合并 | 桌面自有 | 已集成（核心算法） | `checkpoint_store::hunk_count/apply_selected_hunks/apply_hunks_to_file`（按块取新/旧侧写回，索引越界与路径越界拒绝）；UI 逐块接受/拒绝按钮尚未接线 |
| 审批档位显性化 | 桌面自有 | 已集成 | `transcript_status_bar.rs` 状态条 `transcript-safety-chip`（逐项确认 / 编辑自动 / 完全访问，完全访问用风险色） |
| 更新包验签 | 桌面自有 | 已集成 | `omp-core/src/app_update.rs` + `omp-core/update_pubkey.txt`（`SHA256SUMS.sig` ed25519，先验签再比哈希，fail-closed）；发布脚本 `scripts/publish-gitee-release.mjs` 生成 `.sig` |

## 9. 统计、运维与设置

| 功能 | omp 入口 | 状态 | 证据 / 落点 |
| --- | --- | --- | --- |
| 设置中心 | 桌面 | 已集成 | `desktop-gpui/src/settings/*`（6 域 35 页 155 字段） |
| omp 配置 config.yml | 桌面 | 已集成 | `omp_config.rs`、`settings/*` |
| 用量 / 统计 | 桌面 | 已集成 | `quota_store.rs`、`session_stats.rs`、`settings/usage_view.rs`、`usage.rs` |
| omp 安装 / 更新 | CLI `omp update`/`--version` | 已集成 | `omp_env.rs:642,666`、`app_update.rs` |
| `omp gc` | CLI | 已集成 | `omp_env.rs:2739`、`settings/data_view.rs` |
| `omp ps` | CLI | 部分集成 | `perf.rs:239` |
| `omp models` | CLI | 已集成 | `model_catalog.rs:975` |
| `omp session lease` | CLI | 已集成 | `session_files.rs:422` |
| 遥测 | 桌面 | 已集成 | `telemetry.rs`、`telemetry_v2.rs`、`telemetry_sink.rs` |
| 日志 / 脱敏 | 桌面 | 已集成 | `logging.rs`、`redact.rs` |
| 命令面板 / 历史问题 / 提示历史 | 桌面 | 已集成 | `command_palette.rs`、`question_history.rs`、`prompt_history.rs` |
| 桌面数据迁移 | 桌面 | 已集成 | `desktop_transfer.rs`、`desktop_sessions.rs` |
| 真机 QA 元数据 | 桌面 | 已集成 | `manual_qa_runtime.rs` |
| `omp auth`（凭据导出/导入） | CLI | 部分集成（宿主层） | `omp_env::omp_auth_export_to_file_sync` / `omp_auth_import_from_file_sync` / `parse_auth_export`（stderr 告警与 stdout JSON 分通道）；无 UI 入口（凭据弹窗文件被 CC Safety Net 拦截） |
| `omp login` | CLI | 部分集成 | `settings/models_view.rs:2753` 调 `get_login_providers`/`get_logout_accounts`；`login_capture.rs` 档案 |
| `omp secrets` | CLI | 部分集成（宿主层） | `omp_env::omp_secrets_list_sync` / `omp_secrets_add_sync`（值经 stdin）/ `omp_secrets_remove_sync` / `parse_secrets_list`；无 UI 入口（同上） |
| `omp mv` / `omp session transfer` | CLI | 未集成 | 无引用 |
| `omp commit` | CLI | 部分集成 | `git_panel.rs` 有提交；未用 `omp commit` 生成消息 |

## 10. CLI 子命令对照（61 个）

- **已集成 / 桌面等价实现（9）**：`config`（设置中心 + `omp_config.rs`）、`gc`、`models`、`session`（lease/pack/unpack/桌面会话索引）、`ssh`（`remote_host.rs`）、`stats`、`update`、`usage`、`worktree`（`project_ops.rs` 直接 git worktree）。
- **部分集成（11）**：`agents`（名称发现）、`login`（登录方式查询 + 捕获档案）、`plugin`（清单/启停 + CLI 安装/卸载）、`skill`（清单/市场读 + CLI 注册表安装）、`ps`（`perf.rs` + 后台任务面板）、`commit`、`install`（同 `plugin install`）、`share`（顶栏仅复制文件；`/share` 斜杠透传）、`setup`、`git`（自有 Git 面板，未用 `omp git` TUI）、`browser-relay`（浏览器预览降级）。
- **未集成（14）**：`anonymize`、`auth`、`clip`、`collab`、`join`、`mv`、`say`、`secrets`、`search`、`stream`、`token`、`tiny-models`、`images`、`grievances`。
- **不适用（终端专属/开发基准，27）**：`acp`、`bash`、`bench`、`cleanse`、`completions`、`compress`、`debug`、`dry-balance`、`find`、`gallery`、`grep`、`if-bench`、`play`、`predict`、`read`、`render`、`render-system`、`sh`、`shell`、`size-bench`、`spot`、`toks`、`ttsr`、`wm-bench`、`zsh`、`auth-broker`、`auth-gateway`。

## 11. 启动参数对照

- **已用（23）**：`--mode`（`rpc-ui`/`rpc`）、`--cwd`、`--add-dir`、`--model`、`--resume`、`--restore`（命令面板「恢复上次中断」）、`--untrusted-project`（设置 `general.runtime.untrustedProject`）、`--thinking`、`--max-cost`、`--config`、`--append-system-prompt`、`--tools`、`--profile`（远程）、`--no-session`、`--no-title`、`--no-tools`、`--no-skills`、`--no-extensions`、`--no-lsp`、`--no-rules`、`--no-context-files`、`--help`/`--version`（探测）。
- **未用（按 19.9.0 `--help` 与 CHANGELOG）**：`--goal`、`--preset`、`--prewalk`/`--no-prewalk`/`--prewalk-into`、`--plan-yolo`/`--plan-yolo-into`、`--fork`（等价已由 RPC `fork` 提供）、`--from-claude`/`--from-codex`/`--from-agy`（终端交互选择器 `loadSessionPicker({foreign:true})`，RPC/桌面启动无法交互 → 不适用，需独立导入 UI）、`--session-dir`、`--session-id`、`--no-judge`、`--no-spotlight`、`--offline`、`--no-pty`、`--service-tier`、`--hide-thinking`、`--advisor`、`--wait-async`、`--external-thinking`、`--hook`、`-e/--extension`、`--trusted-extension`、`--plugin-dir`、`--skills`、`--skill`、`--only-mcp`、`--export`（等价已由 RPC `export_html` 提供）、`--output-schema`/`--output-schema-mode`、`--max-time`、`--warn-cost`、`--auto-approve`、`--approval-mode`（有意不用，改走 `--config` overlay）、`--system-prompt`/`--system-prompt-template`、`--agent-name`、`--allow-home`、`--alias`、`--print`/`-p`、`--continue`/`-c`、`--models`、`--mode json/acp`。

## 12. 19.8.0 → 19.9.0 变更与兼容性

- **19.9.0 破坏性变更**：媒体生成改走 eval：`generate_image`/`tts` 工具被 `media.image.gen`/`media.image.edit`/`media.speech.speak` 取代；设置 `generate_image.enabled`/`speechgen.enabled` → `media.enabled`（默认 `true`）；移除 `imageGenTool` 等公开导出。
  - 已 grep 确认 GPUI Rust 代码与 `settings-fields.json` 未引用 `generate_image`/`tts`/`speechgen`/`steeringTarget`；`media.*` 已映射到 `ToolCategory::Media`。
- **19.9.0 新增 RPC 能力（已消费）**：`get_context_breakdown`（按 `/context` 分类 token 用量）、`get_state` 与 subagent progress 的 `compactionBoundaries`、`get_state` 的已保存模型预设与 active preset。`media.job.*`（eval 内）由引擎内部处理。
- **19.8.16**：扩展审批 API（`ctx.getApprovalMode()`、`tool_call_final`、`tool_approval_requested`、`resolveToolApproval(..., { reason })`）——扩展侧事件，桌面无需改动。
- **19.8.15**：`--untrusted-project`、视频/音频输入、`read recording:transcript`、`/reload` 刷新扩展与 MCP、`steeringTarget` 默认 `steer` → `aside`（GPUI 显式传 `streamingBehavior`，不受影响）。
- **19.8.7**：`/loop` RPC（`get_state.loop`/`loop_updated`）、`/goal` RPC、`todo_updated` 事件、`dictation_levels` 事件。
- **19.8.3**：`/plan` RPC（`/plan on|off|<task>`、`get_state.planModeEnabled`）、`get_state` 新增 `advisorEnabled`/`advisors`/`dictationAvailable`/`extendedContextEnabled`/`computerActive`/`fastModeSupported`、`handoff local:true`。
- **桌面兼容结论**：无桌面兼容阻断；`apply_state_snapshot` 对未知字段容错（`session_transcript.rs:863`）。

## 13. 集成建议

### P0（已落地 · 2026-12-31）

1. **模型预设（已完成）**：`Transcript::model_presets` 解析 `get_state.modelPresets`；模型选择器展示预设并切换（`/modelpreset switch <name>`）。模型设置页属供应商配置面板，无会话上下文，未展示 active 预设。
2. **上下文分类用量（已完成）**：上下文面板发 `get_context_breakdown` 渲染分类（`session_panels.rs::ContextBreakdown`、`workbench.rs::refresh_context_sources`）；`compactionBoundaries` 在状态条上下文条上标阈值/预演位置（`transcript_status_bar.rs`）。
3. **计划模式开关（已完成）**：规划档即引擎 plan mode——切到「规划」发 `/plan on`、离开发 `/plan off`（`session_actor.rs::Command::SetPlanMode`）；待确认计划自动进入规划，审批（计划卡「按计划执行」/打字批准/引擎 plan 审批弹窗）后自动退出并恢复原档位；`omp-recommended.json::planModeMinVersion`（19.8.3）门控，旧引擎退回提示词前缀 + always-ask。原状态条独立按钮已移除。
4. **`liveMcpReloadMinVersion`（已完成）**：`omp-recommended.json` 加键、`omp_env::live_mcp_reload_min_version()` 暴露；`workbench.rs::drain_pending_mcp` 按当前 omp 版本判定，满足时发 `/mcp reload`，旧版退回 `--resume` 重启。
5. **主窗动作接通（已完成）**：`app_ui_actions.rs` 接通 `sessions.active.branch/fork`（RPC `branch`/`fork`，成功后刷新 `get_state` 与统计）与 `sessions.sync.configure/remote_list/push_project/pull`（调 `session_sync`；`push_project` 按 cwd 聚合、租约跳过运行中会话；`configure` 仅持久化配置，无后台定时推送）。
6. **`media.*` 工具分类（已完成）**：`transcript_view.rs::tool_category_of` 将 `media.*` 归 `ToolCategory::Media`。

### P1-A（已落地 · 2026-12-31）

7. **模型预设管理 UI（已完成）**：模型选择器「管理预设…」打开 `model_preset_dialog.rs`，支持保存当前模型配置为预设、删除预设（透传 `/modelpreset save|delete`，名称校验对齐 omp）。
8. **`/jobs` 后台任务面板（已完成）**：命令面板「后台任务 / 服务」→ `jobs_panel.rs`，后台线程调 `perf::snapshot` 展示 `omp ps` daemon 单元（只读 + 刷新）。
10. **会话树 `get_tree`（已完成）**：历史问题面板打开发 `get_tree`（tag `question-tree`），优先 `parse_tree` 解析、失败回退本地文件；「分支」在有 entry id 时走 RPC `fork{entryId}`，否则保留新建草稿降级。
11. **原生队列操作（已完成）**：`queue_panel.rs` 原生行（非 live）加「移除 / 提前」，发送 `remove_queued_message{message,queue}`、`promote_queued_message{message}`。
16. **`--restore`（已完成，部分）**：`AgentStartOptions.restore` + `agent.rs` 下发 `--restore`（`--help` 探测，不支持退 `--resume` 并记降级）；命令面板「恢复上次中断」调用 `workbench.rs::restore_active_session`。`--from-claude|codex|agy` 未接。
17. **`--untrusted-project` 安全模式（已完成）**：设置中心 `general.runtime.untrustedProject`（设置字段 150→151）；`AgentStartOptions.untrusted_project` + `agent.rs` 本地会话按探测下发 `--untrusted-project`；`session_actor.rs` 打开会话时读取设置。

### P1-B（部分落地 · 2026-12-31）

12. **导出 HTML（已完成）**：命令面板「导出会话 HTML」→ RPC `export_html`（`workbench.rs::export_active_session_html`，成功路径复制到剪贴板）。**分享加密链接（已完成）**：顶栏「分享」先弹确认框（说明上传到 omp 分享服务与持有链接者可访问），确认后后台 `omp share <会话文件>`，`session_files::extract_share_link` 提取链接并复制到剪贴板；失败明确报错、不回退复制 jsonl；`--gist` 不做。
14. **插件/技能安装卸载（已完成）**：`extensions_view.rs` PluginsPanel 安装输入 + 逐插件卸载（确认后后台 `omp plugin install|uninstall`）；SkillsPanel「从注册表安装」（后台 `omp skill install -g -y`）；CLI 经 `omp-core/src/omp_env.rs::omp_cli_run_sync`（固定子命令 argv，不经 shell）。插件 `doctor --json` 与 `--fix`（二次确认、不加载扩展代码）、技能注册表搜索与发布预检/确认已接。
16b. **`--from-claude|codex|agy`（Claude 导入已接，codex/agy 降级）**：`--from-*` 触发终端交互式会话选择器，RPC/桌面启动无法交互；设置-数据-配置目录页新增「导入外部会话（Claude Code）」，调用非交互的 `omp session import-claude <jsonl> [--cwd]`（`session_files::import_claude_session_sync`）；`--from-codex`/`--from-agy` 无对应非交互子命令（`--no-session`/`--mode rpc` 实测被拒），保持降级登记。
9. **语音输入（系统语音，已补强）**：远程会话隐藏麦克风、识别错误内联展示且按钮可重试、切换会话自动停止听写；本地 Whisper 评估见 `docs/32-whisper-evaluation.md`（未接，需实机基准）；无设置开关（默认开启，避免设置字段门禁牵连）。
13. 远程 relay 接通（docs/23 §6 降级）。
15. **`omp secrets`（已完成 UI）/ `omp auth`（不做）**：设置-数据-应用控制页新增凭据区（`data_view.rs::AppControlPanel`：list 脱敏展示名称/时间与存储位置、add 值经 stdin 提交后清空输入、remove 二次确认、名称字符校验），评审见 `docs/33-credentials-security-review.md`；`omp auth export/import` 产出明文凭据文件，不做。

### P1-C（已落地 · 2027-01-02）

18. **工作流模板库（已完成）**：`flow_library::builtin_workflow_templates`（research / research-summary 带 `topic` 参数）+ `list_workflow_templates`（用户/项目 `workflows/templates/*.json` 覆盖内置）；流程库「从模板新建」按钮预填编辑器。
19. **运行前参数弹窗（已完成）**：`workflow_dag::plan_workflow_run_with_inputs`；有参数的工作流点运行弹参数框，必填校验后确认运行。
20. **从会话生成流程草稿（已完成）**：`omp-core/src/flow_compose.rs`（会话摘要、提示词、回答解析）+ `flow_panel.rs` 侧问（btw）生成，只消费开始后新增的侧问记录；workflow 草稿预填编辑器，skill 草稿提示去技能页。
21. **语音输入补强（已完成）**：远程会话隐藏麦克风、错误内联、切会话自动停；Whisper 评估见 `docs/32-whisper-evaluation.md`。
22. **凭据安全评审与面板（已完成）**：见 `docs/33-credentials-security-review.md` 与第 15 条。

### P2（终端专属/低价值，不建议做）

`bench`、`gallery`、`play`、`render`、`spot` 类基准、`omp say`/TTS、`stream`/`clip`/`/live` 直播、`collab`/`join`、`tiny-models`（`browser-relay` 已在设置-插件页提供安装入口，不内嵌网页预览）。

## 14. 复核命令

```bash
omp --help                                   # CLI 子命令 / flags / 内置工具
omp agents --help
# 安装包源码（本机 bun 全局安装）
#   C:/Users/argus/.bun/install/global/node_modules/@oh-my-pi/pi-coding-agent/src/
#   commands/  slash-commands/builtin-*.ts  modes/rpc/rpc-types.ts  tools/
grep -rn '"get_context_breakdown"\|"compactionBoundaries"\|"liveMcpReloadMinVersion"' omp-core/src desktop-gpui/src
grep -rn 'generate_image\|speechgen\|media\.' omp-core/src desktop-gpui/src desktop-gpui/src/settings/settings-fields.json
node scripts/gen-gpui-feature-inventory.mjs --check
```
