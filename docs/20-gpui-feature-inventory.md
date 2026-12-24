# 20 · GPUI 复刻功能台账（Tauri → GPUI）

> 由 `scripts/gen-gpui-feature-inventory.mjs` 从 Tauri 源码静态生成，**勿手改**。
> 重新生成：`node scripts/gen-gpui-feature-inventory.mjs`；校验是否过期：`--check`。
> 机器数据：`docs/gpui-inventory.json`；人工覆盖登记：`docs/gpui-feature-status.json`（主题文件必须登记，`--check` 会拦住漏登记）。
> 看单个文件交互明细：`node scripts/gen-gpui-feature-inventory.mjs --file <路径>`。

## 1. 概览

| 项 | 数量 |
| --- | ---: |
| Tauri 生产源码文件（src，排除演示页） | 466 |
| 本轮四主题涉及文件（去重） | 110（Vue 81 / TS 模块 29） |
| 模板交互点（@click / @change / @keydown 等） | 768 |
| 文件内引用的 i18n 文案键（去重） | 1501 |
| Tauri 注册命令（src-tauri/src/lib.rs） | 333 |
| 前端可达命令（src 内 invokeCommand / commands.ts 调用） | 321 |
| 注册但前端未引用 | 12 |
| 前端引用但 Rust 未注册 | 0 |

GPUI 覆盖登记（`docs/gpui-feature-status.json`）：

| 状态 | 文件数 |
| --- | ---: |
| 已迁移（`migrated`） | 0 |
| 部分（`partial`） | 73 |
| 未核对/未迁移（`todo`） | 34 |
| 降级登记（`degraded`） | 3 |
| 不适用（`not-applicable`） | 0 |

## 2.1 主页（工作台壳 / 欢迎态 / 项目栏 / 全局弹窗）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/layouts/index.vue` | 482 | 5 | — | 31 | `desktop-gpui/src/workbench.rs` | 部分 | 工作台壳层（项目栏/欢迎态/会话态）已有落点；未影子验收 |
| `src/layouts/components/AppMain/index.vue` | 44 | 0 | — | 0 | `desktop-gpui/src/workbench.rs` | 部分 | 主区壳层已有落点；未影子验收 |
| `src/components/runtime/MainWindowRuntime.vue` | 544 | 0 | `pick_directory` | 43 | — | 未核对/未迁移 | Tauri 运行时桥接/事件转发未迁移，GPUI 使用自有事件循环 |
| `src/components/AppUpdateNotice/index.vue` | 278 | 14 | — | 19 | — | 未核对/未迁移 | 更新提示卡片未迁移；omp-core app_update 已具备数据 |
| `src/components/OmpInstallNotice/index.vue` | 153 | 3 | `app_restart` | 8 | — | 未核对/未迁移 | 安装提示条未迁移 |
| `src/components/OmpInstallGuideDialog/index.vue` | 258 | 5 | `open_url` | 8 | — | 未核对/未迁移 | 安装引导弹窗未迁移 |
| `src/components/AppFeedbackDialog/index.vue` | 388 | 10 | `app_log_dir` `app_log_tail` `diagnostics_preview` `export_diagnostics` `open_in_app` `open_url` | 13 | `desktop-gpui/src/dialogs.rs` | 部分 | DialogKind::Feedback 已实现；未影子验收 |
| `src/components/AppImageViewer.vue` | 641 | 16 | — | 0 | `desktop-gpui/src/transcript_view.rs` | 部分 | 对话流图片灯箱已实现；欢迎态附件查看未核对 |
| `src/components/RemoteAccessDialog/index.vue` | 770 | 20 | `app_log_tail` `remote_set_code` `remote_set_enabled` `remote_snapshot` `remote_update_config` | 10 | `desktop-gpui/src/remote_access.rs` | 部分 | 远程访问面板读取 relay 配置；未影子验收 |
| `src/components/TelemetryConsentDialog.vue` | 107 | 2 | — | 6 | — | 未核对/未迁移 | 遥测同意弹窗未迁移 |
| `src/components/workbench/SearchPalette.vue` | 215 | 3 | `list_session_prompts` `pick_directory` | 13 | `desktop-gpui/src/command_palette.rs` | 部分 | 改为 Ctrl+K 四档命令面板，搜索语义部分覆盖 |
| `src/views/workbench/index.vue` | 2758 | 96 | — | 122 | `desktop-gpui/src/workbench.rs` | 部分 | 工作台总装已有落点；未影子验收 |
| `src/views/workbench/components/QuickPromptBar.vue` | 637 | 7 | — | 14 | — | 未核对/未迁移 | 快捷提示条未迁移 |
| `src/views/workbench/components/LiveSessionsPanel.vue` | 474 | 3 | — | 11 | `desktop-gpui/src/live_sessions.rs` | 部分 | 运行中会话面板已有落点；未影子验收 |
| `src/views/workbench/components/AbnormalSessionsDialog.vue` | 347 | 6 | — | 11 | — | 未核对/未迁移 | 异常会话弹窗未迁移 |
| `src/views/workbench/components/ProjectMenu.vue` | 297 | 6 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 项目右键菜单已对齐；未影子验收 |
| `src/views/workbench/components/RemoteProjectDialog.vue` | 222 | 7 | — | 30 | — | 未核对/未迁移 | 远程项目登记弹窗未迁移 |
| `src/views/workbench/components/RemoteDirPicker.vue` | 121 | 9 | — | 22 | — | 未核对/未迁移 | 远程目录选择器未迁移 |
| `src/views/workbench/components/ProjectTypeBadge.vue` | 53 | 0 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 项目类型徽标已对齐；未影子验收 |
| `src/views/workbench/components/use-workbench-projects.ts` | 375 | 0 | `open_in_app` `pick_directory` | 26 | `desktop-gpui/src/sidebar_model.rs` `desktop-gpui/src/project_ops.rs` | 部分 | 项目元数据/操作部分覆盖；未核对 |
| `src/views/workbench/components/use-workbench-welcome.ts` | 487 | 0 | `git_worktree_create` `list_context_files` `remote_set_enabled` | 28 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/welcome_state.rs` | 部分 | 欢迎态输入/草稿/发送部分覆盖；未影子验收 |
| `src/views/workbench/components/use-workbench-panels.ts` | 279 | 0 | — | 5 | `desktop-gpui/src/session_side_panel.rs` | 部分 | 侧栏开合/宽度持久化已部分对齐；未核对 |
| `src/views/workbench/components/use-workbench-remote.ts` | 314 | 0 | — | 23 | — | 未核对/未迁移 | 远程项目/远程会话流程未迁移 |

## 2.2 新建会话（欢迎态输入卡 / 模型 / 人格 / 模式 / 附件 / 提及）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/views/workbench/index.vue` | 2758 | 96 | — | 122 | `desktop-gpui/src/workbench.rs` | 部分 | 工作台总装已有落点；未影子验收 |
| `src/views/workbench/components/ComposerBar.vue` | 3339 | 48 | — | 55 | `desktop-gpui/src/welcome_view.rs` | 部分 | 欢迎态/会话态输入栏共用渲染；未影子验收 |
| `src/views/workbench/components/ComposerTextarea.vue` | 97 | 0 | — | 0 | `desktop-gpui/src/welcome_view.rs` | 部分 | 自适应行数、IME 守卫已实现；未影子验收 |
| `src/views/workbench/components/ComposerMore.vue` | 211 | 3 | — | 0 | `desktop-gpui/src/compact_menu.rs` | 部分 | 更多菜单由紧凑菜单承担；未影子验收 |
| `src/views/workbench/components/ModelPicker.vue` | 827 | 8 | — | 4 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/model_dialog.rs` | 部分 | 模型胶囊/模型管理弹窗已有落点；未影子验收 |
| `src/views/workbench/components/PersonaChip.vue` | 235 | 3 | — | 11 | `desktop-gpui/src/session_prompt.rs` `desktop-gpui/src/settings/prompts_view.rs` | 部分 | 人格草稿消费/绑定已有；chip UI 未核对 |
| `src/views/workbench/components/GoalChip.vue` | 437 | 7 | — | 0 | `desktop-gpui/src/goal_dialog.rs` `desktop-gpui/src/session_actor.rs` | 部分 | 目标 chip/目标设置已有落点；未影子验收 |
| `src/views/workbench/components/ExpertTeamPicker.vue` | 192 | 2 | `workflow_list_saved` | 1 | — | 未核对/未迁移 | 专家团选择器未迁移 |
| `src/views/workbench/components/SlashCommandMenu.vue` | 360 | 4 | — | 0 | `desktop-gpui/src/welcome_state.rs` | 部分 | 斜杠补全列表已有；菜单 UI 未核对 |
| `src/views/workbench/components/FileMentionMenu.vue` | 204 | 2 | — | 26 | `desktop-gpui/src/welcome_state.rs` | 部分 | 补全含文件项；@ 提及菜单 UI 未核对 |
| `src/views/workbench/components/QuickPromptBar.vue` | 637 | 7 | — | 14 | — | 未核对/未迁移 | 快捷提示条未迁移 |
| `src/views/workbench/components/ProjectMenu.vue` | 297 | 6 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 项目右键菜单已对齐；未影子验收 |
| `src/views/workbench/components/RemoteProjectDialog.vue` | 222 | 7 | — | 30 | — | 未核对/未迁移 | 远程项目登记弹窗未迁移 |
| `src/views/workbench/components/ProjectTypeBadge.vue` | 53 | 0 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 项目类型徽标已对齐；未影子验收 |
| `src/views/workbench/components/composer-extras.ts` | 540 | 0 | `clipboard_file_paths` `read_image_file` | 19 | `desktop-gpui/src/welcome_view.rs` | 部分 | 附件/图片状态部分覆盖；按会话草稿快照未核对 |
| `src/views/workbench/components/composer-more.ts` | 21 | 0 | — | 0 | `desktop-gpui/src/compact_menu.rs` | 部分 | 底栏更多菜单项部分覆盖；未核对全部条目 |
| `src/views/workbench/components/use-workbench-composer.ts` | 488 | 0 | — | 44 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/session_prompt.rs` | 部分 | 输入态/发送/草稿部分覆盖；未影子验收 |
| `src/views/workbench/components/use-workbench-drop.ts` | 81 | 0 | — | 3 | — | 未核对/未迁移 | 文件拖入遮罩与处理未迁移 |
| `src/views/workbench/components/use-workbench-remote.ts` | 314 | 0 | — | 23 | — | 未核对/未迁移 | 远程项目/远程会话流程未迁移 |
| `src/views/workbench/components/use-workbench-sessions.ts` | 1887 | 0 | `pick_directory` `set_mcp_session_override` `set_session_mcp_allowed` | 56 | `desktop-gpui/src/workbench.rs` `desktop-gpui/src/session_actor.rs` | 部分 | 会话创建/切换/事件处理部分覆盖；未影子验收 |
| `src/views/workbench/components/use-text-drag.ts` | 396 | 0 | — | 0 | — | 未核对/未迁移 | 文本拖拽选区行为未迁移 |
| `src/views/workbench/components/use-welcome-dictation.ts` | 146 | 0 | — | 18 | — | 降级登记 | 欢迎态语音听写按纯 GPUI 降级登记（docs/23 §6） |
| `src/views/workbench/components/welcome-draft.ts` | 103 | 0 | — | 0 | `desktop-gpui/src/welcome_state.rs` | 部分 | 欢迎草稿键（omp.welcome-draft / omp.welcome-goal）已对齐；未影子验收 |
| `src/views/workbench/components/use-slash-commands.ts` | 278 | 0 | — | 0 | `desktop-gpui/src/welcome_state.rs` | 部分 | 斜杠命令补全已实现；未核对 |
| `src/views/workbench/components/use-file-mentions.ts` | 169 | 0 | — | 26 | `desktop-gpui/src/welcome_state.rs` | 部分 | 文件补全部分覆盖；@ 触发未核对 |
| `src/views/workbench/components/use-dictation.ts` | 302 | 0 | `save_omp_config_entries` | 7 | — | 降级登记 | 系统语音听写按纯 GPUI 降级登记（docs/23 §6） |
| `src/views/workbench/components/prompt-history.ts` | 188 | 0 | — | 0 | — | 未核对/未迁移 | ↑/↓ 提示词召回与搜索选择器未迁移 |

## 2.3 左侧菜单（侧栏 / 会话列表 / 项目树 / 今日用量 / 页脚）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/layouts/WorkbenchSidebar.vue` | 4215 | 81 | `copy_session` `open_in_app` `pick_directory` | 31 | `desktop-gpui/src/sidebar_view.rs` `desktop-gpui/src/sidebar_model.rs` `desktop-gpui/src/sidebar_actions.rs` | 部分 | 第二轮对齐侧栏；未影子验收 |
| `src/layouts/components/SidebarSessionRow.vue` | 491 | 6 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 会话行第二轮对齐；未影子验收 |
| `src/layouts/components/SidebarLabelSubmenu.vue` | 145 | 1 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 颜色标注二级菜单已对齐；未影子验收 |
| `src/layouts/components/AppPerfPanel.vue` | 276 | 0 | — | 0 | — | 未核对/未迁移 | CPU/内存读数面板未迁移；omp-core perf 已有数据 |
| `src/views/workbench/components/TodayUsageWidget.vue` | 651 | 2 | `get_usage_stats` | 5 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 用量卡第二轮对齐；未影子验收 |
| `src/views/workbench/components/ProjectTypeBadge.vue` | 53 | 0 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 项目类型徽标已对齐；未影子验收 |
| `src/views/workbench/components/ExpertTeamPicker.vue` | 192 | 2 | `workflow_list_saved` | 1 | — | 未核对/未迁移 | 专家团选择器未迁移 |
| `src/views/workbench/components/RecycleBinDialog.vue` | 459 | 5 | `delete_sessions` `list_session_duplicates` | 12 | `desktop-gpui/src/sidebar_view.rs` `desktop-gpui/src/sidebar_actions.rs` | 部分 | 回收站过滤/恢复逻辑已有；弹窗 UI 未核对 |
| `src/views/workbench/components/WorktreeListDialog.vue` | 299 | 4 | `git_worktree_list` `git_worktree_remove` `open_in_app` | 8 | `desktop-gpui/src/project_ops.rs` | 部分 | worktree 列表/创建/移除逻辑已实现；弹窗 UI 未核对 |
| `src/views/workbench/components/SessionSyncDialog.vue` | 494 | 8 | `list_sessions` `pick_directory` `remote_session_list` | 18 | — | 未核对/未迁移 | 会话同步弹窗未迁移 |
| `src/views/workbench/components/SessionStatsDialog.vue` | 185 | 2 | `get_usage_stats` | 1 | `desktop-gpui/src/session_stats.rs` | 部分 | 会话统计弹窗已有落点；未影子验收 |
| `src/views/workbench/components/ScheduleManagerDialog.vue` | 889 | 17 | `list_omp_models` `pick_directory` | 19 | `desktop-gpui/src/management.rs` | 部分 | 定时任务数据/命令已实现；弹窗 UI 未核对 |
| `src/views/workbench/components/FlowLibraryDialog.vue` | 644 | 11 | `delete_resource` `delete_skill` | 12 | `desktop-gpui/src/management.rs` `desktop-gpui/src/sidebar_view.rs` | 部分 | 流程库数据/列表落点已有；弹窗 UI 未核对 |
| `src/views/workbench/components/AboutDialog.vue` | 223 | 4 | `open_url` | 14 | — | 未核对/未迁移 | 关于弹窗未迁移 |
| `src/components/AppFeedbackDialog/index.vue` | 388 | 10 | `app_log_dir` `app_log_tail` `diagnostics_preview` `export_diagnostics` `open_in_app` `open_url` | 13 | `desktop-gpui/src/dialogs.rs` | 部分 | DialogKind::Feedback 已实现；未影子验收 |
| `src/components/RemoteAccessDialog/index.vue` | 770 | 20 | `app_log_tail` `remote_set_code` `remote_set_enabled` `remote_snapshot` `remote_update_config` | 10 | `desktop-gpui/src/remote_access.rs` | 部分 | 远程访问面板读取 relay 配置；未影子验收 |

## 2.4 会话界面（消息流 / HUD / 侧栏 / 终端 / Git / 文件 / 队列）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/views/workbench/index.vue` | 2758 | 96 | — | 122 | `desktop-gpui/src/workbench.rs` | 部分 | 工作台总装已有落点；未影子验收 |
| `src/views/workbench/components/TranscriptPane.vue` | 2854 | 39 | `open_html_export` `open_in_app` `session_usage` | 32 | `desktop-gpui/src/transcript_view.rs` | 部分 | 第四轮对话流；会话页未取得真实截图走查（docs/19 §5.6） |
| `src/views/workbench/components/MessageRow.vue` | 870 | 19 | — | 12 | `desktop-gpui/src/transcript_view.rs` | 部分 | 消息行渲染已实现；未影子验收 |
| `src/views/workbench/components/MessageMarkdown.vue` | 893 | 5 | `open_in_app` `open_url` `read_image_file` | 10 | `desktop-gpui/src/transcript_view.rs` | 部分 | Markdown 渲染已实现；SVG 图表块未覆盖 |
| `src/views/workbench/components/MarkdownCodeBlock.vue` | 269 | 3 | — | 0 | `desktop-gpui/src/transcript_view.rs` | 部分 | 代码块复制/高亮已实现；未逐个核对 |
| `src/views/workbench/components/ToolGroupRow.vue` | 231 | 4 | — | 6 | `desktop-gpui/src/transcript_store.rs` `desktop-gpui/src/transcript_view.rs` | 部分 | 工具组行已实现；未影子验收 |
| `src/views/workbench/components/ToolCard.vue` | 842 | 5 | — | 6 | `desktop-gpui/src/transcript_view.rs` | 部分 | 工具卡已实现；未影子验收 |
| `src/views/workbench/components/TranscriptRawOutput.vue` | 320 | 5 | `open_in_app` `save_transcript_output` | 2 | `desktop-gpui/src/transcript_view.rs` | 部分 | 工具输出落盘/折叠部分覆盖；未核对 |
| `src/views/workbench/components/SvgChartBlock.vue` | 380 | 2 | `save_export_file` | 4 | — | 未核对/未迁移 | SVG 图表块未迁移 |
| `src/views/workbench/components/SessionNameBar.vue` | 109 | 2 | — | 0 | `desktop-gpui/src/session_info_bar.rs` | 部分 | 会话名药丸/信息栏已有落点；未影子验收 |
| `src/views/workbench/components/TaskHudPanel.vue` | 963 | 11 | — | 0 | `desktop-gpui/src/task_hud.rs` | 部分 | 任务 HUD 浮层已实现；未影子验收 |
| `src/views/workbench/components/TaskSidePanel.vue` | 769 | 19 | — | 59 | `desktop-gpui/src/session_side_panel.rs` | 部分 | 侧栏页签壳层已实现；Git/预览/终端运行页签未全覆盖 |
| `src/views/workbench/components/SessionMemoriesPanel.vue` | 525 | 17 | — | 0 | `desktop-gpui/src/memories_panel.rs` | 部分 | 记忆面板已实现；未影子验收 |
| `src/views/workbench/components/SubagentPanel.vue` | 539 | 6 | — | 20 | `desktop-gpui/src/agent_panels.rs` | 部分 | 子智能体列表/消息已实现；未逐个核对 |
| `src/views/workbench/components/BtwPanel.vue` | 788 | 13 | `clipboard_file_paths` | 14 | `desktop-gpui/src/btw_dialog.rs` | 部分 | BTW 面板已有落点；未影子验收 |
| `src/views/workbench/components/AgentDetailPanel.vue` | 514 | 3 | — | 12 | `desktop-gpui/src/agent_panels.rs` | 部分 | 子智能体面板/详情已有落点；未逐个点开核对 |
| `src/views/workbench/components/QuestionHistoryPanel.vue` | 666 | 5 | — | 17 | `desktop-gpui/src/question_history.rs` | 部分 | 提问历史面板已实现；未影子验收 |
| `src/views/workbench/components/QueueEditDialog.vue` | 342 | 6 | `read_image_file` | 19 | — | 未核对/未迁移 | 队列编辑弹窗未迁移（队列发送逻辑部分在 session_actor） |
| `src/views/workbench/components/QueueConsolidationDialog.vue` | 187 | 6 | — | 0 | — | 未核对/未迁移 | 队列合并弹窗未迁移（队列发送逻辑部分在 session_actor） |
| `src/views/workbench/components/SessionChangesPanel.vue` | 716 | 10 | — | 39 | `desktop-gpui/src/session_side_panel.rs` | 部分 | 变更面板（changes_list/merge_changes）已实现；未影子验收 |
| `src/views/workbench/components/SessionChangesPill.vue` | 244 | 2 | — | 29 | `desktop-gpui/src/session_side_panel.rs` | 部分 | 变更汇总逻辑在侧栏；输入栏药丸未核对 |
| `src/views/workbench/components/FileTreePanel.vue` | 1044 | 9 | `git_branches` `git_create_branch` `git_switch_branch` | 30 | `desktop-gpui/src/file_tree_panel.rs` | 部分 | 文件树/搜索已实现；未影子验收 |
| `src/views/workbench/components/FileViewPane.vue` | 1534 | 17 | `git_diff` `git_discard` `git_stage` `git_status` `read_image_file` | 33 | `desktop-gpui/src/file_tree_panel.rs` | 部分 | 文件预览面板已实现；未影子验收 |
| `src/views/workbench/components/GitPanel.vue` | 1511 | 27 | `git_branch_changes` `git_branch_delete` `git_branches` `git_checkout_remote_branch` `git_commit` `git_create_branch` `git_diff` `git_discard` `git_fetch` `git_init` `git_log` `git_operation` `git_pull` `git_push` `git_stage` `git_status` `git_switch_branch` `install_portable_git` `omp_commit_generate` | 23 | — | 未核对/未迁移 | Git 面板未迁移 |
| `src/views/workbench/components/GitDiffView.vue` | 344 | 12 | — | 0 | — | 未核对/未迁移 | Diff 视图未迁移 |
| `src/views/workbench/components/GitCommitGraph.vue` | 243 | 1 | `git_commit_files` | 1 | — | 未核对/未迁移 | 提交图未迁移 |
| `src/views/workbench/components/GitBranchPicker.vue` | 541 | 5 | `git_branches` `git_init` `git_status` `git_worktree_list` | 20 | `desktop-gpui/src/project_ops.rs` | 部分 | 分支/worktree 操作逻辑已有；选择器 UI 未核对 |
| `src/views/workbench/components/RemoteGitPanel.vue` | 120 | 2 | — | 22 | — | 未核对/未迁移 | 远程 Git 面板未迁移 |
| `src/views/workbench/components/TerminalDock.vue` | 450 | 7 | — | 8 | `desktop-gpui/src/terminal_dock.rs` | 部分 | 终端坞已实现；未影子验收 |
| `src/views/workbench/components/TerminalView.vue` | 379 | 0 | `pty_input` `pty_resize` `pty_start` `pty_stop` | 8 | `desktop-gpui/src/terminal_dock.rs` `desktop-gpui/src/dialogs.rs` | 部分 | 终端页签/终端坞已有落点；xterm 细节未核对 |
| `src/views/workbench/components/TerminalRunPanel.vue` | 327 | 1 | — | 0 | — | 未核对/未迁移 | 会话内命令运行面板未迁移 |
| `src/views/workbench/components/BrowserPreviewPanel.vue` | 201 | 4 | `open_project_preview` `read_image_file` | 5 | `desktop-gpui/src/session_side_panel.rs` | 降级登记 | 侧栏浏览器页签仅本地端口提示/外部打开，按纯 GPUI 降级登记（docs/23 §6） |
| `src/views/workbench/components/DiffCommentDialog.vue` | 147 | 6 | — | 0 | — | 未核对/未迁移 | Diff 评论弹窗未迁移 |
| `src/views/workbench/components/ContextPanel.vue` | 479 | 5 | — | 0 | — | 未核对/未迁移 | 上下文面板未迁移 |
| `src/views/workbench/components/CapabilityPanel.vue` | 688 | 2 | `list_capabilities` | 4 | — | 未核对/未迁移 | 能力面板未迁移 |
| `src/views/workbench/components/ExtensionWidgetCards.vue` | 115 | 0 | — | 0 | — | 未核对/未迁移 | 扩展挂件卡片未迁移 |
| `src/views/workbench/components/UiRequestDialog.vue` | 3300 | 36 | `open_url` `read_image_file` | 6 | — | 未核对/未迁移 | 扩展 UI 请求协议弹窗未迁移 |
| `src/views/workbench/components/SessionStatsDialog.vue` | 185 | 2 | `get_usage_stats` | 1 | `desktop-gpui/src/session_stats.rs` | 部分 | 会话统计弹窗已有落点；未影子验收 |
| `src/views/workbench/components/LiveSessionsPanel.vue` | 474 | 3 | — | 11 | `desktop-gpui/src/live_sessions.rs` | 部分 | 运行中会话面板已有落点；未影子验收 |
| `src/views/workbench/components/WorkflowPanel.vue` | 1028 | 20 | `agent_send` `open_in_app` `workflow_capabilities` `workflow_delete_saved` `workflow_export_script_artifacts` `workflow_get_run` `workflow_list_runs` `workflow_list_saved` `workflow_list_script_runs` `workflow_resume` `workflow_save_saved` `workflow_stop` `workflow_write_pending_script` | 25 | — | 未核对/未迁移 | 工作流面板未迁移 |
| `src/views/workbench/components/FlowComposeDialog.vue` | 211 | 2 | — | 5 | — | 未核对/未迁移 | 流程编排弹窗未迁移 |
| `src/views/workbench/components/ComposerBar.vue` | 3339 | 48 | — | 55 | `desktop-gpui/src/welcome_view.rs` | 部分 | 欢迎态/会话态输入栏共用渲染；未影子验收 |
| `src/views/workbench/components/ComposerTextarea.vue` | 97 | 0 | — | 0 | `desktop-gpui/src/welcome_view.rs` | 部分 | 自适应行数、IME 守卫已实现；未影子验收 |
| `src/views/workbench/components/ComposerMore.vue` | 211 | 3 | — | 0 | `desktop-gpui/src/compact_menu.rs` | 部分 | 更多菜单由紧凑菜单承担；未影子验收 |
| `src/views/workbench/components/ModelPicker.vue` | 827 | 8 | — | 4 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/model_dialog.rs` | 部分 | 模型胶囊/模型管理弹窗已有落点；未影子验收 |
| `src/views/workbench/components/PersonaChip.vue` | 235 | 3 | — | 11 | `desktop-gpui/src/session_prompt.rs` `desktop-gpui/src/settings/prompts_view.rs` | 部分 | 人格草稿消费/绑定已有；chip UI 未核对 |
| `src/views/workbench/components/GoalChip.vue` | 437 | 7 | — | 0 | `desktop-gpui/src/goal_dialog.rs` `desktop-gpui/src/session_actor.rs` | 部分 | 目标 chip/目标设置已有落点；未影子验收 |
| `src/views/workbench/components/ExpertTeamPicker.vue` | 192 | 2 | `workflow_list_saved` | 1 | — | 未核对/未迁移 | 专家团选择器未迁移 |
| `src/views/workbench/components/SlashCommandMenu.vue` | 360 | 4 | — | 0 | `desktop-gpui/src/welcome_state.rs` | 部分 | 斜杠补全列表已有；菜单 UI 未核对 |
| `src/views/workbench/components/FileMentionMenu.vue` | 204 | 2 | — | 26 | `desktop-gpui/src/welcome_state.rs` | 部分 | 补全含文件项；@ 提及菜单 UI 未核对 |
| `src/views/workbench/components/QuickPromptBar.vue` | 637 | 7 | — | 14 | — | 未核对/未迁移 | 快捷提示条未迁移 |
| `src/views/workbench/components/UsageSummaryRows.vue` | 144 | 0 | — | 0 | `desktop-gpui/src/dialogs.rs` | 部分 | 使用统计汇总行部分覆盖；未核对 |
| `src/views/workbench/components/UsageBreakdownGrid.vue` | 76 | 0 | — | 0 | `desktop-gpui/src/dialogs.rs` | 部分 | 使用统计明细网格部分覆盖；未核对 |
| `src/views/workbench/components/ModelBreakdownList.vue` | 140 | 0 | — | 0 | `desktop-gpui/src/dialogs.rs` | 部分 | 使用统计弹窗明细部分覆盖；未核对 |
| `src/components/AppImageViewer.vue` | 641 | 16 | — | 0 | `desktop-gpui/src/transcript_view.rs` | 部分 | 对话流图片灯箱已实现；欢迎态附件查看未核对 |
| `src/views/workbench/components/composer-extras.ts` | 540 | 0 | `clipboard_file_paths` `read_image_file` | 19 | `desktop-gpui/src/welcome_view.rs` | 部分 | 附件/图片状态部分覆盖；按会话草稿快照未核对 |
| `src/views/workbench/components/composer-more.ts` | 21 | 0 | — | 0 | `desktop-gpui/src/compact_menu.rs` | 部分 | 底栏更多菜单项部分覆盖；未核对全部条目 |
| `src/views/workbench/components/use-workbench-composer.ts` | 488 | 0 | — | 44 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/session_prompt.rs` | 部分 | 输入态/发送/草稿部分覆盖；未影子验收 |
| `src/views/workbench/components/use-workbench-sessions.ts` | 1887 | 0 | `pick_directory` `set_mcp_session_override` `set_session_mcp_allowed` | 56 | `desktop-gpui/src/workbench.rs` `desktop-gpui/src/session_actor.rs` | 部分 | 会话创建/切换/事件处理部分覆盖；未影子验收 |
| `src/views/workbench/components/use-workbench-panels.ts` | 279 | 0 | — | 5 | `desktop-gpui/src/session_side_panel.rs` | 部分 | 侧栏开合/宽度持久化已部分对齐；未核对 |
| `src/views/workbench/components/use-workbench-files.ts` | 265 | 0 | — | 7 | `desktop-gpui/src/file_tree_panel.rs` | 部分 | 文件树/预览状态部分覆盖；未核对 |
| `src/views/workbench/components/use-workbench-plan.ts` | 225 | 0 | `set_plan_pending` | 6 | `desktop-gpui/src/transcript_view.rs` | 部分 | 计划卡/计划确认已实现；未影子验收 |
| `src/views/workbench/components/use-workbench-drop.ts` | 81 | 0 | — | 3 | — | 未核对/未迁移 | 文件拖入遮罩与处理未迁移 |
| `src/views/workbench/components/use-text-drag.ts` | 396 | 0 | — | 0 | — | 未核对/未迁移 | 文本拖拽选区行为未迁移 |
| `src/views/workbench/components/session-ui-state.ts` | 235 | 0 | — | 0 | — | 未核对/未迁移 | 会话 UI 状态映射未核对 |
| `src/views/workbench/components/session-branch.ts` | 79 | 0 | — | 0 | `desktop-gpui/src/project_ops.rs` | 部分 | 分支/worktree 创建与校验逻辑已有落点；未核对 |
| `src/views/workbench/components/task-hud.ts` | 590 | 0 | — | 0 | `desktop-gpui/src/task_hud.rs` | 部分 | HUD 汇总/子智能体解析已实现；未核对 |
| `src/views/workbench/components/stats-breakdown.ts` | 55 | 0 | — | 0 | `desktop-gpui/src/dialogs.rs` `desktop-gpui/src/session_stats.rs` | 部分 | 统计明细聚合部分覆盖；未核对 |
| `src/views/workbench/components/stats-summary.ts` | 50 | 0 | — | 0 | `desktop-gpui/src/session_stats.rs` | 部分 | 统计汇总部分覆盖；未核对 |
| `src/views/workbench/components/pending-jump.ts` | 54 | 0 | — | 0 | `desktop-gpui/src/transcript_view.rs` | 部分 | 会话内定位跳转部分覆盖；未核对 |
| `src/views/workbench/components/use-collapsible-row.ts` | 130 | 0 | — | 0 | `desktop-gpui/src/transcript_store.rs` | 部分 | 展开/折叠记忆部分覆盖；未核对 |
| `src/views/workbench/components/use-git-status.ts` | 148 | 0 | `git_status` | 23 | `desktop-gpui/src/project_ops.rs` | 部分 | Git 分支/状态读取逻辑已实现；未核对 |
| `src/views/workbench/components/use-subagent-transcript.ts` | 227 | 0 | — | 3 | `desktop-gpui/src/agent_panels.rs` | 部分 | 子智能体消息流已实现；未核对 |
| `src/views/workbench/components/temp-prompts.ts` | 132 | 0 | — | 0 | — | 未核对/未迁移 | 临时提示词未迁移 |
| `src/views/workbench/components/use-slash-commands.ts` | 278 | 0 | — | 0 | `desktop-gpui/src/welcome_state.rs` | 部分 | 斜杠命令补全已实现；未核对 |
| `src/views/workbench/components/use-file-mentions.ts` | 169 | 0 | — | 26 | `desktop-gpui/src/welcome_state.rs` | 部分 | 文件补全部分覆盖；@ 触发未核对 |
| `src/views/workbench/composables/use-session-changes.ts` | 446 | 0 | `git_checkpoint_chain` `git_checkpoint_drop_rewind` `git_checkpoint_preview` `git_checkpoint_record_rewind` `git_checkpoint_rewind` `git_checkpoint_snapshot` `git_status` | 29 | `desktop-gpui/src/session_side_panel.rs` | 部分 | 会话变更聚合部分覆盖；未核对 |

## 3. 主题文件交互点全量清单

> 每个文件只列一次（按路径排序）；行号指向 `src/` 下文件。

<details>
<summary><code>src/components/AppFeedbackDialog/index.vue</code> · 10 个交互点 · 10 个函数 · 主题 home/sidebar</summary>

- L216 `update:model-value` <MyDialog> 反馈与建议（omp.feedbackTitle） → `emit('update:modelValue', $event)`
- L225 `focus` <textarea> （无文案） → `($event.target as HTMLTextAreaElement).select()`
- L243 `update:model-value` <MyCheckbox> 包含这条诊断日志（omp.feedbackDiagnosticsIncludeLog） → `toggleLog(entry.id, $event === true)`
- L261 `focus` <textarea> （无文案） → `($event.target as HTMLTextAreaElement).select()`
- L273 `click` <MyButton> 已复制（omp.feedbackCopiedShort） → `copyDiagnostics`
- L276 `click` <MyButton> 已复制日志（omp.feedbackLogsCopiedShort） → `copyLogs`
- L279 `click` <MyButton> 打开日志目录（omp.feedbackOpenLogs） → `openLogs`
- L282 `click` <MyButton> 导出诊断包（omp.feedbackExportDiagnostics） → `exportBundle`
- L291 `click` <MyButton> 去 Gitee 提 Issue（omp.feedbackOpenIssue） → `openIssue`
- L294 `click` <MyButton> 关闭（omp.aboutClose） → `close`
- 直接命令：`app_log_dir` `app_log_tail` `diagnostics_preview` `export_diagnostics` `open_in_app` `open_url`
- 可达命令数：13
- 引用文案键数：30

</details>

<details>
<summary><code>src/components/AppImageViewer.vue</code> · 16 个交互点 · 20 个函数 · 主题 home/session</summary>

- L319 `pointerdown` <div> 图片预览（omp.imageViewerTitle） → `onStagePointerDown`
- L319 `pointermove` <div> 图片预览（omp.imageViewerTitle） → `onStagePointerMove`
- L319 `pointerup` <div> 图片预览（omp.imageViewerTitle） → `onStagePointerUp`
- L319 `pointercancel` <div> 图片预览（omp.imageViewerTitle） → `onStagePointerUp`
- L319 `wheel` <div> 图片预览（omp.imageViewerTitle） → `onWheel`
- L319 `dragstart` <div> 图片预览（omp.imageViewerTitle） → `（空）`
- L335 `load` <img> 对话图片（omp.messageImageAlt） → `onImageLoad`
- L335 `error` <img> 对话图片（omp.messageImageAlt） → `onImageError`
- L335 `dblclick` <img> 对话图片（omp.messageImageAlt） → `onImageDblClick`
- L354 `click` <button> 关闭（omp.imageViewerClose） → `emit('close')`
- L366 `click` <button> 上一张（omp.imageViewerPrev） → `go(-1)`
- L376 `click` <button> 下一张（omp.imageViewerNext） → `go(1)`
- L389 `click` <button> 缩小（omp.imageViewerZoomOut） → `zoomOut`
- L404 `click` <button> 放大（omp.imageViewerZoomIn） → `zoomIn`
- L419 `click` <button> 适应窗口（omp.imageViewerFit） → `fitToWindow`
- L422 `click` <button> 实际大小（omp.imageViewerActual） → `actualSize`
- 可达命令数：0
- 引用文案键数：10

</details>

<details>
<summary><code>src/components/AppUpdateNotice/index.vue</code> · 14 个交互点 · 1 个函数 · 主题 home</summary>

- L61 `click` <button> 稍后（omp.appUpdateLater） → `pluginUpdates.dismissed.value = true`
- L72 `click` <MyButton> 忽略此版本（omp.pluginUpdateIgnoreVersion） → `pluginUpdates.ignoreCurrentVersions()`
- L75 `click` <MyButton> 稍后（omp.appUpdateLater） → `pluginUpdates.dismissed.value = true`
- L78 `click` <MyButton> 正在升级…（omp.pluginUpgrading） → `upgradePluginsNow()`
- L89 `click` <button> 稍后（omp.appUpdateLater） → `health.dismissNotice()`
- L95 `click` <MyButton> 忽略（omp.appUpdateIgnore） → `health.dismissNotice()`
- L98 `click` <MyButton> 更新中…（omp.updating） → `health.update()`
- L110 `click` <button> 稍后（omp.appUpdateLater） → `update.closeNotice()`
- L140 `click` <MyButton> 忽略（omp.appUpdateIgnore） → `update.ignore()`
- L143 `click` <MyButton> 更新（omp.updateNow） → `update.accept()`
- L148 `click` <MyButton> 稍后（omp.appUpdateLater） → `update.closeNotice()`
- L151 `click` <MyButton> 立即安装并重启（omp.appUpdateInstall） → `update.install()`
- L156 `click` <MyButton> 稍后（omp.appUpdateLater） → `update.closeNotice()`
- L159 `click` <MyButton> 重试（omp.appUpdateRetry） → `update.retry()`
- 可达命令数：19
- 引用文案键数：22

</details>

<details>
<summary><code>src/components/OmpInstallGuideDialog/index.vue</code> · 5 个交互点 · 4 个函数 · 主题 home</summary>

- L119 `update:model-value` <MyDialog> （无文案） → `open = $event`
- L155 `click` <MyButton> 复制（omp.installGuideCopy） → `copyCommand(cmd)`
- L164 `click` <MyButton> 打开 omp.sh（omp.notInstalledOpenDoc） → `openDoc`
- L167 `click` <MyButton> （无文案） → `runAction`
- L175 `click` <MyButton> 关闭（common.close） → `open = false`
- 直接命令：`open_url`
- 可达命令数：8
- 引用文案键数：14

</details>

<details>
<summary><code>src/components/OmpInstallNotice/index.vue</code> · 3 个交互点 · 3 个函数 · 主题 home</summary>

- L70 `click` <MyButton> 重新安装（omp.installNoticeRetry） → `retry`
- L82 `click` <MyButton> 立即重启（omp.installNoticeRestart） → `restartNow`
- L85 `click` <MyButton> 稍后再说（omp.installNoticeLater） → `later`
- 直接命令：`app_restart`
- 可达命令数：8
- 引用文案键数：8

</details>

<details>
<summary><code>src/components/RemoteAccessDialog/index.vue</code> · 20 个交互点 · 15 个函数 · 主题 home/sidebar</summary>

- L341 `update:model-value` <MyDialog> 移动端远程控制（omp.remoteTitle） → `emit('update:modelValue', $event)`
- L359 `input` <el-input> （无文案） → `relayUrlDirty = true`
- L359 `blur` <el-input> （无文案） → `saveAndReset`
- L359 `keyup` <el-input> （无文案） → `saveAndReset`
- L378 `blur` <el-input> 与中转服务 DEVICE_SECRET 一致（omp.remoteSecretPlaceholder） → `saveAndReset`
- L378 `keyup` <el-input> 与中转服务 DEVICE_SECRET 一致（omp.remoteSecretPlaceholder） → `saveAndReset`
- L388 `click` <MyIconButton> 隐藏注册码（omp.remoteSecretHide） → `secretVisible = !secretVisible`
- L398 `blur` <el-input> （无文案） → `saveAndReset`
- L398 `keyup` <el-input> （无文案） → `saveAndReset`
- L422 `click` <MyButton> （无文案） → `confirmReenroll`
- L438 `update:model-value` <el-radio-group> （无文案） → `(value: unknown) => applyCodeMode(value as RemoteCodeMode)`
- L447 `blur` <el-input> （无文案） → `saveCustomCode`
- L447 `keyup` <el-input> （无文案） → `saveCustomCode`
- L472 `change` <el-select> （无文案） → `(value: unknown) => saveTtl(Number(value))`
- L487 `update:model-value` <MyToggle> （无文案） → `(value) => saveViewOnly(value === true)`
- L493 `update:model-value` <MyToggle> （无文案） → `(value) => toggle(value === true)`
- L526 `click` <MyButton> （无文案） → `copyLink`
- L530 `click` <MyButton> （无文案） → `run(remoteRefresh)`
- L534 `click` <MyButton> （无文案） → `toggleLogs`
- L551 `click` <MyButton> 关闭（omp.aboutClose） → `close`
- 直接命令：`app_log_tail` `remote_set_code` `remote_set_enabled` `remote_snapshot` `remote_update_config`
- 可达命令数：10
- 引用文案键数：50

</details>

<details>
<summary><code>src/components/TelemetryConsentDialog.vue</code> · 2 个交互点 · 1 个函数 · 主题 home</summary>

- L30 `update:model-value` <MyDialog> 匿名使用统计说明（omp.telemetryConsentTitle） → `() => undefined`
- L57 `click` <MyButton> 同意并继续（omp.telemetryAgree） → `agree`
- 可达命令数：6
- 引用文案键数：10

</details>

<details>
<summary><code>src/components/runtime/MainWindowRuntime.vue</code> · 0 个交互点 · 14 个函数 · 主题 home</summary>

- 模板无交互点（纯展示组件）
- 直接命令：`pick_directory`
- 可达命令数：43
- 引用文案键数：20

</details>

<details>
<summary><code>src/components/workbench/SearchPalette.vue</code> · 3 个交互点 · 3 个函数 · 主题 home</summary>

- L202 `update:model-value` <MyCommandPalette> 搜索操作、任务、历史问题或文件（omp.palettePlaceholder） → `emit('update:open', $event)`
- L202 `update:scope` <MyCommandPalette> 搜索操作、任务、历史问题或文件（omp.palettePlaceholder） → `scope = $event`
- L202 `select` <MyCommandPalette> 搜索操作、任务、历史问题或文件（omp.palettePlaceholder） → `onSelect`
- 直接命令：`list_session_prompts` `pick_directory`
- 可达命令数：13
- 引用文案键数：12

</details>

<details>
<summary><code>src/layouts/WorkbenchSidebar.vue</code> · 81 个交互点 · 86 个函数 · 主题 sidebar</summary>

- L2008 `click` <button> 切换到浅色（nav.switchDark） → `globalStore.toggleTheme()`
- L2018 `click` <button> 工作流中心（omp.workflowCenterTitle） → `openWorkflowCenter`
- L2043 `click` <button> 使用统计（omp.usageTitle） → `openUsage`
- L2048 `click` <button> 回收站（omp.recycleBin） → `recycleVisible = true`
- L2053 `click` <button> 设置（menu.settings） → `openSettings`
- L2058 `click` <button> 收起侧栏（omp.sidebarCollapse） → `settings.toggleSidebar()`
- L2072 `click` <button> （无文案） → `newTask`
- L2077 `click` <button> （无文案） → `openSearch`
- L2082 `click` <button> （无文案） → `flowLibraryOpen = true`
- L2087 `click` <button> （无文案） → `schedulesOpen = true`
- L2096 `update:model-value` <MySegmented> （无文案） → `onViewChange`
- L2107 `click` <button> 定位当前会话（omp.locateSession） → `locateActiveSession`
- L2113 `click` <button> 刷新（common.refresh） → `tasksStore.loadTasks(true)`
- L2134 `click` <button> 全部展开（omp.expandAllProjects） → `toggleFoldAll`
- L2149 `click` <MyButton> 重试（common.retry） → `tasksStore.loadTasks(true)`
- L2169 `update:model-value` <MyDraggableList> （无文案） → `onProjectReorder`
- L2179 `visible-change` <MyDropdown> （无文案） → `(visible: boolean) => onMenuVisibleChange(visible, 'project:' + group.cwd)`
- L2179 `command` <MyDropdown> （无文案） → `(item: MyDropdownItem) => onProjectCommand(item, group.cwd)`
- L2191 `command` <SidebarLabelSubmenu> （无文案） → `(sub: MyDropdownItem) => applyProjectLabel(group.cwd, sub)`
- L2207 `click` <button> （无文案） → `toggleGroupCollapse(group.cwd)`
- L2268 `click` <button> 查看文件（omp.openFileTree） → `openFileTree(remoteWorkspaceOfGroup(group) ?? group.cwd, group.cwd)`
- L2278 `click` <button> 在当前项目新建会话（omp.newSessionInProject） → `newSessionInProject(remoteWorkspaceOfGroup(group) ?? group.cwd, group.cwd)`
- L2300 `update:model-value` <MyCheckbox> 全选（omp.batchSelectAll） → `(value: boolean | Array<string | number | boolean>) => setBatchSelectAll(group, value === true)`
- L2315 `click` <MyButton> 取消（common.cancel） → `exitBatchMode`
- L2318 `click` <MyButton> 归档所选（omp.batchArchiveSelected） → `confirmBatchArchive`
- L2328 `click` <button> 在当前项目新建会话（omp.newSessionInProject） → `newSessionInProject(remoteWorkspaceOfGroup(group) ?? group.cwd, group.cwd)`
- L2334 `click` <button> 回收站（omp.recycleBin） → `recycleVisible = true`
- L2339 `open` <SidebarSessionRow> （无文案） → `openTask(task.id, task.cwd)`
- L2339 `select` <SidebarSessionRow> （无文案） → `toggleBatchSelect(task.id)`
- L2339 `kill` <SidebarSessionRow> （无文案） → `killSession(task.id)`
- L2339 `command` <SidebarSessionRow> （无文案） → `(item: MyDropdownItem) => onTaskCommand(item, task)`
- L2366 `command` <SidebarLabelSubmenu> （无文案） → `(sub: MyDropdownItem) => applyLabel(task, sub)`
- L2376 `click` <button> 显示更多（{n}）（omp.showMoreTasks） → `toggleGroupExpand(group.cwd)`
- L2384 `click` <button> 收起（omp.showLessTasks） → `toggleGroupExpand(group.cwd)`
- L2401 `update:model-value` <MyDraggableList> （无文案） → `onTagReorder`
- L2412 `click` <button> （无文案） → `projectsStore.toggleTagCollapsed(tagGroup.tag)`
- L2428 `update:model-value` <MyDraggableList> （无文案） → `(items: Array<{ cwd: string }>) => onTagProjectReorder(tagGroup.tag, items)`
- L2437 `visible-change` <MyDropdown> （无文案） → `(visible: boolean) => onMenuVisibleChange(visible, 'tag:' + tagGroup.tag + ':' + group.cwd)`
- L2437 `command` <MyDropdown> （无文案） → `(item: MyDropdownItem) => onProjectCommand(item, group.cwd)`
- L2447 `command` <SidebarLabelSubmenu> （无文案） → `(sub: MyDropdownItem) => applyProjectLabel(group.cwd, sub)`
- L2470 `click` <button> （无文案） → `toggleGroupCollapse(group.cwd)`
- L2521 `click` <button> 查看文件（omp.openFileTree） → `openFileTree(remoteWorkspaceOfGroup(group) ?? group.cwd, group.cwd)`
- L2531 `click` <button> 在当前项目新建会话（omp.newSessionInProject） → `newSessionInProject(remoteWorkspaceOfGroup(group) ?? group.cwd, group.cwd)`
- L2547 `update:model-value` <MyCheckbox> 全选（omp.batchSelectAll） → `(value: boolean | Array<string | number | boolean>) => setBatchSelectAll(group, value === true)`
- L2561 `click` <MyButton> 取消（common.cancel） → `exitBatchMode`
- L2564 `click` <MyButton> 归档所选（omp.batchArchiveSelected） → `confirmBatchArchive`
- L2571 `click` <button> 回收站（omp.recycleBin） → `recycleVisible = true`
- L2575 `open` <SidebarSessionRow> （无文案） → `openTask(task.id, task.cwd)`
- L2575 `select` <SidebarSessionRow> （无文案） → `toggleBatchSelect(task.id)`
- L2575 `kill` <SidebarSessionRow> （无文案） → `killSession(task.id)`
- L2575 `command` <SidebarSessionRow> （无文案） → `(item: MyDropdownItem) => onTaskCommand(item, task)`
- L2602 `command` <SidebarLabelSubmenu> （无文案） → `(sub: MyDropdownItem) => applyLabel(task, sub)`
- L2612 `click` <button> 显示更多（{n}）（omp.showMoreTasks） → `toggleGroupExpand(group.cwd)`
- L2620 `click` <button> 收起（omp.showLessTasks） → `toggleGroupExpand(group.cwd)`
- L2650 `click` <MyButton> 取消（common.cancel） → `exitBatchMode`
- L2653 `click` <MyButton> 归档所选（omp.batchArchiveSelected） → `confirmBatchArchive`
- L2658 `open` <SidebarSessionRow> （无文案） → `openTask(entry.task.id, entry.cwd)`
- L2658 `select` <SidebarSessionRow> （无文案） → `toggleBatchSelect(entry.task.id)`
- L2658 `kill` <SidebarSessionRow> （无文案） → `killSession(entry.task.id)`
- L2658 `command` <SidebarSessionRow> （无文案） → `(item: MyDropdownItem) => onTaskCommand(item, entry.task)`
- L2686 `command` <SidebarLabelSubmenu> （无文案） → `(sub: MyDropdownItem) => applyLabel(entry.task, sub)`
- L2697 `click` <button> 显示更多（{n}）（omp.showMoreTasks） → `timeExpanded = true`
- L2705 `click` <button> 收起（omp.showLessTasks） → `timeExpanded = false`
- L2727 `click` <button> 点击查看版本与更新（omp.footerVersionHint） → `aboutOpen = true`
- L2780 `click` <button> 释放内存（omp.perfReleaseTitle） → `releaseIdleSessions`
- L2797 `click` <button> 隐藏今日用量（omp.todayUsageHide） → `settings.usageWidgetOpen = !settings.usageWidgetOpen`
- L2817 `click` <button> 远程访问（omp.remoteAccessEntry） → `remoteAccessOpen = true`
- L2828 `click` <button> 反馈与建议（omp.feedbackTitle） → `feedbackOpen = true`
- L2839 `confirm` <MyDialog> 修改项目（omp.menuProjectSettings） → `saveProjectDialog`
- L2851 `click` <button> （无文案） → `projectDialog.type = option.value`
- L2886 `click` <MyButton> 修改地址（omp.menuRepathProject） → `repathFromProjectDialog`
- L2889 `click` <MyButton> 打开目录（omp.projectDirsOpen） → `openProjectDir(projectDialog.path)`
- L2903 `click` <MyButton> 打开目录（omp.projectDirsOpen） → `openProjectDir(dir)`
- L2912 `click` <MyButton> 移除（omp.projectDirsRemove） → `removeProjectDir(dir)`
- L2924 `click` <MyButton> 添加目录（omp.projectDirsAdd） → `addProjectDir`
- L2940 `close` <MyTag> （无文案） → `removeProjectTag(tag)`
- L2946 `click` <button> （无文案） → `addProjectTag(tag)`
- L2957 `click` <MyButton> 新建「{name}」（omp.projectTagsCreate） → `createProjectTagFromQuery`
- L2978 `update:model-value` <SessionStatsDialog> （无文案） → `statsDialog.open = $event`
- L2987 `update:model-value` <SessionSyncDialog> （无文案） → `sessionSyncOpen = $event`
- L2995 `update:model-value` <WorktreeListDialog> （无文案） → `worktreesDialog.open = $event`
- 直接命令：`copy_session` `open_in_app` `pick_directory`
- 可达命令数：31
- 引用文案键数：156

</details>

<details>
<summary><code>src/layouts/components/AppMain/index.vue</code> · 0 个交互点 · 1 个函数 · 主题 home</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/layouts/components/AppPerfPanel.vue</code> · 0 个交互点 · 1 个函数 · 主题 sidebar</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：11

</details>

<details>
<summary><code>src/layouts/components/SidebarLabelSubmenu.vue</code> · 1 个交互点 · 2 个函数 · 主题 sidebar</summary>

- L74 `command` <MyDropdown> （无文案） → `(item: MyDropdownItem) => emit('command', item)`
- 可达命令数：0
- 引用文案键数：1

</details>

<details>
<summary><code>src/layouts/components/SidebarSessionRow.vue</code> · 6 个交互点 · 0 个函数 · 主题 sidebar</summary>

- L97 `visible-change` <MyDropdown> （无文案） → `onMenuVisible`
- L97 `command` <MyDropdown> （无文案） → `(item: MyDropdownItem) => emit('command', item)`
- L111 `click` <span> （无文案） → `（空）`
- L112 `update:model-value` <MyCheckbox> （无文案） → `emit('select')`
- L114 `click` <button> （无文案） → `selectable ? emit('select') : emit('open')`
- L171 `click` <button> 结束会话进程（释放内存，记录保留）（omp.killSession） → `emit('kill')`
- 可达命令数：0
- 引用文案键数：8

</details>

<details>
<summary><code>src/layouts/index.vue</code> · 5 个交互点 · 12 个函数 · 主题 home</summary>

- L246 `keydown` <div> （无文案） → `onDrawerKeydown`
- L267 `click` <button> 关闭（common.close） → `closeSidebarDrawer`
- L280 `click` <button> 展开侧栏（omp.sidebarExpand） → `openSidebar`
- L293 `mousedown` <div> 侧边栏折叠（settings.labelSidebarCollapse） → `startSidebarResize`
- L293 `keydown` <div> 侧边栏折叠（settings.labelSidebarCollapse） → `onSidebarResizeKeydown`
- 可达命令数：31
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/workbench/components/AbnormalSessionsDialog.vue</code> · 6 个交互点 · 5 个函数 · 主题 home</summary>

- L83 `update:model-value` <MyDialog> 打开哪个会话？（omp.abnormalTitle） → `open = $event`
- L97 `update:model-value` <MyCheckbox> 全选（omp.abnormalSelectAll） → `(value: boolean | Array<string | number>) => toggleAll(value === true)`
- L107 `click` <button> 全部取消（omp.abnormalSelectNone） → `toggleAll(false)`
- L114 `update:model-value` <MyCheckbox> （无文案） → `(value: boolean | Array<string | number>) => toggle(item.id, value === true)`
- L137 `click` <MyButton> 取消（common.cancel） → `open = false`
- L138 `click` <MyButton> 打开（omp.abnormalContinue） → `confirm`
- 可达命令数：11
- 引用文案键数：10

</details>

<details>
<summary><code>src/views/workbench/components/AboutDialog.vue</code> · 4 个交互点 · 4 个函数 · 主题 sidebar</summary>

- L89 `update:model-value` <MyDialog> 关于 OMP Desktop（omp.aboutTitle） → `emit('update:modelValue', $event)`
- L121 `click` <MyButton> 检查更新（omp.checkUpdate） → `updateSection?.checkAll()`
- L129 `click` <MyButton> 打开发布页（omp.aboutOpenReleases） → `openReleases`
- L132 `click` <MyButton> 关闭（omp.aboutClose） → `close`
- 直接命令：`open_url`
- 可达命令数：14
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/AgentDetailPanel.vue</code> · 3 个交互点 · 0 个函数 · 主题 session</summary>

- L128 `click` <button> （无文案） → `pullTranscript`
- L133 `click` <button> （无文案） → `emit('close')`
- L170 `click` <button> （无文案） → `promptExpanded = !promptExpanded`
- 可达命令数：12
- 引用文案键数：14

</details>

<details>
<summary><code>src/views/workbench/components/BrowserPreviewPanel.vue</code> · 4 个交互点 · 3 个函数 · 主题 session</summary>

- L84 `submit` <form> （无文案） → `open`
- L101 `click` <MyButton> 刷新（common.refresh） → `loadScreenshot`
- L108 `click` <button> 放大截图（omp.browserPreviewEnlarge） → `enlarge`
- L122 `close` <AppImageViewer> （无文案） → `viewerOpen = false`
- 直接命令：`open_project_preview` `read_image_file`
- 可达命令数：5
- 引用文案键数：13

</details>

<details>
<summary><code>src/views/workbench/components/BtwPanel.vue</code> · 13 个交互点 · 16 个函数 · 主题 session</summary>

- L313 `mousedown` <div> 调整侧问面板宽度（omp.btwResize） → `startResize`
- L313 `keydown` <div> 调整侧问面板宽度（omp.btwResize） → `settings.btwPanelWidth = Math.min(BTW_MAX_WIDTH, settings.btwPanelWidth + 24)`
- L313 `keydown` <div> 调整侧问面板宽度（omp.btwResize） → `settings.btwPanelWidth = Math.max(BTW_MIN_WIDTH, settings.btwPanelWidth - 24)`
- L333 `click` <button> 关闭（common.close） → `emit('update:modelValue', false)`
- L360 `click` <MyButton> 取消（common.cancel） → `cancel(record.id)`
- L363 `click` <MyButton> 正在追问（omp.btwReplyActive） → `replyTo(record.id)`
- L372 `click` <MyButton> 发送到主会话（omp.btwInject） → `injectToMain(record)`
- L390 `click` <button> 改为新话题（omp.btwNewTopic） → `activeId = ''`
- L397 `keydown` <MyTextArea> 已有侧问在回答，等它结束…（omp.btwBusyPlaceholder） → `onDraftKeydown`
- L397 `paste` <MyTextArea> 已有侧问在回答，等它结束…（omp.btwBusyPlaceholder） → `onPaste`
- L411 `click` <button> 移除附件（omp.attachmentRemove） → `removeAttachment(index)`
- L418 `click` <button> 添加附件（omp.attachFiles） → `attach`
- L428 `click` <MyButton> 提问（omp.btwSend） → `send`
- 直接命令：`clipboard_file_paths`
- 可达命令数：14
- 引用文案键数：25

</details>

<details>
<summary><code>src/views/workbench/components/CapabilityPanel.vue</code> · 2 个交互点 · 6 个函数 · 主题 session</summary>

- L357 `click` <button> 查看（omp.capRuntimeRun） → `emit('run-command', cap.action!)`
- L418 `change` <el-switch> 本会话加载 {name}（omp.capMcpSessionToggle） → `(value: string | number | boolean) => emit('toggle-session-mcp', entry.name, Boolean(value), !ent…`
- 直接命令：`list_capabilities`
- 可达命令数：4
- 引用文案键数：23

</details>

<details>
<summary><code>src/views/workbench/components/ComposerBar.vue</code> · 48 个交互点 · 52 个函数 · 主题 new-session/session</summary>

- L2051 `open-all` <SessionChangesPill> （无文案） → `emit('open-session-changes')`
- L2051 `open-file` <SessionChangesPill> （无文案） → `(root, path) => emit('open-session-change', root, path)`
- L2077 `click` <button> （无文案） → `queueMerging ? cancelQueueMerge() : consolidateQueue()`
- L2088 `click` <button> 清空（omp.queueClear） → `queue.clear()`
- L2093 `update:model-value` <MyDraggableList> （无文案） → `onQueueReorder`
- L2108 `click` <button> 编辑待提交内容（omp.queueEdit） → `startQueueEdit(item)`
- L2118 `click` <button> （无文案） → `runQueuedNow(item.id)`
- L2123 `click` <button> （无文案） → `queue.remove(item.id)`
- L2145 `save` <QueueEditDialog> （无文案） → `commitQueueEdit`
- L2151 `update:open` <QueueConsolidationDialog> （无文案） → `onQueueMergeOpen`
- L2151 `update:groups` <QueueConsolidationDialog> （无文案） → `queueMergeGroups = $event`
- L2151 `confirm` <QueueConsolidationDialog> （无文案） → `applyQueueMerge`
- L2164 `click` <button> 点击放大（omp.messageImageZoom） → `openImagePreview(index, $event.currentTarget)`
- L2173 `click` <button> 移除图片（omp.imageRemove） → `extras.removeImage(index)`
- L2188 `click` <button> 移除附件（omp.attachmentRemove） → `extras.removeAttachment(index)`
- L2194 `accept` <SlashCommandMenu> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `acceptSlash`
- L2194 `hover` <SlashCommandMenu> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `slashIndex = $event`
- L2207 `accept` <FileMentionMenu> （无文案） → `acceptFileMention`
- L2207 `hover` <FileMentionMenu> （无文案） → `fileMentionIndex = $event`
- L2223 `keydown` <ComposerTextarea> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `onKeydown`
- L2223 `keyup` <ComposerTextarea> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `syncCursor`
- L2223 `input` <ComposerTextarea> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `syncCursor`
- L2223 `click` <ComposerTextarea> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `syncCursor`
- L2223 `select` <ComposerTextarea> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `syncCursor`
- L2223 `compositionstart` <ComposerTextarea> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `composing = true`
- L2223 `compositionend` <ComposerTextarea> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `composing = false`
- L2223 `paste` <ComposerTextarea> 向 OMP 提问…（Enter 发送，Shift+Enter 换行）（omp.inputPlaceholder） → `onPaste`
- L2254 `click` <button> 取消（common.cancel） → `dictation.stop()`
- L2266 `click` <button> 添加附件（omp.attachFiles） → `extras.attach`
- L2272 `click` <button> （无文案） → `dictation.toggle`
- L2288 `command` <MyDropdown> （无文案） → `onModeCommand`
- L2322 `click` <button> 优化中…（omp.optimizing） → `optimize`
- L2337 `click` <button> 存为流程（omp.flowSaveCurrent） → `emit('save-flow')`
- L2344 `click` <button> 会话规则（omp.sessionRulePanelTitle） → `emit('open-memories')`
- L2358 `click` <button> 目标（omp.goalTitle） → `goalOpen = true`
- L2370 `click` <button> 恢复原文（omp.restoreOriginal） → `restore`
- L2375 `action` <ComposerMore> 更多输入设置（omp.composerMore） → `onMoreAction`
- L2375 `toggle` <ComposerMore> 更多输入设置（omp.composerMore） → `onMoreToggle`
- L2375 `choose` <ComposerMore> 更多输入设置（omp.composerMore） → `onMoreChoose`
- L2417 `click` <span> 我的终端（omp.hudMyTerminalTitle） → `emit('open-terminal')`
- L2417 `keydown` <span> 我的终端（omp.hudMyTerminalTitle） → `emit('open-terminal')`
- L2417 `keydown` <span> 我的终端（omp.hudMyTerminalTitle） → `emit('open-terminal')`
- L2437 `manage` <ModelPicker> （无文案） → `emit('manage-models')`
- L2449 `manage` <ModelPicker> （无文案） → `emit('manage-models')`
- L2501 `click` <MyButton> 停止（omp.stop） → `stopTurn()`
- L2512 `click` <MyButton> 发送（omp.send） → `submit`
- L2530 `close` <AppImageViewer> （无文案） → `previewOpen = false`
- L2541 `update:model-value` <MyCommandPalette> 搜索历史提问（omp.promptHistoryPlaceholder） → `historyPickerOpen = $event`
- 可达命令数：55
- 引用文案键数：79

</details>

<details>
<summary><code>src/views/workbench/components/ComposerMore.vue</code> · 3 个交互点 · 1 个函数 · 主题 new-session/session</summary>

- L38 `click` <button> （无文案） → `act(item.key)`
- L52 `update:model-value` <MyToggle> （无文案） → `emit('toggle', item.key, $event as boolean)`
- L65 `click` <button> （无文案） → `emit('choose', item.key, option.value)`
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/ComposerTextarea.vue</code> · 0 个交互点 · 2 个函数 · 主题 new-session/session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/ContextPanel.vue</code> · 5 个交互点 · 1 个函数 · 主题 session</summary>

- L300 `update:model-value` <MyToggle> 引擎自动压缩（omp.engineCompactToggle） → `toggleEngineCompaction`
- L313 `click` <MyButton> 交接摘要（omp.actionHandoff） → `emit('run-slash', '/handoff')`
- L320 `click` <MyButton> 清空上下文（omp.actionClearContext） → `emit('clear-context')`
- L325 `click` <MyButton> 压缩上下文（omp.actionCompact） → `emit('run-slash', '/compact')`
- L330 `click` <MyButton> 交接摘要（omp.actionHandoff） → `emit('run-slash', '/handoff')`
- 可达命令数：0
- 引用文案键数：24

</details>

<details>
<summary><code>src/views/workbench/components/DiffCommentDialog.vue</code> · 6 个交互点 · 3 个函数 · 主题 session</summary>

- L92 `update:model-value` <MyDialog> 评论选中的改动（omp.diffCommentTitle） → `emit('close')`
- L103 `keydown` <MyTextArea> 描述这处改动的问题或建议…（omp.diffCommentPlaceholder） → `apply`
- L103 `keydown` <MyTextArea> 描述这处改动的问题或建议…（omp.diffCommentPlaceholder） → `apply`
- L114 `click` <MyButton> 删除评论（omp.reviewCommentDelete） → `remove`
- L115 `click` <MyButton> 取消（common.cancel） → `emit('close')`
- L116 `click` <MyButton> 填入输入框（omp.diffCommentApply） → `apply`
- 可达命令数：0
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/ExpertTeamPicker.vue</code> · 2 个交互点 · 3 个函数 · 主题 new-session/sidebar/session</summary>

- L94 `update:model-value` <MyCheckbox> （无文案） → `(value: boolean | Array<string | number | boolean>) => toggle(team, value === true)`
- L108 `click` <MyButton> 清空绑定（omp.expertTeamPickerClear） → `clear`
- 直接命令：`workflow_list_saved`
- 可达命令数：1
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/ExtensionWidgetCards.vue</code> · 0 个交互点 · 0 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：1

</details>

<details>
<summary><code>src/views/workbench/components/FileMentionMenu.vue</code> · 2 个交互点 · 6 个函数 · 主题 new-session/session</summary>

- L106 `mouseenter` <button> （无文案） → `emit('hover', index)`
- L106 `mousedown` <button> （无文案） → `emit('accept', index)`
- 可达命令数：26
- 引用文案键数：2

</details>

<details>
<summary><code>src/views/workbench/components/FileTreePanel.vue</code> · 9 个交互点 · 26 个函数 · 主题 session</summary>

- L611 `pointerdown` <div> （无文案） → `focusTree`
- L611 `keydown` <div> （无文案） → `onTreeKeydown`
- L614 `command` <MyDropdown> （无文案） → `onBranchCommand`
- L614 `visible-change` <MyDropdown> （无文案） → `onBranchMenuToggle`
- L636 `click` <button> 刷新（omp.gitRefresh） → `refreshGitStatus`
- L656 `node-click` <MyTree> （无文案） → `onNodeClick`
- L680 `pointerdown` <span> （无文案） → `drag.start($event, { path: data.path })`
- L680 `dblclick` <span> （无文案） → `onNodeDblClick(data)`
- L717 `click` <button> （无文案） → `onSearchHit(hit)`
- 直接命令：`git_branches` `git_create_branch` `git_switch_branch`
- 可达命令数：30
- 引用文案键数：16

</details>

<details>
<summary><code>src/views/workbench/components/FileViewPane.vue</code> · 17 个交互点 · 22 个函数 · 主题 session</summary>

- L890 `keydown` <div> 文件预览：{path}（omp.fileViewTitle） → `onRootKeydown`
- L905 `click` <button> 返回文件列表（omp.fileViewBack） → `requestClose`
- L927 `click` <button> 阅读（omp.fileViewTabRead） → `view = 'read'`
- L935 `click` <button> 源码（omp.fileViewTabSource） → `view = 'source'`
- L943 `click` <button> 编辑（omp.fileViewTabEdit） → `view = 'edit'`
- L956 `click` <button> 变更（omp.fileViewTabChanges） → `view = 'changes'`
- L968 `click` <MyButton> 保存修改（Ctrl+S）（omp.fileViewSaveHint） → `save`
- L980 `click` <button> 关闭详情窗口（omp.sideWindowClose） → `requestClose`
- L1017 `pointerdown` <div> （无文案） → `onLinePointerDown($event, line)`
- L1046 `scroll` <textarea> 文件预览：{path}（omp.fileViewTitle） → `syncEditorScroll`
- L1046 `compositionstart` <textarea> 文件预览：{path}（omp.fileViewTitle） → `composing = true`
- L1046 `compositionend` <textarea> 文件预览：{path}（omp.fileViewTitle） → `composing = false`
- L1046 `keydown` <textarea> 文件预览：{path}（omp.fileViewTitle） → `save`
- L1046 `keydown` <textarea> 文件预览：{path}（omp.fileViewTitle） → `save`
- L1046 `keydown` <textarea> 文件预览：{path}（omp.fileViewTitle） → `onEditorTab`
- L1069 `click` <MyButton> （无文案） → `revert`
- L1085 `click` <MyButton> （无文案） → `openGitPanel`
- 直接命令：`git_diff` `git_discard` `git_stage` `git_status` `read_image_file`
- 可达命令数：33
- 引用文案键数：49

</details>

<details>
<summary><code>src/views/workbench/components/FlowComposeDialog.vue</code> · 2 个交互点 · 2 个函数 · 主题 session</summary>

- L164 `click` <MyButton> 取消（common.cancel） → `cancel`
- L165 `click` <MyButton> 生成待审核流程（omp.flowComposeGenerate） → `generate`
- 可达命令数：5
- 引用文案键数：16

</details>

<details>
<summary><code>src/views/workbench/components/FlowLibraryDialog.vue</code> · 11 个交互点 · 13 个函数 · 主题 sidebar</summary>

- L348 `click` <MyButton> 刷新（omp.flowRefresh） → `refresh`
- L351 `click` <MyButton> （无文案） → `openCreate`
- L373 `click` <MyButton> 审核（omp.flowPendingReview） → `reviewDraft(draft)`
- L376 `click` <MyButton> 丢弃（omp.flowPendingDiscard） → `discardDraft(draft)`
- L411 `click` <MyButton> 打开工作流中心（omp.flowOpenWorkflow） → `runEntry(entry)`
- L414 `click` <MyButton> 回填输入框（omp.flowRunPrefill） → `runEntry(entry, 'prefill')`
- L423 `click` <MyButton> 编辑（omp.flowEdit） → `openEdit(entry)`
- L424 `click` <MyButton> 移出流程库（omp.flowRemove） → `dismissEntry(entry)`
- L427 `click` <MyButton> 删除（common.delete） → `removeEntry(entry)`
- L446 `saved` <FlowEditorDialog> （无文案） → `onSaved`
- L446 `dismiss` <FlowEditorDialog> （无文案） → `onEditorDismiss`
- 直接命令：`delete_resource` `delete_skill`
- 可达命令数：12
- 引用文案键数：40

</details>

<details>
<summary><code>src/views/workbench/components/GitBranchPicker.vue</code> · 5 个交互点 · 9 个函数 · 主题 session</summary>

- L277 `click` <MyButton> 初始化 Git 仓库（omp.gitInitRepo） → `initialize`
- L299 `click` <button> 该分支已在其他 worktree 中检出，不能重复检出；可先到 worktree 列表移除或换一个分支（omp.gitBranchOccupied） → `pick(branch)`
- L325 `click` <button> （无文案） → `createBranch`
- L329 `click` <button> AI 生成分支名（omp.gitBranchAiCreate） → `aiGenerateBranch`
- L342 `click` <button> （无文案） → `manage`
- 直接命令：`git_branches` `git_init` `git_status` `git_worktree_list`
- 可达命令数：20
- 引用文案键数：30

</details>

<details>
<summary><code>src/views/workbench/components/GitCommitGraph.vue</code> · 1 个交互点 · 9 个函数 · 主题 session</summary>

- L121 `click` <button> （无文案） → `toggle(node)`
- 直接命令：`git_commit_files`
- 可达命令数：1
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/GitDiffView.vue</code> · 12 个交互点 · 10 个函数 · 主题 session</summary>

- L229 `click` <MyButton> （无文案） → `commentOpen = true`
- L234 `pointerdown` <div> 文件差异，可划选行添加评论（omp.diffCommentGroupLabel） → `focusDiff`
- L234 `keydown` <div> 文件差异，可划选行添加评论（omp.diffCommentGroupLabel） → `onDiffKeydown`
- L244 `pointerdown` <div> （无文案） → `onLinePointerDown($event, index)`
- L260 `pointerdown` <button> 文件已变化，这条评论可能过期（omp.reviewCommentStale） → `（空）`
- L260 `click` <button> 文件已变化，这条评论可能过期（omp.reviewCommentStale） → `editComment(commentForLine(line)!)`
- L276 `close` <DiffCommentDialog> （无文案） → `editingComment = null`
- L276 `saved` <DiffCommentDialog> （无文案） → `reloadComments`
- L276 `deleted` <DiffCommentDialog> （无文案） → `reloadComments`
- L290 `close` <DiffCommentDialog> （无文案） → `commentOpen = false`
- L290 `saved` <DiffCommentDialog> （无文案） → `reloadComments`
- L290 `deleted` <DiffCommentDialog> （无文案） → `reloadComments`
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/workbench/components/GitPanel.vue</code> · 27 个交互点 · 50 个函数 · 主题 session</summary>

- L1040 `click` <button> 变更（omp.gitTabChanges） → `tab = 'changes'`
- L1043 `click` <button> 分支（omp.gitTabBranches） → `tab = 'branches'`
- L1046 `click` <button> 历史（omp.gitTabHistory） → `tab = 'history'`
- L1059 `click` <MyButton> （无文案） → `doFetch`
- L1062 `click` <MyButton> （无文案） → `doPull`
- L1065 `click` <MyButton> 游离 HEAD（omp.gitDetached） → `doPush`
- L1075 `click` <MyButton> 刷新（omp.gitRefresh） → `refresh(true)`
- L1092 `click` <MyButton> 继续（omp.gitOperationContinue） → `continueOperation`
- L1095 `click` <MyButton> 中止（omp.gitOperationAbort） → `abortOperation`
- L1108 `click` <MyButton> 安装便携 Git（omp.gitInstallPortable） → `installGit`
- L1115 `click` <MyButton> 初始化 Git 仓库（omp.gitInitRepo） → `initializeRepo`
- L1135 `click` <MyButton> 全部取消暂存（omp.gitUnstageAll） → `setStaged(group.changes.map((item) => item.path), group.id !== 'staged')`
- L1144 `click` <MyButton> 丢弃（omp.gitDiscard） → `discard(group)`
- L1155 `click` <button> （无文案） → `toggleDiff(change.section, change.path)`
- L1176 `click` <MyButton> 取消暂存（omp.gitUnstage） → `setStaged([change.path], change.section !== 'staged')`
- L1209 `click` <button> （无文案） → `toggleDiff('branch', change.path)`
- L1254 `click` <MyButton> 正在读改动并起草提交信息，大改动可能要几分钟…（omp.gitAiGenerating） → `generateCommitMessage`
- L1279 `click` <MyButton> 提交（omp.gitCommit） → `commit`
- L1298 `click` <MyButton> （无文案） → `openBranchDialog`
- L1327 `click` <button> （无文案） → `switchTo(branch)`
- L1344 `command` <MyDropdown> （无文案） → `(item: MyDropdownItem) => onBranchOperationCommand(item, branch)`
- L1370 `click` <button> 本地已有分支 {name}，直接从本地分支切换即可（omp.gitBranchCheckoutExists） → `checkoutRemote(branch)`
- L1388 `click` <MyButton> 检出（omp.gitBranchCheckout） → `checkoutRemote(branch)`
- L1409 `click` <MyButton> 加载更多（omp.gitLoadMore） → `loadHistory(false)`
- L1422 `update:model-value` <MyDialog> 新建分支（omp.gitCreateBranch） → `branchDialogOpen = $event`
- L1422 `confirm` <MyDialog> 新建分支（omp.gitCreateBranch） → `createBranch`
- L1435 `keyup` <MyInput> 例如 feature/git-panel（omp.gitBranchNamePlaceholder） → `createBranch`
- 直接命令：`git_branch_changes` `git_branch_delete` `git_branches` `git_checkout_remote_branch` `git_commit` `git_create_branch` `git_diff` `git_discard` `git_fetch` `git_init` `git_log` `git_operation` `git_pull` `git_push` `git_stage` `git_status` `git_switch_branch` `install_portable_git` `omp_commit_generate`
- 可达命令数：23
- 引用文案键数：95

</details>

<details>
<summary><code>src/views/workbench/components/GoalChip.vue</code> · 7 个交互点 · 10 个函数 · 主题 new-session/session</summary>

- L199 `click` <button> 目标（omp.goalTitle） → `open = true`
- L289 `click` <MyButton> 丢弃目标（omp.goalDrop） → `dropGoal`
- L290 `click` <MyButton> 恢复（omp.goalResume） → `togglePause`
- L294 `click` <MyButton> 保存目标（omp.goalSave） → `createGoal`
- L299 `click` <MyButton> 清除目标（omp.goalDraftClear） → `clearDraftGoal`
- L302 `click` <MyButton> 取消（common.cancel） → `open = false`
- L303 `click` <MyButton> 设为目标（omp.goalCreate） → `createGoal`
- 可达命令数：0
- 引用文案键数：29

</details>

<details>
<summary><code>src/views/workbench/components/LiveSessionsPanel.vue</code> · 3 个交互点 · 4 个函数 · 主题 home/session</summary>

- L137 `open-auto-focus` <MyPopover> （无文案） → `keepFocusOnTrigger`
- L177 `click` <button> （无文案） → `openRow(row)`
- L199 `click` <button> 结束会话进程（释放内存，记录保留）（omp.killSession） → `closeRow(row)`
- 可达命令数：11
- 引用文案键数：5

</details>

<details>
<summary><code>src/views/workbench/components/MarkdownCodeBlock.vue</code> · 3 个交互点 · 2 个函数 · 主题 session</summary>

- L73 `click` <button> 展开代码块（omp.codeBlockExpand） → `toggleCollapsed`
- L88 `click` <button> 自动换行（omp.codeBlockWrap） → `wrap = !wrap`
- L99 `click` <button> 复制（omp.copyRawOutput） → `copyCode`
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/workbench/components/MessageMarkdown.vue</code> · 5 个交互点 · 13 个函数 · 主题 session</summary>

- L461 `click` <div> （无文案） → `onContentClick`
- L461 `dblclick` <div> （无文案） → `onContentDblClick`
- L498 `click` <button> （无文案） → `toggleCollapsed`
- L508 `click` <button> （无文案） → `toggleCollapsed`
- L518 `close` <AppImageViewer> （无文案） → `imagePreviewOpen = false`
- 直接命令：`open_in_app` `open_url` `read_image_file`
- 可达命令数：10
- 引用文案键数：5

</details>

<details>
<summary><code>src/views/workbench/components/MessageRow.vue</code> · 19 个交互点 · 10 个函数 · 主题 session</summary>

- L334 `click` <button> 点击放大（omp.messageImageZoom） → `openImagePreview(index, $event.currentTarget)`
- L346 `close` <AppImageViewer> （无文案） → `previewOpen = false`
- L355 `click` <button> （无文案） → `toggleThinking`
- L367 `plan-block-click` <MessageMarkdown> （无文案） → `onBlockClick`
- L367 `collapse-change` <MessageMarkdown> （无文案） → `(state: { collapsed: boolean; userToggled: boolean }) => emit('collapse-change', { markdown: stat…`
- L387 `open-file` <ToolCard> （无文案） → `(path: string) => emit('open-file', path)`
- L387 `expanded-change` <ToolCard> （无文案） → `(expanded: boolean) => emit('collapse-change', { tools: { [segment.tool.id]: { expanded, userTogg…`
- L387 `open-preview` <ToolCard> （无文案） → `(details: BrowserDetailsView) => emit('open-preview', details)`
- L399 `open-file` <ToolGroupRow> （无文案） → `(path: string) => emit('open-file', path)`
- L399 `expanded-change` <ToolGroupRow> （无文案） → `(expanded: boolean) => emit('collapse-change', { tools: { [`group:${segment.key}`]: { expanded, u…`
- L399 `tool-expanded-change` <ToolGroupRow> （无文案） → `(toolId: string, expanded: boolean) => emit('collapse-change', { tools: { [toolId]: { expanded, u…`
- L399 `open-preview` <ToolGroupRow> （无文案） → `(details: BrowserDetailsView) => emit('open-preview', details)`
- L424 `click` <MyButton> 按计划执行（omp.planRun） → `emit('plan-run')`
- L427 `click` <MyButton> 调整计划（omp.planAdjust） → `emit('plan-adjust')`
- L442 `click` <MyButton> 清空批注（omp.planAnnotateClear） → `clearNotes`
- L451 `click` <MyButton> 按批注修订（omp.planAnnotateSend） → `emit('plan-annotate-send')`
- L468 `click` <button> 删除这条批注（omp.planNoteRemove） → `removeNote(note.block)`
- L478 `update:model-value` <MyTextArea> 这段要怎么改？（omp.planNotePlaceholder） → `(value: string) => updateNote(note.block, value)`
- L488 `update:model-value` <MyTextArea> 整份计划的补充意见（可选）（omp.planNoteGlobalPlaceholder） → `updateGlobal`
- 可达命令数：12
- 引用文案键数：23

</details>

<details>
<summary><code>src/views/workbench/components/ModelBreakdownList.vue</code> · 0 个交互点 · 1 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：2

</details>

<details>
<summary><code>src/views/workbench/components/ModelPicker.vue</code> · 8 个交互点 · 15 个函数 · 主题 new-session/session</summary>

- L464 `open-auto-focus` <MyPopover> 模型选择（omp.modelPickerLabel） → `（空）`
- L464 `update:model-value` <MyPopover> 模型选择（omp.modelPickerLabel） → `onVisibleChange`
- L476 `keydown` <button> 默认模型（留空用 omp 配置）（omp.modelPlaceholder） → `onTriggerKeydown`
- L509 `click` <button> （无文案） → `pick(model.selector)`
- L536 `click` <button> （无文案） → `pick(model.selector)`
- L566 `click` <MyCascadeMenu> 默认模型（留空用 omp 配置）（omp.modelPlaceholder） → `onCascadeClick`
- L566 `select` <MyCascadeMenu> 默认模型（留空用 omp 配置）（omp.modelPlaceholder） → `onCascadeSelect`
- L601 `click` <button> （无文案） → `manage`
- 可达命令数：4
- 引用文案键数：12

</details>

<details>
<summary><code>src/views/workbench/components/PersonaChip.vue</code> · 3 个交互点 · 3 个函数 · 主题 new-session/session</summary>

- L83 `click` <button> （无文案） → `pick(item)`
- L100 `click` <button> 取消选中（omp.personaClear） → `clear`
- L101 `click` <MyButton> 管理人格库（omp.personaManage） → `manage`
- 可达命令数：11
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/ProjectMenu.vue</code> · 6 个交互点 · 2 个函数 · 主题 home/new-session</summary>

- L59 `update:model-value` <MyPopover> （无文案） → `onOpenChange`
- L68 `keydown` <div> （无文案） → `onOpenChange(false)`
- L83 `click` <button> （无文案） → `emit('create'); onOpenChange(false)`
- L87 `click` <button> （无文案） → `emit('createRemote'); onOpenChange(false)`
- L100 `click` <button> （无文案） → `choose(project)`
- L117 `click` <button> （无文案） → `choose(project)`
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/workbench/components/ProjectTypeBadge.vue</code> · 0 个交互点 · 0 个函数 · 主题 home/new-session/sidebar</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/QuestionHistoryPanel.vue</code> · 5 个交互点 · 11 个函数 · 主题 session</summary>

- L341 `click` <button> 关闭（common.close） → `emit('update:modelValue', false)`
- L391 `click` <button> 跳转（omp.jumpToQuestion） → `row.messageId ? jump(row) : jumpToUnloaded(row)`
- L420 `click` <button> 从这里创建分支（omp.sessionTreeBranchAction） → `branchFrom(row)`
- L436 `click` <button> 另存为新会话（omp.sessionTreeForkAction） → `forkFrom(row)`
- L448 `click` <button> 复制问题（omp.copyQuestion） → `copyQuestion(row.text)`
- 可达命令数：17
- 引用文案键数：29

</details>

<details>
<summary><code>src/views/workbench/components/QueueConsolidationDialog.vue</code> · 6 个交互点 · 4 个函数 · 主题 session</summary>

- L68 `update:model-value` <MyDialog> 确认待提交整合方案（omp.queueMergeTitle） → `emit('update:open', $event)`
- L87 `click` <MyIconButton> 上移一组（omp.queueMergeUp） → `move(index, -1)`
- L88 `click` <MyIconButton> 下移一组（omp.queueMergeDown） → `move(index, 1)`
- L89 `click` <MyButton> 拆分为单独任务（omp.queueMergeSplit） → `unmerge(index)`
- L102 `click` <MyButton> 取消（common.cancel） → `emit('update:open', false)`
- L103 `click` <MyButton> 确认整合（omp.queueMergeApply） → `confirm`
- 可达命令数：0
- 引用文案键数：9

</details>

<details>
<summary><code>src/views/workbench/components/QueueEditDialog.vue</code> · 6 个交互点 · 5 个函数 · 主题 session</summary>

- L130 `update:model-value` <MyDialog> 编辑待提交内容（omp.queueEditTitle） → `emit('update:open', $event)`
- L150 `click` <MyButton> （无文案） → `addAttachments`
- L162 `click` <button> 删除（common.delete） → `removeImage(index)`
- L182 `click` <button> 删除（common.delete） → `removeAttachment(index)`
- L197 `click` <MyButton> 取消（common.cancel） → `emit('update:open', false)`
- L200 `click` <MyButton> 保存（common.save） → `save`
- 直接命令：`read_image_file`
- 可达命令数：19
- 引用文案键数：10

</details>

<details>
<summary><code>src/views/workbench/components/QuickPromptBar.vue</code> · 7 个交互点 · 10 个函数 · 主题 home/new-session/session</summary>

- L276 `click` <button> （无文案） → `emit('select', item.prompt)`
- L279 `click` <button> 删除临时提示词（omp.tempPromptRemove） → `removeTemp(item)`
- L290 `click` <button> 新增临时提示词（omp.tempPromptAdd） → `openAdd`
- L295 `click` <button> 提示词管理：维护长期提示词（全局 / 业务类型 / 项目）（omp.tempPromptManageTip） → `emit('manage')`
- L306 `click` <button> （无文案） → `emit('select', item.prompt)`
- L332 `click` <button> （无文案） → `onSelectHidden(item.id, item.prompt)`
- L374 `confirm` <MyDialog> 新增临时提示词（omp.tempPromptAddTitle） → `confirmAdd`
- 可达命令数：14
- 引用文案键数：13

</details>

<details>
<summary><code>src/views/workbench/components/RecycleBinDialog.vue</code> · 5 个交互点 · 10 个函数 · 主题 sidebar</summary>

- L270 `click` <MyButton> 恢复（omp.recycleRestore） → `restoreProject(row.key)`
- L273 `click` <MyButton> 彻底删除（omp.recycleDeleteForever） → `deleteProjectForever(row.key, row.name)`
- L301 `click` <MyButton> 恢复（omp.recycleRestore） → `restoreSession(row.id)`
- L304 `click` <MyButton> 彻底删除（omp.recycleDeleteForever） → `deleteSessionForever(row.id, row.name)`
- L318 `click` <MyButton> 彻底删除（omp.recycleDeleteForever） → `deleteDuplicatesForever`
- 直接命令：`delete_sessions` `list_session_duplicates`
- 可达命令数：12
- 引用文案键数：22

</details>

<details>
<summary><code>src/views/workbench/components/RemoteDirPicker.vue</code> · 9 个交互点 · 3 个函数 · 主题 home</summary>

- L68 `update:model-value` <MyDialog> 选择远端目录（omp.remoteDev.chooseDirTitle） → `emit('update:modelValue', $event)`
- L76 `click` <MyButton> （无文案） → `go(parentPath)`
- L79 `keyup` <MyInput> （无文案） → `go(path)`
- L80 `click` <MyButton> 跳转（omp.remoteDev.go） → `go(path)`
- L83 `update:model-value` <MyToggle> （无文案） → `load`
- L88 `dblclick` <button> （无文案） → `go(entry.path)`
- L88 `click` <button> （无文案） → `path = entry.path`
- L105 `click` <MyButton> 取消（common.cancel） → `emit('update:modelValue', false)`
- L106 `click` <MyButton> 选择此目录（omp.remoteDev.chooseHere） → `choose`
- 可达命令数：22
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/RemoteGitPanel.vue</code> · 2 个交互点 · 3 个函数 · 主题 session</summary>

- L86 `click` <MyButton> （无文案） → `refresh`
- L96 `click` <button> （无文案） → `openDiff(change.path)`
- 可达命令数：22
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/RemoteProjectDialog.vue</code> · 7 个交互点 · 2 个函数 · 主题 home/new-session</summary>

- L101 `update:model-value` <MyDialog> 新建远程项目（omp.remoteDev.newProject） → `emit('update:modelValue', $event)`
- L105 `click` <MyButton> 去添加主机（omp.remoteDev.goAddHost） → `emit('manageHosts')`
- L121 `click` <MyButton> 浏览…（omp.remoteDev.browse） → `dirPickerOpen = true`
- L126 `update:model-value` <MyRadioGroup> 应用类型（omp.remoteDev.backendLabel） → `(value) => (backend = value === 'hermes' ? 'hermes' : 'omp')`
- L145 `click` <MyButton> 取消（common.cancel） → `close`
- L146 `click` <MyButton> 添加（omp.remoteDev.addAction） → `save`
- L151 `select` <RemoteDirPicker> （无文案） → `path = $event`
- 可达命令数：30
- 引用文案键数：17

</details>

<details>
<summary><code>src/views/workbench/components/ScheduleManagerDialog.vue</code> · 17 个交互点 · 20 个函数 · 主题 sidebar</summary>

- L420 `click` <MyButton> （无文案） → `startCreate`
- L446 `click` <div> （无文案） → `（空）`
- L447 `change` <el-switch> （无文案） → `(value: string | number | boolean) => store.upsertTask({ ...task, enabled: Boolean(value) })`
- L454 `click` <MyIconButton> 立即执行（omp.schedRunNow） → `runNow(task)`
- L462 `click` <MyIconButton> 执行记录（omp.schedHistory） → `openHistory(task)`
- L463 `click` <MyIconButton> 编辑（omp.capEdit） → `startEdit(task)`
- L464 `click` <MyIconButton> 移除（omp.remove） → `removeTask(task)`
- L485 `click` <MyButton> 选择文件夹…（omp.schedPickFolder） → `chooseProjectFolder`
- L547 `manage` <ModelPicker> （无文案） → `manageModels`
- L575 `click` <MyButton> （无文案） → `addAttachments`
- L585 `click` <MyButton> 移除（omp.remove） → `editing.attachments.splice(index, 1)`
- L598 `click` <MyButton> 立即执行（omp.schedRunNow） → `runNow(historyFor)`
- L600 `click` <MyButton> 返回（nav.back） → `historyFor = null`
- L614 `click` <MyButton> 打开会话（omp.schedOpenSession） → `openSession(historyFor, run)`
- L626 `click` <MyButton> 优化提示词（omp.optimizePrompt） → `optimizeDraft`
- L627 `click` <MyButton> 取消（common.cancel） → `cancelEdit`
- L628 `click` <MyButton> 保存（common.save） → `saveEditing`
- 直接命令：`list_omp_models` `pick_directory`
- 可达命令数：19
- 引用文案键数：55

</details>

<details>
<summary><code>src/views/workbench/components/SessionChangesPanel.vue</code> · 10 个交互点 · 14 个函数 · 主题 session</summary>

- L203 `click` <button> 撤销历史（omp.sessionChangesHistory） → `rewindHistoryOpen = true`
- L218 `click` <button> 撤销本会话全部修改（omp.sessionChangesUndoAll） → `startRewind(rewindableFiles.map((item) => item.path))`
- L229 `click` <button> 刷新（omp.sessionChangesRefresh） → `changes.refresh`
- L242 `dirty-change` <FileViewPane> （无文案） → `onFileDirty`
- L242 `close` <FileViewPane> （无文案） → `closePreview`
- L263 `click` <button> （无文案） → `openFile(item.root, item.path)`
- L280 `click` <button> 撤销此文件的修改（omp.sessionChangesUndoFile） → `startRewind([item.path])`
- L295 `click` <button> 重新应用（omp.sessionChangesReapply） → `reapplyFile(item.path)`
- L314 `confirm` <MyDialog> 撤销文件改动（omp.sessionChangesUndoTitle） → `confirmRewind`
- L376 `click` <button> 重新应用（omp.sessionChangesReapply） → `reapplyHistory(entry)`
- 可达命令数：39
- 引用文案键数：42

</details>

<details>
<summary><code>src/views/workbench/components/SessionChangesPill.vue</code> · 2 个交互点 · 3 个函数 · 主题 session</summary>

- L82 `click` <button> 查看全部变更（omp.sessionChangesAll） → `openAll`
- L88 `click` <button> （无文案） → `openFile(item.root, item.path)`
- 可达命令数：29
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/SessionMemoriesPanel.vue</code> · 17 个交互点 · 11 个函数 · 主题 session</summary>

- L214 `update:model-value` <MyDialog> （无文案） → `emit('update:modelValue', $event)`
- L224 `click` <button> 会话记忆（omp.sessionMemoryPanelTitle） → `activeTab = 'memory'`
- L227 `click` <button> 路径护栏（omp.sessionGuardPanelTitle） → `activeTab = 'guard'`
- L237 `click` <MyButton> （无文案） → `startCreate`
- L255 `update:model-value` <MyCheckbox> （无文案） → `(value) => toggleMemory(row.id, Boolean(value))`
- L264 `click` <button> 编辑（omp.sessionMemoryEdit） → `startEdit(row.id, row.name, row.body)`
- L267 `click` <button> 删除（omp.sessionMemoryDelete） → `removeMemory(row.id, row.name)`
- L283 `click` <MyButton> 取消（common.cancel） → `resetEditor`
- L284 `click` <MyButton> 保存（common.save） → `saveMemory`
- L296 `click` <MyButton> （无文案） → `startCreate`
- L314 `update:model-value` <MyCheckbox> （无文案） → `(value) => toggleGuardrail(row.id, Boolean(value))`
- L324 `click` <button> 编辑护栏（omp.sessionGuardEdit） → `startEdit(row.id, row.name, '', row.allow)`
- L327 `click` <button> 删除护栏（omp.sessionGuardDelete） → `removeGuardrail(row.id, row.name)`
- L343 `click` <MyButton> 取消（common.cancel） → `resetEditor`
- L344 `click` <MyButton> 保存（common.save） → `saveGuardrail`
- L354 `click` <MyButton> 重开会话（omp.sessionMemoryRestart） → `restart`
- L357 `click` <MyButton> 关闭（common.close） → `close`
- 可达命令数：0
- 引用文案键数：43

</details>

<details>
<summary><code>src/views/workbench/components/SessionNameBar.vue</code> · 2 个交互点 · 0 个函数 · 主题 session</summary>

- L35 `click` <button> 单击展开/收起会话信息栏，双击打开会话详情（omp.sessionNameBarTip） → `emit('toggle')`
- L35 `dblclick` <button> 单击展开/收起会话信息栏，双击打开会话详情（omp.sessionNameBarTip） → `emit('open-details')`
- 可达命令数：0
- 引用文案键数：1

</details>

<details>
<summary><code>src/views/workbench/components/SessionStatsDialog.vue</code> · 2 个交互点 · 3 个函数 · 主题 sidebar/session</summary>

- L128 `update:model-value` <MyDialog> 项目会话统计（omp.sessionStatsTitle） → `emit('update:modelValue', $event)`
- L154 `click` <MyButton> 关闭（omp.aboutClose） → `close`
- 直接命令：`get_usage_stats`
- 可达命令数：1
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/SessionSyncDialog.vue</code> · 8 个交互点 · 9 个函数 · 主题 sidebar</summary>

- L224 `update:model-value` <MyDialog> 会话同步（omp.sessionSyncTitle） → `emit('update:modelValue', $event)`
- L234 `click` <button> 推送到远程（omp.sessionSyncTabPush） → `tab = 'push'`
- L243 `click` <button> 从远程拉取（omp.sessionSyncTabPull） → `tab = 'pull'`
- L268 `change` <input> （无文案） → `toggleProjectAuto(($event.target as HTMLInputElement).checked)`
- L278 `click` <MyButton> （无文案） → `runPush`
- L295 `click` <button> （无文案） → `selectPull(item)`
- L315 `click` <MyButton> 选择本地文件夹（omp.sessionSyncPickDir） → `chooseTargetDir`
- L321 `click` <MyButton> （无文案） → `runPull`
- 直接命令：`list_sessions` `pick_directory` `remote_session_list`
- 可达命令数：18
- 引用文案键数：24

</details>

<details>
<summary><code>src/views/workbench/components/SlashCommandMenu.vue</code> · 4 个交互点 · 9 个函数 · 主题 new-session/session</summary>

- L151 `mouseenter` <button> （无文案） → `emit('hover', index)`
- L151 `mousedown` <button> （无文案） → `emit('accept', index)`
- L191 `mouseenter` <button> （无文案） → `emit('hover', index)`
- L191 `mousedown` <button> （无文案） → `emit('accept', index)`
- 可达命令数：0
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/workbench/components/SubagentPanel.vue</code> · 6 个交互点 · 8 个函数 · 主题 session</summary>

- L203 `update:model-value` <MyDialog> 后台子智能体（omp.subagentConsoleTitle） → `emit('update:modelValue', $event)`
- L221 `click` <button> （无文案） → `selectSubagent(item.id)`
- L253 `click` <MyButton> 取消（omp.subagentCancel） → `cancelSubagent(selected.id)`
- L265 `click` <button> （无文案） → `pullTranscript`
- L294 `keydown` <MyInput> 给这个子智能体发一条指示…（omp.subagentSteerPlaceholder） → `onSteerKeydown`
- L301 `click` <MyButton> 发送（omp.subagentSteerSend） → `steerSubagent`
- 可达命令数：20
- 引用文案键数：21

</details>

<details>
<summary><code>src/views/workbench/components/SvgChartBlock.vue</code> · 2 个交互点 · 13 个函数 · 主题 session</summary>

- L256 `command` <MyDropdown> （无文案） → `onCommand`
- L269 `error` <img> （无文案） → `renderFailed = true`
- 直接命令：`save_export_file`
- 可达命令数：4
- 引用文案键数：16

</details>

<details>
<summary><code>src/views/workbench/components/TaskHudPanel.vue</code> · 11 个交互点 · 14 个函数 · 主题 session</summary>

- L332 `click` <button> （无文案） → `toggleSection(chip)`
- L349 `click` <button> 展开（omp.todoExpand） → `collapsed = !collapsed`
- L364 `click` <button> （无文案） → `myTerminalOpen = !myTerminalOpen`
- L371 `click` <button> （无文案） → `emit('open-terminal')`
- L380 `click` <button> （无文案） → `procOpen = !procOpen`
- L413 `click` <button> （无文案） → `terminalOpen = !terminalOpen`
- L419 `click` <button> 停止全部运行中的命令（omp.hudStopTerminal） → `emit('stop-terminal')`
- L434 `click` <button> （无文案） → `emit('select-run', run.id)`
- L462 `click` <button> （无文案） → `agentsOpen = !agentsOpen`
- L471 `click` <button> （无文案） → `emit('select-agent', agent.id)`
- L507 `click` <button> 停止这个子智能体（omp.hudStopAgent） → `emit('stop-agent', agent.id)`
- 可达命令数：0
- 引用文案键数：14

</details>

<details>
<summary><code>src/views/workbench/components/TaskSidePanel.vue</code> · 19 个交互点 · 15 个函数 · 主题 session</summary>

- L269 `click` <div> （无文案） → `selectTab(tab.key)`
- L269 `keydown` <div> （无文案） → `selectTab(tab.key)`
- L269 `keydown` <div> （无文案） → `selectTab(tab.key)`
- L284 `click` <button> 关闭「{name}」面板（omp.sideWindowClosePanel） → `closePanel(tab.key)`
- L295 `command` <MyDropdown> （无文案） → `onAddCommand`
- L300 `click` <button> 关闭详情窗口（omp.sideWindowClose） → `closeWindow`
- L316 `click` <button> （无文案） → `focusAgent(agent.id)`
- L333 `click` <button> （无文案） → `emit('open-subagents')`
- L347 `click` <button> （无文案） → `focusAgent(agent.id)`
- L357 `close` <AgentDetailPanel> （无文案） → `sessionUi.focusedAgentId = ''`
- L375 `click` <button> （无文案） → `focusRun(run.id)`
- L389 `click` <button> （无文案） → `focusRun(run.id)`
- L399 `close` <TerminalRunPanel> （无文案） → `sessionUi.focusedRunId = ''`
- L407 `open-file` <FileTreePanel> （无文案） → `openFileFromTree`
- L414 `dirty-change` <FileViewPane> （无文案） → `sessionUi.fileDraftDirty = $event`
- L414 `close` <FileViewPane> （无文案） → `closeFilePreview`
- L430 `dirty-change` <SessionChangesPanel> （无文案） → `sessionUi.fileDraftDirty = $event`
- L430 `consume-preselect` <SessionChangesPanel> （无文案） → `sessionUi.changePreselect = null`
- L457 `update:url` <BrowserPreviewPanel> （无文案） → `sessionUi.previewUrl = $event`
- 可达命令数：59
- 引用文案键数：15

</details>

<details>
<summary><code>src/views/workbench/components/TerminalDock.vue</code> · 7 个交互点 · 10 个函数 · 主题 session</summary>

- L155 `mousedown` <div> 拖拽调整终端高度（omp.terminalDockResize） → `startResize`
- L172 `click` <button> 新建终端（omp.terminalNewTab） → `terminalStore.addTab(ownerKey, cwd)`
- L177 `click` <button> 收起终端面板（后台继续运行）（omp.closeTerminal） → `terminalStore.close()`
- L185 `click` <div> （无文案） → `activateTab(tab.id)`
- L185 `keydown` <div> （无文案） → `activateTab(tab.id)`
- L185 `keydown` <div> （无文案） → `activateTab(tab.id)`
- L200 `click` <button> 关闭这个终端（omp.terminalCloseTab） → `terminalStore.closeTab(tab.id)`
- 可达命令数：8
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/workbench/components/TerminalRunPanel.vue</code> · 1 个交互点 · 0 个函数 · 主题 session</summary>

- L87 `click` <button> 关闭详情（omp.agentClose） → `emit('close')`
- 可达命令数：0
- 引用文案键数：9

</details>

<details>
<summary><code>src/views/workbench/components/TerminalView.vue</code> · 0 个交互点 · 8 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 直接命令：`pty_input` `pty_resize` `pty_start` `pty_stop`
- 可达命令数：8
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/TodayUsageWidget.vue</code> · 2 个交互点 · 6 个函数 · 主题 sidebar</summary>

- L234 `update:model-value` <MySegmented> （无文案） → `onDimChange`
- L241 `click` <button> （无文案） → `onDimChange(option.value)`
- 直接命令：`get_usage_stats`
- 可达命令数：5
- 引用文案键数：10

</details>

<details>
<summary><code>src/views/workbench/components/ToolCard.vue</code> · 5 个交互点 · 7 个函数 · 主题 session</summary>

- L472 `click` <button> （无文案） → `toggleExpanded`
- L504 `click` <button> 查看 {path} 的改动（omp.toolOpenFileTip） → `emit('open-file', filePath)`
- L514 `click` <button> 打开预览（omp.browserPreviewOpen） → `emit('open-preview', props.tool.browserDetails)`
- L558 `click` <button> 查看第 {n} 张图片（omp.toolImageOpen） → `openImagePreview(index, $event.currentTarget)`
- L569 `close` <AppImageViewer> （无文案） → `previewOpen = false`
- 可达命令数：6
- 引用文案键数：18

</details>

<details>
<summary><code>src/views/workbench/components/ToolGroupRow.vue</code> · 4 个交互点 · 1 个函数 · 主题 session</summary>

- L122 `click` <button> （无文案） → `toggleExpanded`
- L138 `open-file` <ToolCard> （无文案） → `(path: string) => emit('open-file', path)`
- L138 `expanded-change` <ToolCard> （无文案） → `(expanded: boolean) => emit('tool-expanded-change', tool.id, expanded)`
- L138 `open-preview` <ToolCard> （无文案） → `(details: BrowserDetailsView) => emit('open-preview', details)`
- 可达命令数：6
- 引用文案键数：3

</details>

<details>
<summary><code>src/views/workbench/components/TranscriptPane.vue</code> · 39 个交互点 · 48 个函数 · 主题 session</summary>

- L1811 `click` <button> （无文案） → `forceExpanded = forceExpanded === false ? true : false`
- L1826 `click` <button> （无文案） → `sessionUi.proseOnly = !sessionUi.proseOnly`
- L1841 `click` <button> 取消重试（omp.engineRetryCancel） → `cancelEngineRetry`
- L1872 `click` <button> 重试（omp.historyRetry） → `loadFullHistory`
- L1880 `click` <button> 导出 HTML（omp.historyExport） → `exportSessionHtml`
- L1918 `click` <button> 压缩上下文（omp.actionCompact） → `emit('run-slash', '/compact')`
- L1954 `run-slash` <ContextPanel> （无文案） → `(command) => emit('run-slash', command)`
- L1954 `toggle-engine-compaction` <ContextPanel> （无文案） → `toggleEngineCompaction`
- L1954 `clear-context` <ContextPanel> （无文案） → `clearContext`
- L1995 `toggle-session-mcp` <CapabilityPanel> （无文案） → `(name: string, allowed: boolean, unlisted: boolean) => emit('toggle-session-mcp', name, allowed, …`
- L1995 `run-command` <CapabilityPanel> （无文案） → `(command) => emit('run-slash', command)`
- L2019 `click` <button> 关闭（common.close） → `sessionUi.infoOpen = false`
- L2026 `click` <button> 复制 ID（omp.copyId） → `copySessionId`
- L2033 `keyup` <el-input> （无文案） → `saveRename`
- L2034 `click` <button> 保存（common.save） → `saveRename`
- L2038 `click` <button> 改名（omp.renameName） → `startRename`
- L2051 `click` <button> 打开目录（omp.openDir） → `openSessionDir`
- L2058 `click` <MyButton> 导出 HTML（omp.historyExport） → `exportSessionHtml`
- L2067 `click` <MyButton> 生成分享链接（omp.shareAction） → `shareSession`
- L2079 `click` <MyButton> 关闭任务（omp.closeTask） → `sessionUi.infoOpen = false; emit('close')`
- L2085 `scroll` <div> （无文案） → `onScroll`
- L2085 `pointerdown` <div> （无文案） → `onPointerDown`
- L2085 `wheel` <div> （无文案） → `markUserScroll`
- L2085 `touchmove` <div> （无文案） → `markUserScroll`
- L2085 `keydown` <div> （无文案） → `onKeydown`
- L2122 `plan-run` <MessageRow> （无文案） → `emit('plan-run')`
- L2122 `plan-adjust` <MessageRow> （无文案） → `emit('plan-adjust')`
- L2122 `plan-notes-change` <MessageRow> （无文案） → `(draft: PlanAnnotationDraft | null) => emit('plan-notes-change', row.message.id, draft)`
- L2122 `plan-annotate-send` <MessageRow> （无文案） → `emit('plan-annotate-send', row.message.id)`
- L2122 `open-file` <MessageRow> （无文案） → `(path: string) => emit('open-file', path)`
- L2122 `open-preview` <MessageRow> （无文案） → `(details: BrowserDetailsView) => emit('open-preview', details)`
- L2122 `collapse-change` <MessageRow> （无文案） → `(patch: MessageCollapsePatch) => { patchMessageCollapse(props.session.tabId, row.message.id, patc…`
- L2168 `click` <button> 完整渲染（omp.transcriptRenderMode） → `renderAllMessages = !renderAllMessages`
- L2180 `click` <button> 历史问题（omp.historyQuestions） → `toggleHistory`
- L2192 `click` <button> 侧问（omp.btwTitle） → `emit('toggle-btw')`
- L2203 `click` <button> 回到底部（omp.backToBottom） → `scrollToBottom`
- L2215 `jump` <QuestionHistoryPanel> （无文案） → `jumpToMessage`
- L2215 `branched` <QuestionHistoryPanel> （无文案） → `(text) => emit('branched', text)`
- L2215 `session-switched` <QuestionHistoryPanel> （无文案） → `emit('session-switched')`
- 直接命令：`open_html_export` `open_in_app` `session_usage`
- 可达命令数：32
- 引用文案键数：67

</details>

<details>
<summary><code>src/views/workbench/components/TranscriptRawOutput.vue</code> · 5 个交互点 · 5 个函数 · 主题 session</summary>

- L140 `overflow` <MyRawOutput> （无文案） → `handleOverflow`
- L177 `click` <button> （无文案） → `copy(savedFile.path)`
- L181 `click` <button> （无文案） → `openOutputFolder`
- L187 `click` <button> （无文案） → `copy(props.text)`
- L202 `click` <button> 复制（omp.copyRawOutput） → `copy(props.text)`
- 直接命令：`open_in_app` `save_transcript_output`
- 可达命令数：2
- 引用文案键数：10

</details>

<details>
<summary><code>src/views/workbench/components/UiRequestDialog.vue</code> · 36 个交互点 · 71 个函数 · 主题 session</summary>

- L1852 `focus` <button> （无文案） → `selectIndex = index`
- L1852 `click` <button> （无文案） → `confirmSelect(option.value)`
- L1930 `keydown` <MyInput> 输入你的回答（多项可在此一并说明，回车提交）（omp.askCustomPlaceholder） → `confirmSelectCustom`
- L1943 `keydown` <MyInput> （无文案） → `confirmInput`
- L1974 `click` <MyButton> 上一题（omp.askPreviousQuestion） → `askGoPage(-1)`
- L1984 `click` <MyButton> 下一题（omp.askNextQuestion） → `askGoPage(1)`
- L2010 `click` <MyButton> 我自己选（omp.askTimeoutStopCountdown） → `stopAskTimerByUser`
- L2026 `focus` <button> （无文案） → `askHighlight = index`
- L2026 `click` <button> （无文案） → `toggleAskOption(askCurrent.id, option.label)`
- L2063 `focus` <MyInput> 自定义回答（omp.askCustomLabel） → `focusAskCustom(askCurrent.id)`
- L2063 `keydown` <MyInput> 自定义回答（omp.askCustomLabel） → `confirmAskCustom`
- L2090 `click` <button> 点击放大（omp.messageImageZoom） → `openDeckMediaPreview(cardIndex, mediaIndex, $event.currentTarget)`
- L2110 `click` <button> （无文案） → `chooseDeckOption(card.name, side.value)`
- L2141 `click` <button> 第 {page} 页有未填必填项（omp.formMissingPageHint） → `formJumpPage(formIncompletePages[0])`
- L2151 `click` <MyButton> 上一页（omp.formPrevPage） → `formGoPage(-1)`
- L2161 `click` <button> （无文案） → `formJumpPage(idx)`
- L2177 `click` <MyButton> 下一页（omp.formNextPage） → `formGoPage(1)`
- L2204 `click` <button> （无文案） → `toggleFormChoice(field, option.value, $event)`
- L2272 `focus` <MyInput> 自定义回答（omp.askCustomLabel） → `focusFormCustom(field)`
- L2272 `update:model-value` <MyInput> 自定义回答（omp.askCustomLabel） → `(value: string) => updateFormCustom(field, value)`
- L2283 `update:model-value` <MyTextArea> （无文案） → `(value: string) => { formDraft(field.name).text = value }`
- L2290 `update:model-value` <MyInput> （无文案） → `(value: string) => { formDraft(field.name).text = value }`
- L2302 `click` <button> 点击放大（omp.messageImageZoom） → `openMediaPreview(section.sectionIndex, mediaIndex, $event.currentTarget)`
- L2347 `click` <MyButton> 取消（common.cancel） → `cancel`
- L2348 `click` <MyButton> 确认（common.confirm） → `confirmMultiSelectDone`
- L2360 `click` <MyButton> 否（common.no） → `confirmBoolean(false)`
- L2361 `click` <MyButton> 是（common.yes） → `confirmBoolean(true)`
- L2372 `click` <MyButton> 取消（common.cancel） → `cancel`
- L2373 `click` <MyButton> 继续（omp.askNext） → `askAdvance`
- L2384 `click` <MyButton> 取消（common.cancel） → `cancel`
- L2385 `click` <MyButton> 确认（common.confirm） → `request.kind === 'input' ? confirmInput() : confirmEditor()`
- L2396 `click` <MyButton> 取消（common.cancel） → `cancel`
- L2397 `click` <MyButton> 上一页（omp.formPrevPage） → `formGoPage(-1)`
- L2401 `click` <MyButton> 下一页（omp.formNextPage） → `formAdvance`
- L2408 `click` <MyButton> 关闭（common.close） → `cancel`
- L2412 `close` <AppImageViewer> （无文案） → `mediaPreviewOpen = false`
- 直接命令：`open_url` `read_image_file`
- 可达命令数：6
- 引用文案键数：44

</details>

<details>
<summary><code>src/views/workbench/components/UsageBreakdownGrid.vue</code> · 0 个交互点 · 0 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/workbench/components/UsageSummaryRows.vue</code> · 0 个交互点 · 0 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/workbench/components/WorkflowPanel.vue</code> · 20 个交互点 · 26 个函数 · 主题 session</summary>

- L637 `update:model-value` <MyDialog> 工作流中心（omp.workflowCenterTitle） → `emit('update:modelValue', $event)`
- L650 `click` <button> 工作流（omp.workflowSaved） → `tab = 'saved'`
- L651 `click` <button> 运行记录（omp.workflowRuns） → `tab = 'runs'`
- L654 `click` <MyButton> （无文案） → `openCreate`
- L657 `click` <MyButton> （无文案） → `refresh`
- L671 `click` <button> （无文案） → `selectedSavedId = entry.id`
- L685 `click` <button> （无文案） → `selectScriptRun(run.runId)`
- L704 `click` <button> （无文案） → `void selectRun(run.runId)`
- L731 `click` <MyButton> 编辑（omp.workflowEdit） → `openEdit(selectedSaved)`
- L734 `click` <MyButton> 运行（omp.workflowRun） → `openLaunch(selectedSaved)`
- L737 `click` <MyButton> 删除（omp.workflowDelete） → `void removeSaved(selectedSaved)`
- L797 `click` <MyButton> 停止（omp.workflowStop） → `void stopRun()`
- L800 `click` <MyButton> 恢复（omp.workflowResume） → `void resumeRun()`
- L835 `click` <button> （无文案） → `void showArtifact(artifact.path)`
- L848 `update:model-value` <MyDialog> 工作流定义（omp.workflowEditorTitle） → `editorOpen = $event`
- L848 `confirm` <MyDialog> 工作流定义（omp.workflowEditorTitle） → `void submitEditor()`
- L865 `click` <button> 图形（omp.workflowModeGraph） → `switchEditorMode('graph')`
- L866 `click` <button> JSON（omp.workflowModeJson） → `switchEditorMode('json')`
- L880 `update:model-value` <MyDialog> 运行参数（omp.workflowParametersTitle） → `paramsOpen = $event`
- L880 `confirm` <MyDialog> 运行参数（omp.workflowParametersTitle） → `void launch()`
- 直接命令：`agent_send` `open_in_app` `workflow_capabilities` `workflow_delete_saved` `workflow_export_script_artifacts` `workflow_get_run` `workflow_list_runs` `workflow_list_saved` `workflow_list_script_runs` `workflow_resume` `workflow_save_saved` `workflow_stop` `workflow_write_pending_script`
- 可达命令数：25
- 引用文案键数：56

</details>

<details>
<summary><code>src/views/workbench/components/WorktreeListDialog.vue</code> · 4 个交互点 · 5 个函数 · 主题 sidebar</summary>

- L137 `update:model-value` <MyDialog> Worktree 列表（omp.gitWorktreeListTitle） → `emit('update:modelValue', $event)`
- L165 `click` <MyButton> 打开（omp.gitWorktreeOpen） → `reveal(entry)`
- L168 `click` <MyButton> 移除（omp.gitWorktreeRemove） → `remove(entry)`
- L184 `click` <MyButton> 刷新（omp.gitRefresh） → `load()`
- 直接命令：`git_worktree_list` `git_worktree_remove` `open_in_app`
- 可达命令数：8
- 引用文案键数：19

</details>

<details>
<summary><code>src/views/workbench/components/composer-extras.ts</code> · 0 个交互点 · 29 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`isImagePath` `baseName` `nextImageId` `stripDataUrl` `fileToImage` `composerStateKey` `saveComposerState` `takeComposerState` `discardComposerState` `clearSubmittedComposerState` `useComposerExtras` `attach` `removeAttachment` `addAttachmentPaths` `addImage` `removeImage` `addImageFiles` `addImagePath` `addDroppedPathsSplit` `handlePaste` `buildImages` `buildQueuedImages` `attachmentSummary` `attachmentPaths` `optimizeDraft` `restoreOriginal` `buildMessage` `resetAfterSend` `takeModeDirectiveCommit`
- 直接命令：`clipboard_file_paths` `read_image_file`
- 可达命令数：19
- 引用文案键数：9

</details>

<details>
<summary><code>src/views/workbench/components/composer-more.ts</code> · 0 个交互点 · 0 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/pending-jump.ts</code> · 0 个交互点 · 4 个函数 · 主题 session</summary>

- 导出/顶层函数：`setPendingJumpForTask` `claimPendingJump` `pendingJumpOf` `takePendingJump`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/prompt-history.ts</code> · 0 个交互点 · 9 个函数 · 主题 new-session</summary>

- 导出/顶层函数：`pushPromptHistory` `seedPromptHistory` `stripInjectedPrompt` `stepPromptHistory` `discardPromptHistory` `exitPromptHistory` `promptHistoryOptions` `usePromptHistoryList` `resetPromptHistoryCursor`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/session-branch.ts</code> · 0 个交互点 · 3 个函数 · 主题 session</summary>

- 导出/顶层函数：`choiceOf` `resolveNewSessionBranch` `sameBranchChoice`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/session-ui-state.ts</code> · 0 个交互点 · 6 个函数 · 主题 session</summary>

- 导出/顶层函数：`defaults` `openSidePanel` `closeSidePanel` `entryFor` `useSessionUi` `discardSessionUi`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/stats-breakdown.ts</code> · 0 个交互点 · 2 个函数 · 主题 session</summary>

- 导出/顶层函数：`toModelRows` `sumTokens`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/stats-summary.ts</code> · 0 个交互点 · 3 个函数 · 主题 session</summary>

- 导出/顶层函数：`cacheHitRateOf` `totalOf` `emptySummary`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/task-hud.ts</code> · 0 个交互点 · 22 个函数 · 主题 session</summary>

- 导出/顶层函数：`compact` `isBackgroundArgs` `terminalCommandFull` `runStateOf` `subagentStateOf` `liveSubagent` `liveStateOf` `parseArgsRecord` `subagentTypeOf` `batchTaskEntries` `agentLabel` `agentPrompt` `agentElapsedMs` `escapeRegExp` `translateTaskText` `applyGlossary` `currentTurnTools` `currentTurnHasTodo` `turnsOf` `subagentTiming` `summarizeTools` `formatClockTime`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/temp-prompts.ts</code> · 0 个交互点 · 10 个函数 · 主题 session</summary>

- 导出/顶层函数：`storageKeyOf` `newId` `parse` `persist` `entryFor` `useTempPrompts` `addTempPrompt` `removeTempPrompt` `restoreTempPrompt` `discardTempPrompts`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-collapsible-row.ts</code> · 0 个交互点 · 5 个函数 · 主题 session</summary>

- 导出/顶层函数：`naturalWidth` `useCollapsibleRow` `measure` `tryFlip` `scheduleMeasure`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-dictation.ts</code> · 0 个交互点 · 11 个函数 · 主题 new-session</summary>

- 导出/顶层函数：`useDictation` `fail` `failStart` `detachCapture` `settle` `onDictationFrame` `prepareModel` `start` `enableAndStart` `stop` `toggle`
- 直接命令：`save_omp_config_entries`
- 可达命令数：7
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/use-file-mentions.ts</code> · 0 个交互点 · 7 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`fileMentionListboxId` `fileMentionOptionId` `useFileMentions` `listRootEntries` `move` `accept` `handleKeydown`
- 直接命令：—
- 可达命令数：26
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-git-status.ts</code> · 0 个交互点 · 6 个函数 · 主题 session</summary>

- 导出/顶层函数：`useWorkspaceGitStatus` `refresh` `syncTimer` `start` `stop` `onWorkspaceChanged`
- 直接命令：`git_status`
- 可达命令数：23
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-slash-commands.ts</code> · 0 个交互点 · 10 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`slashCommandListboxId` `slashCommandOptionId` `sortBySource` `useSlashCommands` `activeCount` `fixLeadingDunhao` `move` `replaceSpan` `accept` `handleKeydown`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-subagent-transcript.ts</code> · 0 个交互点 · 6 个函数 · 主题 session</summary>

- 导出/顶层函数：`trimSubagentMessages` `useSubagentTranscript` `stopPolling` `startPolling` `clear` `pull`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/workbench/components/use-text-drag.ts</code> · 0 个交互点 · 23 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`buildDropText` `insertDraftText` `ensureGhost` `ghostText` `showGhost` `moveGhost` `hideGhost` `setTarget` `dropTargetAt` `finishDrag` `lineAttr` `lineOfNode` `onSelectionChange` `textOf` `onMove` `onUp` `onCancel` `onDragStart` `useTreeDrag` `start` `selectionPayload` `useSelectionDrag` `begin`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-welcome-dictation.ts</code> · 0 个交互点 · 5 个函数 · 主题 new-session</summary>

- 导出/顶层函数：`useWelcomeDictation` `clearIdleTimer` `dispose` `ensureSession` `promise`
- 直接命令：—
- 可达命令数：18
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-composer.ts</code> · 0 个交互点 · 15 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`useWorkbenchComposer` `changeWelcomeMaxCost` `openWelcomeImagePreview` `syncWelcomeCursor` `refreshWelcomeModels` `ensureWelcomeModelsFresh` `onWelcomeModeCommand` `selectorOf` `optimizeWelcomeDraft` `restoreWelcomeDraft` `onWelcomeMoreAction` `openUsage` `openModelSettings` `openPersonaSettings` `welcomeGoalScope`
- 直接命令：—
- 可达命令数：44
- 引用文案键数：18

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-drop.ts</code> · 0 个交互点 · 4 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`useWorkbenchDrop` `addDroppedPaths` `onHtmlDragOver` `onHtmlDrop`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：3

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-files.ts</code> · 0 个交互点 · 13 个函数 · 主题 session</summary>

- 导出/顶层函数：`useWorkbenchFiles` `openGitAtFile` `openSessionChange` `openBrowserPreview` `confirmDiscardFileDraft` `onOpenFileTree` `onOpenFilePreview` `openGitPanelSurface` `onOpenGitPanel` `openRemoteFileTree` `cwd` `detail` `raw`
- 直接命令：—
- 可达命令数：7
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-panels.ts</code> · 0 个交互点 · 16 个函数 · 主题 home/session</summary>

- 导出/顶层函数：`useWorkbenchPanels` `toggleInfoBar` `openSessionInfo` `openAgentTab` `openRunTab` `stopAgentRun` `stopTerminalRuns` `openBtwTab` `clearTaskPanelNotifications` `gridColumns` `clampSplit` `startSideResize` `onSideResizerKeydown` `onMove` `sideRatio` `onUp`
- 直接命令：—
- 可达命令数：5
- 引用文案键数：11

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-plan.ts</code> · 0 个交互点 · 9 个函数 · 主题 session</summary>

- 导出/顶层函数：`createWorkbenchPlanState` `clearWorkbenchPlanState` `useWorkbenchPlan` `planSavedFor` `restorePlanMode` `runPlanConfirm` `onPlanNotesChange` `runPlanAnnotate` `approvePlanByTyping`
- 直接命令：`set_plan_pending`
- 可达命令数：6
- 引用文案键数：5

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-projects.ts</code> · 0 个交互点 · 18 个函数 · 主题 home</summary>

- 导出/顶层函数：`useWorkbenchProjects` `askProjectType` `closeTypeChoice` `confirmTypeChoice` `onTypeChoiceVisible` `openLiveSession` `toggleTerminal` `openMyTerminal` `openWith` `onOpenWithCommand` `onCreateProject` `createProject` `switchProject` `onCreateRemoteProject` `openRemoteHostSettings` `onRemoteProjectSaved` `push` `trimmed`
- 直接命令：`open_in_app` `pick_directory`
- 可达命令数：26
- 引用文案键数：13

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-remote.ts</code> · 0 个交互点 · 7 个函数 · 主题 home/new-session</summary>

- 导出/顶层函数：`useWorkbenchRemote` `openHermesSessions` `openRemoteOmpSessions` `openRemoteSessions` `chooseRemoteOmpSession` `chooseHermesSession` `refreshRemoteHosts`
- 直接命令：—
- 可达命令数：23
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-sessions.ts</code> · 0 个交互点 · 38 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`restartOptionsForTask` `buildWorkbenchSessions` `onSessionSwitched` `openHistoryTask` `sessionGuardPromptFor` `guardSpawnArg` `applyHeldConfig` `defaultSessionTitle` `titleFromText` `autoNameSession` `refreshPendingTasks` `stopTasksRefreshTimers` `refreshTasksSoon` `chooseWorkspace` `ensureWorkspace` `startFailedToast` `createSession` `continueInterruptedTurn` `adoptSessionFileId` `restartSession` `restartTaskSession` `recoverStalledSession` `applySessionMaxCost` `canLiveReloadMcp` `onToggleSessionMcp` `ensureMcpPendingTimer` `stopMcpPendingTimer` `drainPendingMcpApply` `applySessionMcpChange` `promptAbnormalSessions` `continueAbnormalSessions` `closeActiveTask` `releaseTaskResources` `closeTask` `useWorkbenchSessions` `willRetry` `restartSessionForMemories` `announce`
- 直接命令：`pick_directory` `set_mcp_session_override` `set_session_mcp_allowed`
- 可达命令数：56
- 引用文案键数：38

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-welcome.ts</code> · 0 个交互点 · 17 个函数 · 主题 home</summary>

- 导出/顶层函数：`nextTemporaryTaskId` `isTemporaryTaskId` `useWorkbenchWelcome` `applyGoalDraft` `onWelcomeKeydown` `prepareSessionWorktree` `shouldOfferProjectInit` `sendWelcomeMessage` `onSessionBranched` `onComposerSent` `reconnectRemoteTask` `stopRemoteControl` `useQuickPrompt` `runSessionCommand` `runSlashCommand` `enterSession` `consumeWelcomeDraft`
- 直接命令：`git_worktree_create` `list_context_files` `remote_set_enabled`
- 可达命令数：28
- 引用文案键数：14

</details>

<details>
<summary><code>src/views/workbench/components/welcome-draft.ts</code> · 0 个交互点 · 6 个函数 · 主题 new-session</summary>

- 导出/顶层函数：`draftKey` `loadWelcomeDraft` `saveWelcomeDraft` `goalKey` `loadWelcomeGoal` `saveWelcomeGoal`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/composables/use-session-changes.ts</code> · 0 个交互点 · 18 个函数 · 主题 session</summary>

- 导出/顶层函数：`gitChangeFor` `useSessionChanges` `loadSubagents` `runLoadSubagents` `loadGit` `checkpointName` `ensureBaseline` `runEnsureBaseline` `latestRef` `scheduleAfter` `previewRewind` `applyRewind` `reapplyRewind` `refresh` `syncTimer` `start` `stop` `normalize`
- 直接命令：`git_checkpoint_chain` `git_checkpoint_drop_rewind` `git_checkpoint_preview` `git_checkpoint_record_rewind` `git_checkpoint_rewind` `git_checkpoint_snapshot` `git_status`
- 可达命令数：29
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/index.vue</code> · 96 个交互点 · 4 个函数 · 主题 home/new-session/session</summary>

- L666 `dragover` <div> （无文案） → `onHtmlDragOver`
- L666 `dragleave` <div> （无文案） → `dragOver = false`
- L666 `drop` <div> （无文案） → `onHtmlDrop`
- L679 `select` <ProjectMenu> （无文案） → `switchProject`
- L679 `create` <ProjectMenu> （无文案） → `onCreateProject`
- L679 `create-remote` <ProjectMenu> （无文案） → `onCreateRemoteProject`
- L736 `toggle` <SessionNameBar> （无文案） → `toggleInfoBar`
- L736 `open-details` <SessionNameBar> （无文案） → `openSessionInfo`
- L748 `open` <LiveSessionsPanel> （无文案） → `openLiveSession`
- L751 `command` <MyDropdown> （无文案） → `onOpenWithCommand`
- L771 `click` <button> Git 管理（omp.gitManage） → `openGitPanelSurface`
- L788 `click` <button> 内嵌终端运行在本机；远端开发请使用服务器上的终端工具。（omp.remoteDev.terminalLocalOnly） → `toggleTerminal`
- L810 `click` <button> 项目会话统计（omp.sessionStatsTitle） → `statsOpen = true`
- L841 `click` <MyButton> 重新连接（omp.remoteDev.reconnect） → `reconnectRemoteTask`
- L842 `click` <MyButton> 结束会话（omp.remoteDev.endSession） → `closeActiveTask`
- L846 `click` <MyButton> 中断远程控制（omp.remoteDev.interruptRemote） → `stopRemoteControl`
- L864 `run-slash` <TranscriptPane> （无文案） → `runSlashCommand`
- L864 `plan-run` <TranscriptPane> （无文案） → `runPlanConfirm`
- L864 `plan-adjust` <TranscriptPane> （无文案） → `composerRef?.focus()`
- L864 `plan-notes-change` <TranscriptPane> （无文案） → `onPlanNotesChange`
- L864 `plan-annotate-send` <TranscriptPane> （无文案） → `runPlanAnnotate`
- L864 `close` <TranscriptPane> （无文案） → `closeActiveTask`
- L864 `branched` <TranscriptPane> （无文案） → `onSessionBranched`
- L864 `session-switched` <TranscriptPane> （无文案） → `onSessionSwitched`
- L864 `toggle-btw` <TranscriptPane> （无文案） → `openBtwTab(!sessionUi.btwOpen)`
- L864 `open-file` <TranscriptPane> （无文案） → `openGitAtFile`
- L864 `open-preview` <TranscriptPane> （无文案） → `openBrowserPreview`
- L864 `toggle-session-mcp` <TranscriptPane> （无文案） → `onToggleSessionMcp`
- L864 `status-bar-height` <TranscriptPane> （无文案） → `statusBarHeightPx = $event`
- L886 `select-agent` <TaskHudPanel> （无文案） → `openAgentTab`
- L886 `select-run` <TaskHudPanel> （无文案） → `openRunTab`
- L886 `stop-agent` <TaskHudPanel> （无文案） → `stopAgentRun`
- L886 `stop-terminal` <TaskHudPanel> （无文案） → `stopTerminalRuns`
- L886 `open-terminal` <TaskHudPanel> （无文案） → `openMyTerminal`
- L908 `sent` <ComposerBar> （无文案） → `onComposerSent`
- L908 `open-memories` <ComposerBar> （无文案） → `sessionUi.memoriesOpen = true`
- L908 `manage-models` <ComposerBar> （无文案） → `openModelSettings`
- L908 `open-terminal` <ComposerBar> （无文案） → `openMyTerminal`
- L908 `open-session-changes` <ComposerBar> （无文案） → `openSessionChange('', '')`
- L908 `open-session-change` <ComposerBar> （无文案） → `openSessionChange`
- L908 `save-flow` <ComposerBar> （无文案） → `flowComposeOpen = true`
- L933 `select` <QuickPromptBar> （无文案） → `(prompt) => composerRef?.applyPrompt(prompt)`
- L933 `manage` <QuickPromptBar> （无文案） → `openPersonaSettings`
- L947 `mousedown` <div> 拖动调整两侧宽度，双击复位为默认比例（也可聚焦后用 ← → 调整）（omp.sideWindowResizeTip） → `startSideResize`
- L947 `keydown` <div> 拖动调整两侧宽度，双击复位为默认比例（也可聚焦后用 ← → 调整）（omp.sideWindowResizeTip） → `onSideResizerKeydown`
- L947 `dblclick` <div> 拖动调整两侧宽度，双击复位为默认比例（也可聚焦后用 ← → 调整）（omp.sideWindowResizeTip） → `settings.sideWindowSplit = SIDE_WINDOW_SPLIT_DEFAULT`
- L965 `open-subagents` <TaskSidePanel> （无文案） → `sessionUi.subagentsOpen = true`
- L997 `update:model-value` <BtwPanel> （无文案） → `sessionUi.btwOpen = $event`
- L1006 `restart` <SessionMemoriesPanel> （无文案） → `restartSessionForMemories`
- L1027 `click` <button> （无文案） → `chooseRemoteOmpSession(session)`
- L1036 `click` <button> （无文案） → `chooseHermesSession(session.id)`
- L1049 `saved` <RemoteProjectDialog> （无文案） → `onRemoteProjectSaved`
- L1049 `manage-hosts` <RemoteProjectDialog> （无文案） → `openRemoteHostSettings`
- L1057 `select` <QuickPromptBar> （无文案） → `useQuickPrompt`
- L1057 `manage` <QuickPromptBar> （无文案） → `openPersonaSettings`
- L1067 `accept` <SlashCommandMenu> 向 OMP 提问，描述你要完成的任务…（omp.welcomePlaceholder） → `acceptSlash`
- L1067 `hover` <SlashCommandMenu> 向 OMP 提问，描述你要完成的任务…（omp.welcomePlaceholder） → `slashIndex = $event`
- L1080 `accept` <FileMentionMenu> （无文案） → `acceptWelcomeFile`
- L1080 `hover` <FileMentionMenu> （无文案） → `welcomeFileIndex = $event`
- L1094 `select` <ProjectMenu> （无文案） → `switchProject`
- L1094 `create` <ProjectMenu> （无文案） → `onCreateProject`
- L1094 `create-remote` <ProjectMenu> （无文案） → `onCreateRemoteProject`
- L1112 `click` <button> 历史会话（omp.remoteDev.historySessions） → `openRemoteSessions`
- L1126 `manage` <GitBranchPicker> （无文案） → `openGitPanelSurface`
- L1137 `click` <span> （无文案） → `newSessionWorktree = !newSessionWorktree`
- L1140 `click` <MyToggle> Worktree（omp.newSessionWorktreeLabel） → `（空）`
- L1144 `click` <span> （无文案） → `newSessionLean = !newSessionLean`
- L1147 `click` <MyToggle> 精简（omp.newSessionLeanLabel） → `（空）`
- L1161 `click` <button> 移除附件（omp.attachmentRemove） → `extras.removeAttachment(index)`
- L1179 `click` <button> 点击放大（omp.messageImageZoom） → `openWelcomeImagePreview(index, $event.currentTarget)`
- L1188 `click` <button> 移除图片（omp.imageRemove） → `extras.removeImage(index)`
- L1199 `close` <AppImageViewer> （无文案） → `welcomePreviewOpen = false`
- L1214 `keydown` <ComposerTextarea> 向 OMP 提问，描述你要完成的任务…（omp.welcomePlaceholder） → `onWelcomeKeydown`
- L1214 `keyup` <ComposerTextarea> 向 OMP 提问，描述你要完成的任务…（omp.welcomePlaceholder） → `syncWelcomeCursor`
- L1214 `input` <ComposerTextarea> 向 OMP 提问，描述你要完成的任务…（omp.welcomePlaceholder） → `syncWelcomeCursor`
- L1214 `click` <ComposerTextarea> 向 OMP 提问，描述你要完成的任务…（omp.welcomePlaceholder） → `syncWelcomeCursor`
- L1214 `select` <ComposerTextarea> 向 OMP 提问，描述你要完成的任务…（omp.welcomePlaceholder） → `syncWelcomeCursor`
- L1214 `paste` <ComposerTextarea> 向 OMP 提问，描述你要完成的任务…（omp.welcomePlaceholder） → `onWelcomePaste`
- L1244 `click` <button> 取消（common.cancel） → `welcomeDictation.stop()`
- L1260 `click` <button> 添加附件（omp.attachFiles） → `extras.attach`
- L1266 `click` <button> （无文案） → `welcomeDictation.toggle`
- L1285 `command` <MyDropdown> （无文案） → `onWelcomeModeCommand`
- L1329 `click` <button> 优化中…（omp.optimizing） → `optimizeWelcomeDraft`
- L1345 `click` <button> 恢复原文（omp.restoreOriginal） → `restoreWelcomeDraft`
- L1352 `click` <button> 会话规则（omp.sessionRulePanelTitle） → `sessionUi.memoriesOpen = true`
- L1366 `click` <button> 目标（omp.goalTitle） → `welcomeGoalOpen = true`
- L1377 `action` <ComposerMore> 更多输入设置（omp.composerMore） → `onWelcomeMoreAction`
- L1388 `manage` <ModelPicker> （无文案） → `openModelSettings`
- L1420 `click` <MyButton> 发送（omp.send） → `sendWelcomeMessage()`
- L1436 `click` <button> （无文案） → `action.run`
- L1453 `mousedown` <div> 拖动调整两侧宽度，双击复位为默认比例（也可聚焦后用 ← → 调整）（omp.sideWindowResizeTip） → `startSideResize`
- L1453 `keydown` <div> 拖动调整两侧宽度，双击复位为默认比例（也可聚焦后用 ← → 调整）（omp.sideWindowResizeTip） → `onSideResizerKeydown`
- L1453 `dblclick` <div> 拖动调整两侧宽度，双击复位为默认比例（也可聚焦后用 ← → 调整）（omp.sideWindowResizeTip） → `settings.sideWindowSplit = SIDE_WINDOW_SPLIT_DEFAULT`
- L1505 `continue` <AbnormalSessionsDialog> （无文案） → `continueAbnormalSessions`
- L1508 `update:model-value` <MyDialog> （无文案） → `onTypeChoiceVisible`
- L1524 `click` <MyButton> 确认（common.confirm） → `confirmTypeChoice`
- 可达命令数：122
- 引用文案键数：54

</details>

## 4. 后端命令对照

### 4.1 按 Tauri 模块汇总

| 模块 | 注册 | 前端引用 | 前端未引用 |
| --- | ---: | ---: | ---: |
| `git` | 28 | 28 | 0 |
| `capabilities` | 22 | 22 | 0 |
| `quota` | 20 | 20 | 0 |
| `evolution` | 19 | 19 | 0 |
| `remote` | 18 | 18 | 0 |
| `plugins` | 15 | 13 | 2 |
| `workflow` | 13 | 13 | 0 |
| `sessions` | 11 | 11 | 0 |
| `float` | 11 | 11 | 0 |
| `models` | 10 | 9 | 1 |
| `market` | 9 | 9 | 0 |
| `remote_host` | 9 | 9 | 0 |
| `skill_security` | 8 | 8 | 0 |
| `pet` | 8 | 2 | 6 |
| `apps` | 7 | 7 | 0 |
| `context_files` | 7 | 7 | 0 |
| `app_actions` | 6 | 6 | 0 |
| `omp_env` | 6 | 6 | 0 |
| `remote_fs` | 6 | 6 | 0 |
| `app_state` | 5 | 4 | 1 |
| `omp_config` | 5 | 5 | 0 |
| `telemetry` | 5 | 5 | 0 |
| `logging` | 5 | 5 | 0 |
| `approval_overlay` | 4 | 4 | 0 |
| `pty` | 4 | 4 | 0 |
| `file_search` | 4 | 4 | 0 |
| `auth_capture` | 4 | 4 | 0 |
| `hermes` | 4 | 4 | 0 |
| `agent` | 3 | 3 | 0 |
| `desktop_transfer` | 3 | 3 | 0 |
| `session_plan` | 3 | 3 | 0 |
| `cc_safety_net` | 3 | 3 | 0 |
| `skill_catalog` | 3 | 3 | 0 |
| `minimax_code_auth` | 3 | 3 | 0 |
| `proxy` | 3 | 3 | 0 |
| `app_update` | 3 | 3 | 0 |
| `_root` | 3 | 3 | 0 |
| `desktop_activity` | 3 | 2 | 1 |
| `omp_config_dir` | 2 | 2 | 0 |
| `perf` | 2 | 2 | 0 |
| `npm_i18n` | 2 | 2 | 0 |
| `openrouter` | 2 | 2 | 0 |
| `speech_model` | 2 | 2 | 0 |
| `system` | 2 | 2 | 0 |
| `log_export` | 2 | 2 | 0 |
| `project_preview` | 1 | 1 | 0 |
| `cross_session` | 1 | 1 | 0 |
| `prompt_index` | 1 | 1 | 0 |
| `transcript_output` | 1 | 1 | 0 |
| `info` | 1 | 1 | 0 |
| `wallpaper` | 1 | 1 | 0 |
| `window_material` | 1 | 1 | 0 |
| `image_files` | 1 | 1 | 0 |
| `clipboard_files` | 1 | 1 | 0 |
| `usage` | 1 | 1 | 0 |
| `git_install` | 1 | 1 | 0 |
| `zcode_proxy` | 1 | 1 | 0 |
| `http` | 1 | 0 | 1 |
| `windows_terminal` | 1 | 1 | 0 |
| `omp_session_timeline` | 1 | 1 | 0 |
| `notify_sound` | 1 | 1 | 0 |

### 4.2 前端引用但 Rust 未注册

- 无

### 4.3 注册但前端未引用的命令

> 仅表示在 `src/` 的静态 import/invokeCommand 扫描里没有入口；可能经 Rust 内部或事件间接使用，逐一判定时再核实。

- **app_state**（1）：`app_state_release_lock`
- **desktop_activity**（1）：`desktop_activity_hide`
- **http**（1）：`http_fetch_text`
- **models**（1）：`import_models_config`
- **pet**（6）：`pet_sheet_fetch` `pet_cache_load` `pet_manifest` `pet_cache_list` `pet_cache_remove` `pet_cache_import`
- **plugins**（2）：`plugin_doctor` `plugin_doctor_fix`

## 5. 使用规则

- 台账只是**覆盖清单**：`docs/20` 证明每个文件/交互点/命令都被看见；语义级「元素顺序、条件、结果、持久化键」以主题行为基线为准（主页+侧栏：`docs/18`，新建会话：`docs/21`，会话界面：`docs/22`，方法：`docs/23`）。
- Tauri 源码改动后 `--check` 会失败：请先重新生成本台账，再核对新增交互点，同时更新主题基线与 `docs/gpui-feature-status.json` 的覆盖状态。
- `gpui` 列是人工登记（文件级），不是自动推断；GPUI 是否真的实现了某交互点，仍以逐条验收与影子比对为准。
- 直接命令 = 该文件 import 的 `@/api/omp/commands` 函数被调用时触发的命令 + 文件内直接 `invokeCommand`；可达命令 = 沿本地 import 图闭包（近似能力面，含间接依赖）。

