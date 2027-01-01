# 20 · GPUI 复刻功能台账（Tauri → GPUI）

> 由 `scripts/gen-gpui-feature-inventory.mjs` 从 Tauri 源码静态生成，**勿手改**。
> 重新生成：`node scripts/gen-gpui-feature-inventory.mjs`；校验是否过期：`--check`。
> 机器数据：`docs/gpui-inventory.json`；人工覆盖登记：`docs/gpui-feature-status.json`（主题文件必须登记，`--check` 会拦住漏登记）。
> 看单个文件交互明细：`node scripts/gen-gpui-feature-inventory.mjs --file <路径>`。

## 1. 概览

| 项 | 数量 |
| --- | ---: |
| Tauri 生产源码文件（src，排除演示页） | 466 |
| 非功能支撑文件（排除） | 55 |
| 未归入主题的功能文件（必须为 0） | 0 |
| 本轮主题涉及文件（去重） | 411（Vue 169 / TS 模块 242） |
| 模板交互点（@click / @change / @keydown 等） | 1434 |
| 模板 v-model 绑定 | 451 |
| 文件内引用的 i18n 文案键（去重） | 3683 |
| Tauri 注册命令（src-tauri/src/lib.rs） | 333 |
| 前端可达命令（src 内 invokeCommand / commands.ts 调用） | 321 |
| 注册但前端未引用 | 12 |
| 前端引用但 Rust 未注册 | 0 |

GPUI 覆盖登记（`docs/gpui-feature-status.json`）：

| 状态 | 文件数 |
| --- | ---: |
| 已迁移（`migrated`） | 5 |
| 部分（`partial`） | 197 |
| 未核对/未迁移（`todo`） | 173 |
| 降级登记（`degraded`） | 28 |
| 不适用（`not-applicable`） | 8 |

## 2.1 主页（工作台壳 / 欢迎态 / 项目栏 / 全局弹窗）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/layouts/index.vue` | 482 | 5 | — | 31 | `desktop-gpui/src/workbench.rs` `desktop-gpui/src/home_dialogs.rs` | 部分 | GPUI 工作台壳层（项目栏/欢迎态/会话态/全局弹窗）已实现；未影子验收 |
| `src/layouts/components/AppMain/index.vue` | 44 | 0 | — | 0 | `desktop-gpui/src/workbench.rs` | 部分 | 主区壳层已有落点；未影子验收 |
| `src/components/runtime/MainWindowRuntime.vue` | 544 | 0 | `pick_directory` | 43 | `desktop-gpui/src/app.rs` `desktop-gpui/src/home_dialogs.rs` | 部分 | GPUI 由 app.rs 事件循环与 home_dialogs 承接启动任务（更新/安装/遥测提示）；桌宠与悬浮球事件已废弃不迁移；未影子验收 |
| `src/components/AppUpdateNotice/index.vue` | 278 | 14 | — | 19 | `desktop-gpui/src/home_dialogs.rs` `omp-core/src/app_update.rs` | 部分 | GPUI 关于/更新提示卡片已实现；未影子验收 |
| `src/components/OmpInstallNotice/index.vue` | 153 | 3 | `app_restart` | 8 | `desktop-gpui/src/home_dialogs.rs` | 部分 | GPUI 安装提示卡片（安装中/失败/成功）已实现；未影子验收 |
| `src/components/OmpInstallGuideDialog/index.vue` | 258 | 5 | `open_url` | 8 | `desktop-gpui/src/home_dialogs.rs` | 部分 | GPUI 安装引导弹窗与一键安装已实现；未影子验收 |
| `src/components/AppFeedbackDialog/index.vue` | 388 | 10 | `app_log_dir` `app_log_tail` `diagnostics_preview` `export_diagnostics` `open_in_app` `open_url` | 13 | `desktop-gpui/src/dialogs.rs` | 部分 | DialogKind::Feedback 已实现；未影子验收 |
| `src/components/AppImageViewer.vue` | 641 | 16 | — | 0 | `desktop-gpui/src/transcript_view.rs` | 部分 | 对话流图片灯箱已实现；欢迎态附件查看未核对；未影子验收 |
| `src/components/RemoteAccessDialog/index.vue` | 770 | 20 | `app_log_tail` `remote_set_code` `remote_set_enabled` `remote_snapshot` `remote_update_config` | 10 | `desktop-gpui/src/remote_access.rs` | 部分 | 远程访问面板读取 relay 配置；未影子验收 |
| `src/components/TelemetryConsentDialog.vue` | 107 | 2 | — | 6 | `desktop-gpui/src/home_dialogs.rs` `omp-core/src/telemetry.rs` `omp-core/src/telemetry_client.rs` | 已迁移 | 同意写 telemetry-consent.json 并接入遥测服务；无新增依赖；未影子验收 |
| `src/components/workbench/SearchPalette.vue` | 215 | 3 | `list_session_prompts` `pick_directory` | 13 | `desktop-gpui/src/command_palette.rs` | 部分 | 改为 Ctrl+K 四档命令面板，搜索语义部分覆盖；未影子验收 |
| `src/views/workbench/index.vue` | 2758 | 96 | — | 122 | `desktop-gpui/src/workbench.rs` `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/connection_banner.rs` | 部分 | GPUI 工作台总装已补提示词历史召回、远程项目菜单与远程附件拦截；本轮补连接告警条状态与断开 toast/文案（connection_banner.rs），告警条 UI 与重连/结束按钮未渲染；remoteControlled 受控提示未接；未影子验收 |
| `src/views/workbench/components/QuickPromptBar.vue` | 637 | 7 | — | 14 | `desktop-gpui/src/welcome_view.rs` | 部分 | GPUI 欢迎态快捷提示条（管理提示词/点击填入）已实现；会话态快捷栏未核对；未影子验收 |
| `src/views/workbench/components/LiveSessionsPanel.vue` | 474 | 3 | — | 11 | `desktop-gpui/src/live_sessions.rs` | 部分 | 运行中会话面板已有落点；未影子验收 |
| `src/views/workbench/components/AbnormalSessionsDialog.vue` | 347 | 6 | — | 11 | `desktop-gpui/src/home_dialogs.rs` | 部分 | GPUI 复刻「打开哪个会话？」启动选择器（异常段置顶+最近 5 条、全选/全部取消/已选计数、取消不标已读、异常项打开后各发「继续」、24h TTL、排除归档、与侧栏红点同源 RunStateStore）；未影子验收 |
| `src/views/workbench/components/ProjectMenu.vue` | 297 | 6 | — | 0 | `desktop-gpui/src/sidebar_view.rs` `desktop-gpui/src/workbench.rs` | 部分 | GPUI 项目菜单已对齐并补「新建远程项目」；未影子验收 |
| `src/views/workbench/components/RemoteProjectDialog.vue` | 222 | 7 | — | 30 | `desktop-gpui/src/home_dialogs.rs` `omp-core/src/sidebar_state.rs` | 部分 | GPUI 注册远程项目弹窗（远程项目键登记/选择/刷新侧栏）已实现；未影子验收 |
| `src/views/workbench/components/RemoteDirPicker.vue` | 121 | 9 | — | 22 | `desktop-gpui/src/home_dialogs.rs` `omp-core/src/remote_host.rs` | 部分 | GPUI 远程目录选择器（列目录/进入上级/显示隐藏）已实现；未影子验收 |
| `src/views/workbench/components/ProjectTypeBadge.vue` | 53 | 0 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 项目类型徽标已对齐；未影子验收 |
| `src/views/workbench/components/use-workbench-projects.ts` | 375 | 0 | `open_in_app` `pick_directory` | 26 | `desktop-gpui/src/sidebar_model.rs` `desktop-gpui/src/project_ops.rs` | 部分 | 项目元数据/操作部分覆盖；未核对；未影子验收 |
| `src/views/workbench/components/use-workbench-welcome.ts` | 487 | 0 | `git_worktree_create` `list_context_files` `remote_set_enabled` | 28 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/welcome_state.rs` | 部分 | 欢迎态输入/草稿/发送部分覆盖；未影子验收 |
| `src/views/workbench/components/use-workbench-panels.ts` | 279 | 0 | — | 5 | `desktop-gpui/src/session_side_panel.rs` | 部分 | 主副窗口占比 20–60%（默认 30）、5px 分隔条拖拽/键盘/双击复位/ARIA、每会话状态隔离、欢迎态项目级面板与远程隐藏预览已对齐；未影子验收 |
| `src/views/workbench/components/use-workbench-remote.ts` | 314 | 0 | — | 23 | `desktop-gpui/src/session_actor.rs` `desktop-gpui/src/home_dialogs.rs` `omp-core/src/sidebar_state.rs` | 部分 | GPUI 远程项目登记/目录选择/远程会话启动（omp 后端）已实现；远程会话列表与 Hermes 后端未实现；未影子验收 |

## 2.2 新建会话（欢迎态输入卡 / 模型 / 人格 / 模式 / 附件 / 提及）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/views/workbench/index.vue` | 2758 | 96 | — | 122 | `desktop-gpui/src/workbench.rs` `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/connection_banner.rs` | 部分 | GPUI 工作台总装已补提示词历史召回、远程项目菜单与远程附件拦截；本轮补连接告警条状态与断开 toast/文案（connection_banner.rs），告警条 UI 与重连/结束按钮未渲染；remoteControlled 受控提示未接；未影子验收 |
| `src/views/workbench/components/ComposerBar.vue` | 3339 | 48 | — | 55 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/welcome_state.rs` `desktop-gpui/src/workbench.rs` `desktop-gpui/src/queue_panel.rs` `desktop-gpui/src/queue_consolidation.rs` `desktop-gpui/src/oneshot.rs` `omp-core/src/queue_edit.rs` | 部分 | GPUI 欢迎态/会话态输入栏共用渲染（welcome_view.rs::toolbar/render_session_composer）。第 1 轮：队列面板/编辑弹窗/AI 合并迁出 queue_panel.rs 与 queue_consolidation.rs，队列校验抽到 omp-core/src/queue_edit.rs。第 4 轮：输入框 disabled（composer_disabled 接 Textarea::disabled）、发送键 sending 禁用+Loading 图标（send_button_state）、↑↓ 历史首末行/选区/修饰键门控与 Ctrl+↑ 历史选择器（history_key_action + history_picker）、斜杠 MAX_ITEMS=120、@ MAX_ITEMS=50 + 150ms 防抖 + 远程降级、补全底部计数、运行胶囊 TURN_HOLD_MS=5000（TurnHold/live_turn_active/live_turn_elapsed_ms）、GoalChip 6 状态+墙钟耗时+预算百分比+40 字摘要、低优先级模式（slow mode）开关（welcome_view mode_menu 与窄屏子菜单、workbench slow_modes/slow_supported/slow_scopes + active_slow_mode、session_actor SetSlowMode RPC、app SetSlowMode→Command）。未完成：planAutoEnter/Exit、approvePlanByTyping、保存为流程、规则角标、极速·思考不支持 toast、窄宽收纳分包、草稿快照含附件图片 20 份、选中文字拖入 6px、拖入草稿；exited 态门控暂未接。未影子验收。 |
| `src/views/workbench/components/ComposerTextarea.vue` | 97 | 0 | — | 0 | `desktop-gpui/src/welcome_view.rs` | 部分 | 自适应行数、IME 守卫已实现；未影子验收 |
| `src/views/workbench/components/ComposerMore.vue` | 211 | 3 | — | 0 | `desktop-gpui/src/compact_menu.rs` `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/workbench.rs` | 部分 | more_menu 已常驻窄宽收纳（无分包折叠）；含费用上限/目标/上下文来源/记忆等入口；低优先级模式（slow mode）开关已接（welcome_view 模式菜单 + workbench active_slow_mode）；极速·思考不支持 toast 未实现。未影子验收。 |
| `src/views/workbench/components/ModelPicker.vue` | 827 | 8 | — | 4 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/settings/models_view.rs` | 部分 | 模型下拉含搜索、供应商分组、能力描述、管理模型入口；未实现基于 reliability.model_choice_stats 的常用前 3 与 MAX_VISIBLE_MODELS=12 上限，面板宽度未按 PANEL_MAX_WIDTH=340 对齐。未影子验收。 |
| `src/views/workbench/components/PersonaChip.vue` | 235 | 3 | — | 11 | `desktop-gpui/src/session_prompt.rs` `desktop-gpui/src/settings/prompts_view.rs` `desktop-gpui/src/welcome_view.rs` | 部分 | 输入窗口的人格下拉已按需求移除；人格仍在会话信息栏展示，选中/生效逻辑保留（session_prompt / prompts_view）；未影子验收。 |
| `src/views/workbench/components/GoalChip.vue` | 437 | 7 | — | 0 | `desktop-gpui/src/goal_dialog.rs` `desktop-gpui/src/session_actor.rs` `desktop-gpui/src/welcome_state.rs` `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/workbench.rs` | 部分 | 欢迎态 Goal 草稿 chip（welcome-goal / welcome-goal-edit）与目标编辑 dialog（goal_dialog.rs）已有；第 4 轮：Update::Goal 保存原始状态 JSON；welcome_state 新增 goal_status_label（6 状态中文）/goal_elapsed_label（墙钟秒/分/小时）/goal_chip_summary（>40 字截断加 …）/goal_budget_percent（上限 100）；welcome_view 目标芯片显示摘要、预算%、状态、耗时，paused（enabled=false）降透明，无会话态显示「待创建」，含纯逻辑测试「目标芯片覆盖六种状态与时长预算摘要」。未完成：完整管理对话框（创建/编辑/暂停/完成/放弃/run 动作与 toast）、planAutoEnter/Exit。未影子验收。 |
| `src/views/workbench/components/ExpertTeamPicker.vue` | 192 | 2 | `workflow_list_saved` | 1 | `desktop-gpui/src/sidebar_view.rs` `omp-core/src/expert_teams.rs` | 部分 | GPUI 项目抽屉专家团多选（读取/绑定/清除）已实现；未影子验收 |
| `src/views/workbench/components/SlashCommandMenu.vue` | 360 | 4 | — | 0 | `desktop-gpui/src/welcome_state.rs` | 部分 | 斜杠补全列表已有；菜单 UI 未核对；未影子验收 |
| `src/views/workbench/components/FileMentionMenu.vue` | 204 | 2 | — | 26 | `desktop-gpui/src/welcome_state.rs` | 部分 | 补全含文件项；@ 提及菜单 UI 未核对；未影子验收 |
| `src/views/workbench/components/QuickPromptBar.vue` | 637 | 7 | — | 14 | `desktop-gpui/src/welcome_view.rs` | 部分 | GPUI 欢迎态快捷提示条（管理提示词/点击填入）已实现；会话态快捷栏未核对；未影子验收 |
| `src/views/workbench/components/ProjectMenu.vue` | 297 | 6 | — | 0 | `desktop-gpui/src/sidebar_view.rs` `desktop-gpui/src/workbench.rs` | 部分 | GPUI 项目菜单已对齐并补「新建远程项目」；未影子验收 |
| `src/views/workbench/components/RemoteProjectDialog.vue` | 222 | 7 | — | 30 | `desktop-gpui/src/home_dialogs.rs` `omp-core/src/sidebar_state.rs` | 部分 | GPUI 注册远程项目弹窗（远程项目键登记/选择/刷新侧栏）已实现；未影子验收 |
| `src/views/workbench/components/ProjectTypeBadge.vue` | 53 | 0 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 项目类型徽标已对齐；未影子验收 |
| `src/views/workbench/components/composer-extras.ts` | 540 | 0 | `clipboard_file_paths` `read_image_file` | 19 | `desktop-gpui/src/welcome_view.rs` | 部分 | 附件/图片状态部分覆盖；按会话草稿快照未核对；未影子验收 |
| `src/views/workbench/components/composer-more.ts` | 21 | 0 | — | 0 | `desktop-gpui/src/compact_menu.rs` | 部分 | 底栏更多菜单项部分覆盖；未核对全部条目；未影子验收 |
| `src/views/workbench/components/use-workbench-composer.ts` | 488 | 0 | — | 44 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/session_prompt.rs` `desktop-gpui/src/workbench.rs` `omp-core/src/prompt_history.rs` | 部分 | GPUI 输入态/发送/草稿/提示词历史召回已实现；未影子验收 |
| `src/views/workbench/components/use-workbench-drop.ts` | 81 | 0 | — | 3 | `desktop-gpui/src/welcome_view.rs` | 部分 | GPUI 外部文件拖入遮罩/附件计数与远程项目拦截已实现；未影子验收 |
| `src/views/workbench/components/use-workbench-remote.ts` | 314 | 0 | — | 23 | `desktop-gpui/src/session_actor.rs` `desktop-gpui/src/home_dialogs.rs` `omp-core/src/sidebar_state.rs` | 部分 | GPUI 远程项目登记/目录选择/远程会话启动（omp 后端）已实现；远程会话列表与 Hermes 后端未实现；未影子验收 |
| `src/views/workbench/components/use-workbench-sessions.ts` | 1887 | 0 | `pick_directory` `set_mcp_session_override` `set_session_mcp_allowed` | 56 | `desktop-gpui/src/workbench.rs` `desktop-gpui/src/session_actor.rs` `desktop-gpui/src/connection_banner.rs` `desktop-gpui/src/home_dialogs.rs` `desktop-gpui/src/mcp_pending.rs` | 部分 | 会话创建/切换/事件处理与远程会话启动（omp 后端）已实现；补：MCP 待应用登记与 1s 轮询重启（默认重启路径，无 overlay/临时解禁）、远程会话退出保留历史并标记连接丢失、启动弹窗异常段 + RECENT_SESSION_PICK_LIMIT=5 普通最近会话条与异常/正常标签；远程会话列表、告警条重连/结束按钮 UI 未实现；未影子验收 |
| `src/views/workbench/components/use-text-drag.ts` | 396 | 0 | — | 0 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/file_tree_panel.rs` | 部分 | 已接文件树 @ref 拖入；未实现选中文字拖入（DRAG_THRESHOLD_PX=6 / buildDropText / insertDraftText）与拖入草稿。未影子验收。 |
| `src/views/workbench/components/use-welcome-dictation.ts` | 146 | 0 | — | 18 | — | 降级登记 | 欢迎态语音听写按纯 GPUI 降级登记（docs/23 §6） |
| `src/views/workbench/components/welcome-draft.ts` | 103 | 0 | — | 0 | `desktop-gpui/src/welcome_state.rs` | 部分 | 欢迎草稿键（omp.welcome-draft / omp.welcome-goal）已对齐；未影子验收 |
| `src/views/workbench/components/use-slash-commands.ts` | 278 | 0 | — | 0 | `desktop-gpui/src/welcome_state.rs` `desktop-gpui/src/welcome_view.rs` | 部分 | 第 4 轮：MAX_ITEMS=120、斜杠与 MCP 子命令前缀匹配、模糊命令排序、光标处 token 替换与多 token 回填、补全底部计数；未实现 dismiss 状态持久化细节与内置技能命令兜底清单完全对齐。未影子验收。 |
| `src/views/workbench/components/use-file-mentions.ts` | 169 | 0 | — | 26 | `desktop-gpui/src/welcome_state.rs` `desktop-gpui/src/workbench.rs` `desktop-gpui/src/welcome_view.rs` | 部分 | 第 4 轮：@ 补全 MAX_ITEMS=50、FILE_MENTION_DEBOUNCE_MS=150 防抖、远程项目降级、project root 扫描去重、目录项标记、多 token 回填带 @ 前缀与光标定位、stale generation 拒绝、底部计数「显示 N / total 项」；含纯逻辑测试（远程降级/文件截断计数/多 token 回填）。未影子验收。 |
| `src/views/workbench/components/use-dictation.ts` | 302 | 0 | `save_omp_config_entries` | 7 | — | 降级登记 | 系统语音听写按纯 GPUI 降级登记（docs/23 §6） |
| `src/views/workbench/components/prompt-history.ts` | 188 | 0 | — | 0 | `desktop-gpui/src/workbench.rs` `desktop-gpui/src/welcome_state.rs` `omp-core/src/prompt_history.rs` | 部分 | 第 4 轮：Ctrl+↑ 历史选择器（open/move/apply/close + history_picker 状态）、↑↓ 首末行/选区/修饰键门控（welcome_state::history_key_action，平台修饰键判断）、history_step 走 prompt_history 设置项；未实现历史存储上限 200 条裁剪与持久化细节对齐；含测试「历史方向键只在首末行无选区和无修饰键时接管」。未影子验收。 |

## 2.3 左侧菜单（侧栏 / 会话列表 / 项目树 / 今日用量 / 页脚）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/layouts/WorkbenchSidebar.vue` | 4215 | 81 | `copy_session` `open_in_app` `pick_directory` | 31 | `desktop-gpui/src/sidebar_view.rs` `desktop-gpui/src/sidebar_model.rs` `desktop-gpui/src/sidebar_actions.rs` `omp-core/src/expert_teams.rs` | 部分 | GPUI 侧栏已对齐并补专家团绑定、关于/性能入口与重载；未影子验收 |
| `src/layouts/components/SidebarSessionRow.vue` | 491 | 6 | — | 0 | `desktop-gpui/src/sidebar_view.rs` `desktop-gpui/src/workbench.rs` | 部分 | 会话行第二轮对齐；待确认审批/计划判定、琥珀底、左竖条、呼吸指针与胶囊已实现；未影子验收 |
| `src/layouts/components/SidebarLabelSubmenu.vue` | 145 | 1 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 颜色标注二级菜单已对齐；未影子验收 |
| `src/layouts/components/AppPerfPanel.vue` | 276 | 0 | — | 0 | `desktop-gpui/src/home_dialogs.rs` `omp-core/src/perf.rs` | 部分 | GPUI 性能读数弹层（CPU/内存采样）已实现；未影子验收 |
| `src/views/workbench/components/TodayUsageWidget.vue` | 651 | 2 | `get_usage_stats` | 5 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 用量卡第二轮对齐；未影子验收 |
| `src/views/workbench/components/ProjectTypeBadge.vue` | 53 | 0 | — | 0 | `desktop-gpui/src/sidebar_view.rs` | 部分 | 项目类型徽标已对齐；未影子验收 |
| `src/views/workbench/components/ExpertTeamPicker.vue` | 192 | 2 | `workflow_list_saved` | 1 | `desktop-gpui/src/sidebar_view.rs` `omp-core/src/expert_teams.rs` | 部分 | GPUI 项目抽屉专家团多选（读取/绑定/清除）已实现；未影子验收 |
| `src/views/workbench/components/RecycleBinDialog.vue` | 459 | 5 | `delete_sessions` `list_session_duplicates` | 12 | `desktop-gpui/src/sidebar_view.rs` `desktop-gpui/src/sidebar_actions.rs` | 部分 | 回收站过滤/恢复逻辑已有；弹窗 UI 未核对；未影子验收 |
| `src/views/workbench/components/WorktreeListDialog.vue` | 299 | 4 | `git_worktree_list` `git_worktree_remove` `open_in_app` | 8 | `desktop-gpui/src/project_ops.rs` | 部分 | worktree 列表/创建/移除逻辑已实现；弹窗 UI 未核对；未影子验收 |
| `src/views/workbench/components/SessionSyncDialog.vue` | 494 | 8 | `list_sessions` `pick_directory` `remote_session_list` | 18 | `desktop-gpui/src/sidebar_view.rs` `omp-core/src/session_sync.rs` | 部分 | GPUI 侧栏同步面板（刷新/推送/拉取）已实现；未影子验收 |
| `src/views/workbench/components/SessionStatsDialog.vue` | 185 | 2 | `get_usage_stats` | 1 | `desktop-gpui/src/session_stats.rs` `desktop-gpui/src/workbench.rs` `desktop-gpui/src/sidebar_view.rs` | 部分 | Tauri 三段布局（用量汇总 / 四分类 / 模型前 8，占比以入选 8 行之和为分母、四舍五入取整）、命中率 cacheRead/(cacheRead+input) toFixed(1)%、费用两位小数、副标显示项目名；侧栏项目右键可看非当前项目，顶栏入口跟随当前会话项目并在切换会话 / 关闭时复位（旧 sidebar Panel::Stats Dialog 已删）；回合结束 TurnFinished 与 3s / 30s 定时器触发 400ms 防抖刷新；未影子验收 |
| `src/views/workbench/components/ScheduleManagerDialog.vue` | 889 | 17 | `list_omp_models` `pick_directory` | 19 | `desktop-gpui/src/management.rs` `desktop-gpui/src/sidebar_view.rs` | 部分 | GPUI 侧栏定时任务面板与调度数据已实现；未影子验收 |
| `src/views/workbench/components/FlowLibraryDialog.vue` | 644 | 11 | `delete_resource` `delete_skill` | 12 | `desktop-gpui/src/management.rs` `desktop-gpui/src/sidebar_view.rs` | 部分 | 流程库数据/列表落点已有；弹窗 UI 未核对；未影子验收 |
| `src/views/workbench/components/AboutDialog.vue` | 223 | 4 | `open_url` | 14 | `desktop-gpui/src/home_dialogs.rs` | 部分 | GPUI 关于弹窗（版本/应用标识/更新检查）已实现；未影子验收 |
| `src/views/workbench/components/AboutUpdateSection.vue` | 469 | 9 | — | 13 | `desktop-gpui/src/home_dialogs.rs` `desktop-gpui/src/settings/data_view.rs` `omp-core/src/app_update.rs` | 部分 | GPUI 关于弹窗与设置中心关于页更新检查区块已实现；未影子验收 |
| `src/components/AppFeedbackDialog/index.vue` | 388 | 10 | `app_log_dir` `app_log_tail` `diagnostics_preview` `export_diagnostics` `open_in_app` `open_url` | 13 | `desktop-gpui/src/dialogs.rs` | 部分 | DialogKind::Feedback 已实现；未影子验收 |
| `src/components/RemoteAccessDialog/index.vue` | 770 | 20 | `app_log_tail` `remote_set_code` `remote_set_enabled` `remote_snapshot` `remote_update_config` | 10 | `desktop-gpui/src/remote_access.rs` | 部分 | 远程访问面板读取 relay 配置；未影子验收 |

## 2.4 会话界面（消息流 / HUD / 侧栏 / 终端 / Git / 文件 / 队列）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/views/workbench/index.vue` | 2758 | 96 | — | 122 | `desktop-gpui/src/workbench.rs` `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/connection_banner.rs` | 部分 | GPUI 工作台总装已补提示词历史召回、远程项目菜单与远程附件拦截；本轮补连接告警条状态与断开 toast/文案（connection_banner.rs），告警条 UI 与重连/结束按钮未渲染；remoteControlled 受控提示未接；未影子验收 |
| `src/views/workbench/components/TranscriptPane.vue` | 2854 | 39 | `open_html_export` `open_in_app` `session_usage` | 32 | `desktop-gpui/src/transcript_view.rs` `desktop-gpui/src/transcript_status_bar.rs` `desktop-gpui/src/transcript_float_bar.rs` `desktop-gpui/src/session_info_bar.rs` `desktop-gpui/src/transcript_markdown.rs` `desktop-gpui/src/transcript_store.rs` `desktop-gpui/src/session_actor.rs` | 部分 | 第六轮 transcript-ui：状态条迁入 transcript_status_bar.rs（三态折叠 force_expanded: Option<bool> / 只看对话 / 快速模式 / 取消重试 abort_retry / 用量限制胶囊 / 历史芯片三态 + ReloadHistory / 导出 HTML / 用时 ticker）；Popover 受控包裹上下文与能力触发按钮（context-panel-popover / capability-panel-popover，懒构建）；浮动工具条 transcript_float_bar.rs（>VIRTUALIZE_AFTER=120 渲染模式开关、历史问题、侧问、回到底部 ListState is_following_tail）；空态 / sessionStarting / 历史加载进度 / 恢复失败 / 等待行四变体；会话详情 info_open 按会话持久化；未影子验收，manualQa pending |
| `src/views/workbench/components/MessageRow.vue` | 870 | 19 | — | 12 | `desktop-gpui/src/transcript_view.rs` `desktop-gpui/src/transcript_store.rs` `omp-core/src/session_ui_state.rs` | 部分 | 第六轮 transcript-ui：user 文本 stripSkillExpansion、思考块「正在思考」与 user_toggled 持久化、计划批注（SessionUiState.plan_notes 读取 / 添加引导 / 清除）、回合后台任务芯片；http(s) 图片缩略图与多图切换已实现，blob: 图片 not-applicable（桌面无 blob 协议）；未影子验收，manualQa pending |
| `src/views/workbench/components/MessageMarkdown.vue` | 893 | 5 | `open_in_app` `open_url` `read_image_file` | 10 | `desktop-gpui/src/transcript_markdown.rs` `desktop-gpui/src/transcript_view.rs` | 部分 | 第六轮 transcript-ui：本地路径 Ctrl/⌘+点击资源管理器定位（远程 toast）、单击打开文件预览面板、外链系统浏览器 + 失败 toast、正文图片 lightbox、本地图片 LRU 60、fixed 语言集合 code_block_renderer；SVG 图表块未覆盖；未影子验收 |
| `src/views/workbench/components/MarkdownCodeBlock.vue` | 269 | 3 | — | 0 | `desktop-gpui/src/transcript_markdown.rs` `desktop-gpui/src/transcript_store.rs` | 部分 | 第六轮 transcript-ui：固定语言集合（rust/rs/python/py/javascript/js/typescript/ts/jsx/tsx/json/bash/sh/shell/zsh/powershell/ps1/html/css/scss/markdown/md/sql/yaml/yml/toml/go/java/kotlin/c/cpp/c++/csharp/cs/ruby/php/vue/diff/xml）使用自定义渲染（折叠 / 换行 / 复制 / 行号 ≤2000 / 行数 + 大小 meta）；未注册语言回退 kit 默认代码块；折叠 / 换行状态按内容哈希存 TranscriptStore 折叠表；未影子验收 |
| `src/views/workbench/components/ToolGroupRow.vue` | 231 | 4 | — | 6 | `desktop-gpui/src/transcript_store.rs` `desktop-gpui/src/transcript_view.rs` | 部分 | 第六轮 transcript-ui：读/搜 ≥2 且未失败并组、组头展开折叠、子项 ToolCard 注入、运行中统计；未影子验收，manualQa pending |
| `src/views/workbench/components/ToolCard.vue` | 842 | 5 | — | 6 | `desktop-gpui/src/transcript_view.rs` | 部分 | 第六轮 transcript-ui：运行态脉冲点、耗时按 started_at（缺失回退 created_at / ended_at）、truncation 徽标 + tooltip、参数 / 输出复制、原始输出复制、流式 pending「正在等待输出…」、file_output 落盘卡（Saved 路径 + 行数 + 字节 + 复制路径 + 打开文件夹；Failed 原因提示；落盘同步无 saving 中间态 not-applicable）、工具图片网格 http(s)；路径预览按钮与浏览器预览按钮为既有降级 / 部分；未影子验收 |
| `src/views/workbench/components/TranscriptRawOutput.vue` | 320 | 5 | `open_in_app` `save_transcript_output` | 2 | `omp-core/src/tool_output.rs` `desktop-gpui/src/transcript_view.rs` | 部分 | 第六轮 core-frames + transcript-ui：落盘阈值对齐 Tauri（24 行 / 4000 字节，diff ≤64KB 不落盘）；成功写 fileOutput{path,lines,bytes} 并替换为摘要、失败写 fileOutput.failed 保留原输出；原始输出折叠 / 展开全文、复制输出、流式 pending、truncation 提示、落盘卡 Saved/Failed；无 saving 中间态；未影子验收 |
| `src/views/workbench/components/SvgChartBlock.vue` | 380 | 2 | `save_export_file` | 4 | `desktop-gpui/src/svg_chart.rs` `desktop-gpui/src/transcript_view.rs` | 部分 | GPUI SVG 图表渲染/超限与失败回落/导出 SVG 已实现；PNG 光栅化导出按降级提示；未影子验收 |
| `src/views/workbench/components/SessionNameBar.vue` | 109 | 2 | — | 0 | `desktop-gpui/src/session_info_bar.rs` | 部分 | 会话名药丸/信息栏已有落点；未影子验收 |
| `src/views/workbench/components/TaskHudPanel.vue` | 963 | 11 | — | 0 | `desktop-gpui/src/task_hud.rs` | 部分 | 按会话折叠/开合（含 omp-core 会话态字段）、计数非零门控、智能体已完成/总数与运行计时、todo_auto_clear 按会话清理点、终端运行汇总已实现；剩余差异仅未影子比对与真机走查 |
| `src/views/workbench/components/TaskSidePanel.vue` | 769 | 19 | — | 59 | `desktop-gpui/src/session_side_panel.rs` | 部分 | 侧栏页签壳层已实现；Git/预览/终端运行页签未全覆盖 |
| `src/views/workbench/components/SessionMemoriesPanel.vue` | 525 | 17 | — | 0 | `desktop-gpui/src/memories_panel.rs` | 部分 | 记忆面板已实现；未影子验收 |
| `src/views/workbench/components/SubagentPanel.vue` | 539 | 6 | — | 20 | `desktop-gpui/src/agent_panels.rs` | 部分 | 子智能体列表/消息已实现；未逐个核对 |
| `src/views/workbench/components/BtwPanel.vue` | 788 | 13 | `clipboard_file_paths` | 14 | `desktop-gpui/src/btw_dialog.rs` | 部分 | BTW 面板已有落点；未影子验收 |
| `src/views/workbench/components/AgentDetailPanel.vue` | 514 | 3 | — | 12 | `desktop-gpui/src/agent_panels.rs` | 部分 | 子智能体面板/详情已有落点；未逐个点开核对 |
| `src/views/workbench/components/QuestionHistoryPanel.vue` | 666 | 5 | — | 17 | `desktop-gpui/src/question_history.rs` | 部分 | 提问历史面板含加载中与失败文案守卫；未影子验收 |
| `src/views/workbench/components/QueueEditDialog.vue` | 342 | 6 | `read_image_file` | 19 | `desktop-gpui/src/queue_panel.rs` `desktop-gpui/src/workbench.rs` | 已迁移 | 编辑弹窗渲染迁入 queue_panel.rs：正文 + 图片逐个删除 + 附件逐个删除 + 添加附件（图片扩展名读 base64）；保存写回 raw/message/images/attachments，取消丢弃编辑副本；测试 workbench::tests::queue_panel_reorders_edits_runs_now_and_clears；未影子验收 |
| `src/views/workbench/components/QueueConsolidationDialog.vue` | 187 | 6 | — | 0 | `desktop-gpui/src/queue_panel.rs` `desktop-gpui/src/queue_consolidation.rs` `desktop-gpui/src/workbench.rs` `omp-core/src/queue_edit.rs` | 已迁移 | 方案弹窗渲染迁入 queue_panel.rs（上移/下移/拆分/合并下一组/应用、依赖组禁移并提示、stale 提示、分析中「取消分析」）；状态与动作在 workbench.rs；测试 queue_consolidation::*、workbench::tests::queue_panel_*；未影子验收 |
| `src/views/workbench/components/SessionChangesPanel.vue` | 716 | 10 | — | 39 | `desktop-gpui/src/session_side_panel.rs` `desktop-gpui/src/session_changes_pill.rs` | 部分 | 变更列表已改用共享变更数据（状态图标/±行数/修改次数/时间/来源/子智能体合并）；检查点撤销与撤销历史未迁；未影子验收 |
| `src/views/workbench/components/SessionChangesPill.vue` | 244 | 2 | — | 29 | `desktop-gpui/src/session_changes_pill.rs` | 部分 | 输入栏上方文件变更胶囊、最近修改 tips、Git ± 行数汇总与子智能体合并已实现；未影子验收 |
| `src/views/workbench/components/FileTreePanel.vue` | 1044 | 9 | `git_branches` `git_create_branch` `git_switch_branch` | 30 | `desktop-gpui/src/file_tree_panel.rs` `desktop-gpui/src/welcome_view.rs` | 部分 | GPUI 文件树/搜索/@ref 拖入输入框已实现；未影子验收 |
| `src/views/workbench/components/FileViewPane.vue` | 1534 | 17 | `git_diff` `git_discard` `git_stage` `git_status` `read_image_file` | 33 | `desktop-gpui/src/file_tree_panel.rs` | 部分 | 文件预览面板已实现；未影子验收 |
| `src/views/workbench/components/GitPanel.vue` | 1511 | 27 | `git_branch_changes` `git_branch_delete` `git_branches` `git_checkout_remote_branch` `git_commit` `git_create_branch` `git_diff` `git_discard` `git_fetch` `git_init` `git_log` `git_operation` `git_pull` `git_push` `git_stage` `git_status` `git_switch_branch` `install_portable_git` `omp_commit_generate` | 23 | `desktop-gpui/src/git_panel.rs` `desktop-gpui/src/session_side_panel.rs` `omp-core/src/git_ops.rs` | 部分 | GPUI Git 面板已对齐 Tauri：工作区/已暂存/未暂存/未跟踪/分支差异、逐文件 Diff、行选评论、AI 提交说明、分支切换/合并/变基/删除、远程抓取/拉取/推送、带泳道图与分页的提交历史、提交文件列表及单文件历史 Diff；未影子验收 |
| `src/views/workbench/components/GitDiffView.vue` | 344 | 12 | — | 0 | `desktop-gpui/src/git_panel.rs` `omp-core/src/git_ops.rs` | 部分 | GPUI Diff 视图已实现；未影子验收 |
| `src/views/workbench/components/GitCommitGraph.vue` | 243 | 1 | `git_commit_files` | 1 | `desktop-gpui/src/git_panel.rs` `omp-core/src/git_ops.rs` | 部分 | GPUI 提交历史列表已实现；未影子验收 |
| `src/views/workbench/components/GitBranchPicker.vue` | 541 | 5 | `git_branches` `git_init` `git_status` `git_worktree_list` | 20 | `desktop-gpui/src/project_ops.rs` | 部分 | 分支/worktree 操作逻辑已有；选择器 UI 未核对 |
| `src/views/workbench/components/RemoteGitPanel.vue` | 120 | 2 | — | 22 | `desktop-gpui/src/git_panel.rs` `omp-core/src/git_ops.rs` `omp-core/src/remote_host.rs` | 部分 | GPUI 远程 Git 只读状态已实现；未影子验收 |
| `src/views/workbench/components/TerminalDock.vue` | 450 | 7 | — | 8 | `desktop-gpui/src/terminal_dock.rs` | 部分 | 终端坞已实现；未影子验收 |
| `src/views/workbench/components/TerminalView.vue` | 379 | 0 | `pty_input` `pty_resize` `pty_start` `pty_stop` | 8 | `desktop-gpui/src/terminal_dock.rs` `desktop-gpui/src/dialogs.rs` | 部分 | 终端页签/终端坞已有落点；xterm 细节未核对 |
| `src/views/workbench/components/TerminalRunPanel.vue` | 327 | 1 | — | 0 | `desktop-gpui/src/terminal_run.rs` `desktop-gpui/src/workbench.rs` | 部分 | GPUI 命令运行面板（命令名/状态/起止/输出/关闭）已实现；未影子验收 |
| `src/views/workbench/components/BrowserPreviewPanel.vue` | 201 | 4 | `open_project_preview` `read_image_file` | 5 | `desktop-gpui/src/session_side_panel.rs` | 降级登记 | 侧栏浏览器页签仅本地端口提示/外部打开，按纯 GPUI 降级登记（docs/23 §6） |
| `src/views/workbench/components/DiffCommentDialog.vue` | 147 | 6 | — | 0 | `desktop-gpui/src/git_panel.rs` | 部分 | GPUI Diff 行选择评论弹窗已实现；未影子验收 |
| `src/views/workbench/components/ContextPanel.vue` | 479 | 5 | — | 0 | `desktop-gpui/src/session_panels.rs` `desktop-gpui/src/transcript_status_bar.rs` | 部分 | 内容函数 context_popover_content 在 desktop-gpui/src/session_panels.rs（六段拆分 / 容量行 / 速度 / 本会话 5 格汇总 / 四分类格 / 模型分布）；第六轮 transcript-ui 用受控 MyPopover("context-panel-popover") 包裹触发按钮（placement TopEnd、width 340、open 懒构建、on_open_change 写回 wb.context_open）；未影子验收，manualQa pending |
| `src/views/workbench/components/CapabilityPanel.vue` | 688 | 2 | `list_capabilities` | 4 | `desktop-gpui/src/session_panels.rs` `desktop-gpui/src/transcript_status_bar.rs` | 部分 | 内容函数 capability_popover_content 在 desktop-gpui/src/session_panels.rs（技能 / MCP / 工具等能力清单）；第六轮 transcript-ui 用受控 MyPopover("capability-panel-popover") 包裹触发按钮，open 懒构建，on_open_change 写回 wb.capability_open；未影子验收，manualQa pending |
| `src/views/workbench/components/ExtensionWidgetCards.vue` | 115 | 0 | — | 0 | `desktop-gpui/src/extension_widgets.rs` `desktop-gpui/src/workbench.rs` | 部分 | 状态卡与挂件卡（ANSI 清洗、500 字符/行、50 行、键数/键长上限、原位替换）已实现；无点击展开，同 Tauri；未影子验收 |
| `src/views/workbench/components/UiRequestDialog.vue` | 3300 | 36 | `open_url` `read_image_file` | 6 | `desktop-gpui/src/ui_request.rs` `desktop-gpui/src/workbench.rs` `desktop-gpui/src/ui_request_dialog.rs` `desktop-gpui/src/session_actor.rs` | 部分 | 六类弹窗已完成：多选+Other 自动收卷链、form 媒体字段与预览、自适应分页与草稿跨页、formIncomplete 提示（不阻止提交）、select initialIndex 与续帧游标、无关闭 X/遮罩不关/Esc 取消、标题单行截断；降级：editor 弹窗为纯文本无语言高亮（m13 范围外）；未影子验收 |
| `src/views/workbench/components/SessionStatsDialog.vue` | 185 | 2 | `get_usage_stats` | 1 | `desktop-gpui/src/session_stats.rs` `desktop-gpui/src/workbench.rs` `desktop-gpui/src/sidebar_view.rs` | 部分 | Tauri 三段布局（用量汇总 / 四分类 / 模型前 8，占比以入选 8 行之和为分母、四舍五入取整）、命中率 cacheRead/(cacheRead+input) toFixed(1)%、费用两位小数、副标显示项目名；侧栏项目右键可看非当前项目，顶栏入口跟随当前会话项目并在切换会话 / 关闭时复位（旧 sidebar Panel::Stats Dialog 已删）；回合结束 TurnFinished 与 3s / 30s 定时器触发 400ms 防抖刷新；未影子验收 |
| `src/views/workbench/components/LiveSessionsPanel.vue` | 474 | 3 | — | 11 | `desktop-gpui/src/live_sessions.rs` | 部分 | 运行中会话面板已有落点；未影子验收 |
| `src/views/workbench/components/WorkflowPanel.vue` | 1028 | 20 | `agent_send` `open_in_app` `workflow_capabilities` `workflow_delete_saved` `workflow_export_script_artifacts` `workflow_get_run` `workflow_list_runs` `workflow_list_saved` `workflow_list_script_runs` `workflow_resume` `workflow_save_saved` `workflow_stop` `workflow_write_pending_script` | 25 | `desktop-gpui/src/flow_panel.rs` `omp-core/src/flow_library.rs` `omp-core/src/workflow_dag.rs` | 部分 | GPUI 工作流卡片/编辑/编译预览/运行（默认参数）/导出/删除已实现；保存/运行记录页与运行参数弹窗未迁移；未影子验收 |
| `src/views/workbench/components/FlowEditorDialog.vue` | 407 | 5 | `read_capability_file` `save_skill` `skill_list_files` `skill_restore_backup` `skill_write_file` | 5 | `desktop-gpui/src/flow_panel.rs` `omp-core/src/flow_library.rs` | 部分 | GPUI 流程编辑弹窗（JSON 校验/保存）已实现；未影子验收 |
| `src/views/workbench/components/WorkflowGraphEditor.vue` | 358 | 10 | — | 0 | `desktop-gpui/src/flow_panel.rs` `omp-core/src/workflow_dag.rs` `omp-core/src/flow_library.rs` | 部分 | GPUI DAG 图形/JSON 双模式编辑器（节点分层布局、拖拽/点击连线、属性面板、诊断条、编译预览）已实现；未影子验收 |
| `src/views/workbench/components/VsCodeIcon.vue` | 25 | 0 | — | 0 | `desktop-gpui/src/workbench.rs` | 部分 | GPUI 打开方式菜单含 VS Code 项（用文本项替代内联 SVG 图标）；未影子验收 |
| `src/views/workbench/components/FlowComposeDialog.vue` | 211 | 2 | — | 5 | `desktop-gpui/src/flow_panel.rs` `omp-core/src/flow_library.rs` | 部分 | GPUI 流程编排（新建/步骤顺序/定义编辑）已实现；未影子验收 |
| `src/views/workbench/components/ComposerBar.vue` | 3339 | 48 | — | 55 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/welcome_state.rs` `desktop-gpui/src/workbench.rs` `desktop-gpui/src/queue_panel.rs` `desktop-gpui/src/queue_consolidation.rs` `desktop-gpui/src/oneshot.rs` `omp-core/src/queue_edit.rs` | 部分 | GPUI 欢迎态/会话态输入栏共用渲染（welcome_view.rs::toolbar/render_session_composer）。第 1 轮：队列面板/编辑弹窗/AI 合并迁出 queue_panel.rs 与 queue_consolidation.rs，队列校验抽到 omp-core/src/queue_edit.rs。第 4 轮：输入框 disabled（composer_disabled 接 Textarea::disabled）、发送键 sending 禁用+Loading 图标（send_button_state）、↑↓ 历史首末行/选区/修饰键门控与 Ctrl+↑ 历史选择器（history_key_action + history_picker）、斜杠 MAX_ITEMS=120、@ MAX_ITEMS=50 + 150ms 防抖 + 远程降级、补全底部计数、运行胶囊 TURN_HOLD_MS=5000（TurnHold/live_turn_active/live_turn_elapsed_ms）、GoalChip 6 状态+墙钟耗时+预算百分比+40 字摘要、低优先级模式（slow mode）开关（welcome_view mode_menu 与窄屏子菜单、workbench slow_modes/slow_supported/slow_scopes + active_slow_mode、session_actor SetSlowMode RPC、app SetSlowMode→Command）。未完成：planAutoEnter/Exit、approvePlanByTyping、保存为流程、规则角标、极速·思考不支持 toast、窄宽收纳分包、草稿快照含附件图片 20 份、选中文字拖入 6px、拖入草稿；exited 态门控暂未接。未影子验收。 |
| `src/views/workbench/components/ComposerTextarea.vue` | 97 | 0 | — | 0 | `desktop-gpui/src/welcome_view.rs` | 部分 | 自适应行数、IME 守卫已实现；未影子验收 |
| `src/views/workbench/components/ComposerMore.vue` | 211 | 3 | — | 0 | `desktop-gpui/src/compact_menu.rs` `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/workbench.rs` | 部分 | more_menu 已常驻窄宽收纳（无分包折叠）；含费用上限/目标/上下文来源/记忆等入口；低优先级模式（slow mode）开关已接（welcome_view 模式菜单 + workbench active_slow_mode）；极速·思考不支持 toast 未实现。未影子验收。 |
| `src/views/workbench/components/ModelPicker.vue` | 827 | 8 | — | 4 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/settings/models_view.rs` | 部分 | 模型下拉含搜索、供应商分组、能力描述、管理模型入口；未实现基于 reliability.model_choice_stats 的常用前 3 与 MAX_VISIBLE_MODELS=12 上限，面板宽度未按 PANEL_MAX_WIDTH=340 对齐。未影子验收。 |
| `src/views/workbench/components/PersonaChip.vue` | 235 | 3 | — | 11 | `desktop-gpui/src/session_prompt.rs` `desktop-gpui/src/settings/prompts_view.rs` `desktop-gpui/src/welcome_view.rs` | 部分 | 输入窗口的人格下拉已按需求移除；人格仍在会话信息栏展示，选中/生效逻辑保留（session_prompt / prompts_view）；未影子验收。 |
| `src/views/workbench/components/GoalChip.vue` | 437 | 7 | — | 0 | `desktop-gpui/src/goal_dialog.rs` `desktop-gpui/src/session_actor.rs` `desktop-gpui/src/welcome_state.rs` `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/workbench.rs` | 部分 | 欢迎态 Goal 草稿 chip（welcome-goal / welcome-goal-edit）与目标编辑 dialog（goal_dialog.rs）已有；第 4 轮：Update::Goal 保存原始状态 JSON；welcome_state 新增 goal_status_label（6 状态中文）/goal_elapsed_label（墙钟秒/分/小时）/goal_chip_summary（>40 字截断加 …）/goal_budget_percent（上限 100）；welcome_view 目标芯片显示摘要、预算%、状态、耗时，paused（enabled=false）降透明，无会话态显示「待创建」，含纯逻辑测试「目标芯片覆盖六种状态与时长预算摘要」。未完成：完整管理对话框（创建/编辑/暂停/完成/放弃/run 动作与 toast）、planAutoEnter/Exit。未影子验收。 |
| `src/views/workbench/components/ExpertTeamPicker.vue` | 192 | 2 | `workflow_list_saved` | 1 | `desktop-gpui/src/sidebar_view.rs` `omp-core/src/expert_teams.rs` | 部分 | GPUI 项目抽屉专家团多选（读取/绑定/清除）已实现；未影子验收 |
| `src/views/workbench/components/SlashCommandMenu.vue` | 360 | 4 | — | 0 | `desktop-gpui/src/welcome_state.rs` | 部分 | 斜杠补全列表已有；菜单 UI 未核对；未影子验收 |
| `src/views/workbench/components/FileMentionMenu.vue` | 204 | 2 | — | 26 | `desktop-gpui/src/welcome_state.rs` | 部分 | 补全含文件项；@ 提及菜单 UI 未核对；未影子验收 |
| `src/views/workbench/components/QuickPromptBar.vue` | 637 | 7 | — | 14 | `desktop-gpui/src/welcome_view.rs` | 部分 | GPUI 欢迎态快捷提示条（管理提示词/点击填入）已实现；会话态快捷栏未核对；未影子验收 |
| `src/views/workbench/components/UsageSummaryRows.vue` | 144 | 0 | — | 0 | `desktop-gpui/src/session_stats.rs` `desktop-gpui/src/session_panels.rs` | 部分 | 用量汇总行（累计 Tokens + 5 格：命中率 / 回合 / 场次 / 费用 / 用时）由 session_stats.rs 的 UsageSummary::view 统一提供，统计弹窗与上下文面板共用；未影子验收 |
| `src/views/workbench/components/UsageBreakdownGrid.vue` | 76 | 0 | — | 0 | `desktop-gpui/src/session_stats.rs` `desktop-gpui/src/session_panels.rs` | 部分 | 四分类格（输入 / 输出 / 缓存读 / 缓存写）在统计弹窗与上下文面板均已实现；未影子验收 |
| `src/views/workbench/components/ModelBreakdownList.vue` | 140 | 0 | — | 0 | `desktop-gpui/src/session_stats.rs` `desktop-gpui/src/session_panels.rs` | 部分 | 按模型分布前 8（过滤 0 值、以入选之和为分母）在统计弹窗与上下文面板均已实现；未影子验收 |
| `src/components/AppImageViewer.vue` | 641 | 16 | — | 0 | `desktop-gpui/src/transcript_view.rs` | 部分 | 对话流图片灯箱已实现；欢迎态附件查看未核对；未影子验收 |
| `src/views/workbench/components/composer-extras.ts` | 540 | 0 | `clipboard_file_paths` `read_image_file` | 19 | `desktop-gpui/src/welcome_view.rs` | 部分 | 附件/图片状态部分覆盖；按会话草稿快照未核对；未影子验收 |
| `src/views/workbench/components/composer-more.ts` | 21 | 0 | — | 0 | `desktop-gpui/src/compact_menu.rs` | 部分 | 底栏更多菜单项部分覆盖；未核对全部条目；未影子验收 |
| `src/views/workbench/components/use-workbench-composer.ts` | 488 | 0 | — | 44 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/session_prompt.rs` `desktop-gpui/src/workbench.rs` `omp-core/src/prompt_history.rs` | 部分 | GPUI 输入态/发送/草稿/提示词历史召回已实现；未影子验收 |
| `src/views/workbench/components/use-workbench-sessions.ts` | 1887 | 0 | `pick_directory` `set_mcp_session_override` `set_session_mcp_allowed` | 56 | `desktop-gpui/src/workbench.rs` `desktop-gpui/src/session_actor.rs` `desktop-gpui/src/connection_banner.rs` `desktop-gpui/src/home_dialogs.rs` `desktop-gpui/src/mcp_pending.rs` | 部分 | 会话创建/切换/事件处理与远程会话启动（omp 后端）已实现；补：MCP 待应用登记与 1s 轮询重启（默认重启路径，无 overlay/临时解禁）、远程会话退出保留历史并标记连接丢失、启动弹窗异常段 + RECENT_SESSION_PICK_LIMIT=5 普通最近会话条与异常/正常标签；远程会话列表、告警条重连/结束按钮 UI 未实现；未影子验收 |
| `src/views/workbench/components/use-workbench-panels.ts` | 279 | 0 | — | 5 | `desktop-gpui/src/session_side_panel.rs` | 部分 | 主副窗口占比 20–60%（默认 30）、5px 分隔条拖拽/键盘/双击复位/ARIA、每会话状态隔离、欢迎态项目级面板与远程隐藏预览已对齐；未影子验收 |
| `src/views/workbench/components/use-workbench-files.ts` | 265 | 0 | — | 7 | `desktop-gpui/src/file_tree_panel.rs` | 部分 | 文件树/预览状态部分覆盖；未核对 |
| `src/views/workbench/components/use-workbench-plan.ts` | 225 | 0 | `set_plan_pending` | 6 | `desktop-gpui/src/transcript_view.rs` `desktop-gpui/src/welcome_state.rs` `desktop-gpui/src/welcome_view.rs` | 部分 | 已有目标草稿 chip 与目标编辑状态机（begin/commit/cancel_goal_edit）、计划卡/计划确认（confirm_plan 恢复 plan_prev_modes 后发送）；未实现 planAutoEnter/planAutoExit、approvePlanByTyping、保存为流程与规则角标。未影子验收。 |
| `src/views/workbench/components/use-workbench-drop.ts` | 81 | 0 | — | 3 | `desktop-gpui/src/welcome_view.rs` | 部分 | GPUI 外部文件拖入遮罩/附件计数与远程项目拦截已实现；未影子验收 |
| `src/views/workbench/components/use-text-drag.ts` | 396 | 0 | — | 0 | `desktop-gpui/src/welcome_view.rs` `desktop-gpui/src/file_tree_panel.rs` | 部分 | 已接文件树 @ref 拖入；未实现选中文字拖入（DRAG_THRESHOLD_PX=6 / buildDropText / insertDraftText）与拖入草稿。未影子验收。 |
| `src/views/workbench/components/session-ui-state.ts` | 235 | 0 | — | 0 | `omp-core/src/session_ui_state.rs` `desktop-gpui/src/workbench.rs` | 部分 | GPUI 会话 UI 状态内存 LRU（上限 20、不持久化）已实现；面板状态尚未全部迁入注册表；未影子验收 |
| `src/views/workbench/components/session-branch.ts` | 79 | 0 | — | 0 | `desktop-gpui/src/project_ops.rs` | 部分 | 分支/worktree 创建与校验逻辑已有落点；未核对 |
| `src/views/workbench/components/task-hud.ts` | 590 | 0 | — | 0 | `desktop-gpui/src/task_hud.rs` | 部分 | HUD 汇总/子智能体解析已实现；未核对 |
| `src/views/workbench/components/stats-breakdown.ts` | 55 | 0 | — | 0 | `desktop-gpui/src/session_stats.rs` `desktop-gpui/src/session_panels.rs` | 部分 | 四分类格（输入 / 输出 / 缓存读 / 缓存写）与模型分布在统计弹窗与上下文面板均已实现；未影子验收 |
| `src/views/workbench/components/stats-summary.ts` | 50 | 0 | — | 0 | `desktop-gpui/src/session_stats.rs` | 部分 | 命中率口径 cacheRead/(cacheRead+input) 已对齐；未影子验收 |
| `src/views/workbench/components/pending-jump.ts` | 54 | 0 | — | 0 | `desktop-gpui/src/transcript_view.rs` | 部分 | 会话内定位跳转部分覆盖；未核对 |
| `src/views/workbench/components/use-collapsible-row.ts` | 130 | 0 | — | 0 | `desktop-gpui/src/transcript_store.rs` | 部分 | 展开/折叠记忆部分覆盖；未核对 |
| `src/views/workbench/components/use-git-status.ts` | 148 | 0 | `git_status` | 23 | `desktop-gpui/src/project_ops.rs` | 部分 | Git 分支/状态读取逻辑已实现；未核对 |
| `src/views/workbench/components/use-subagent-transcript.ts` | 227 | 0 | — | 3 | `desktop-gpui/src/agent_panels.rs` | 部分 | 子智能体消息流已实现；未核对 |
| `src/views/workbench/components/temp-prompts.ts` | 132 | 0 | — | 0 | `omp-core/src/temp_prompts.rs` `desktop-gpui/src/workbench.rs` | 部分 | GPUI 按会话隔离内存 Map 与关闭清理已实现；UI 入口未接入；未影子验收 |
| `src/views/workbench/components/use-slash-commands.ts` | 278 | 0 | — | 0 | `desktop-gpui/src/welcome_state.rs` `desktop-gpui/src/welcome_view.rs` | 部分 | 第 4 轮：MAX_ITEMS=120、斜杠与 MCP 子命令前缀匹配、模糊命令排序、光标处 token 替换与多 token 回填、补全底部计数；未实现 dismiss 状态持久化细节与内置技能命令兜底清单完全对齐。未影子验收。 |
| `src/views/workbench/components/use-file-mentions.ts` | 169 | 0 | — | 26 | `desktop-gpui/src/welcome_state.rs` `desktop-gpui/src/workbench.rs` `desktop-gpui/src/welcome_view.rs` | 部分 | 第 4 轮：@ 补全 MAX_ITEMS=50、FILE_MENTION_DEBOUNCE_MS=150 防抖、远程项目降级、project root 扫描去重、目录项标记、多 token 回填带 @ 前缀与光标定位、stale generation 拒绝、底部计数「显示 N / total 项」；含纯逻辑测试（远程降级/文件截断计数/多 token 回填）。未影子验收。 |
| `src/views/workbench/components/guard-injection.ts` | 82 | 0 | — | 11 | `omp-core/src/guard_injection.rs` | 未核对/未迁移 | omp-core 护栏装配函数与单测已实现；尚未接入 agent 启动参数/提示词装配 |
| `src/views/workbench/components/workbench-types.ts` | 74 | 0 | — | 0 | `desktop-gpui/src/workbench.rs` `omp-core/src/session_ui_state.rs` | 部分 | GPUI 会话工作台类型/状态映射已实现；未影子验收 |
| `src/views/workbench/composables/use-session-changes.ts` | 446 | 0 | `git_checkpoint_chain` `git_checkpoint_drop_rewind` `git_checkpoint_preview` `git_checkpoint_record_rewind` `git_checkpoint_rewind` `git_checkpoint_snapshot` `git_status` | 29 | `desktop-gpui/src/session_changes_pill.rs` `desktop-gpui/src/session_side_panel.rs` | 部分 | 会话变更聚合、Git 统计（20s 轮询）、子智能体转录拉取（5s 轮询/分页/partial）已实现；检查点 rewind 未迁；未影子验收 |

## 2.5 设置中心（6 域 35 子页 / 供应商与模型 / MCP / 技能 / 提示词 / 人格 / 用量 / 远程控制）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/views/settings/index.vue` | 2379 | 30 | `app_log_dir` `app_log_settings` `app_restart` `autostart_enabled` `autostart_set` `get_omp_config_dir_status` `pick_directory` `proxy_settings_get` `proxy_settings_set` `proxy_test_connection` `set_log_retention` | 205 | `desktop-gpui/src/settings/view.rs` `desktop-gpui/src/settings/state.rs` `desktop-gpui/src/settings/models_view.rs` `desktop-gpui/src/settings/workspace_view.rs` `desktop-gpui/src/settings/data_view.rs` `desktop-gpui/src/settings/general_view.rs` `desktop-gpui/src/settings/appearance_view.rs` `desktop-gpui/src/settings/extensions_view.rs` | 部分 | 设置中心 6 域 35 页 155 字段；GPUI 已实现全部 35 页（通用、外观、模型与对话、扩展、工作区、数据与系统）；未影子验收 |
| `src/views/settings/components/AppControlPanel.vue` | 257 | 4 | `app_control_audit_clear` `app_control_audit_tail` `app_control_settings_get` `app_control_settings_set` `app_state_status` | 21 | `desktop-gpui/src/settings/data_view.rs` `desktop-gpui/src/control.rs` `omp-core/src/control.rs` `omp-core/src/control_http.rs` `omp-core/src/control_store.rs` `omp-core/src/app_control.rs` | 部分 | GPUI 应用控制设置与审计已实现，能力目录/作业/回收站/批量事务由统一控制层承载；未影子验收 |
| `src/views/settings/components/AppearanceThemePanel.vue` | 230 | 5 | — | 4 | `desktop-gpui/src/settings/view.rs` `desktop-gpui/src/settings/appearance_view.rs` | 部分 | GPUI 外观页主题/强调色/字号/动效/正文主题/布局/窗口/悬浮球已实现；未影子验收 |
| `src/views/settings/components/AutoFallbackSection.vue` | 72 | 0 | — | 12 | `desktop-gpui/src/settings/reliability.rs` `desktop-gpui/src/reliability.rs` | 部分 | GPUI 可靠性页降级链区块已实现；未影子验收 |
| `src/views/settings/components/AutoRetryPanel.vue` | 485 | 8 | `list_omp_config_entries` | 14 | `desktop-gpui/src/settings/reliability.rs` `desktop-gpui/src/reliability.rs` | 部分 | GPUI 可靠性页自动重试配置已实现；未影子验收 |
| `src/views/settings/components/AutoSwitchPanel.vue` | 556 | 10 | `list_omp_models` | 12 | `desktop-gpui/src/settings/reliability.rs` `desktop-gpui/src/reliability.rs` | 部分 | GPUI 可靠性页自动切换配置已实现；未影子验收 |
| `src/views/settings/components/CcSafetyNetPanel.vue` | 255 | 4 | `cc_safety_net_create_proposal` `cc_safety_net_open_gui` `cc_safety_net_state` | 6 | `desktop-gpui/src/settings/reliability.rs` `desktop-gpui/src/reliability.rs` | 部分 | GPUI 可靠性页安全网提案已实现；未影子验收 |
| `src/views/settings/components/CommandsPanel.vue` | 165 | 6 | `delete_resource` `list_capabilities` `save_command` `set_resource_enabled` | 8 | `desktop-gpui/src/settings/extensions_view.rs` | 部分 | GPUI 扩展页斜杠命令只读列表已实现；未影子验收 |
| `src/views/settings/components/CompactThresholdDialog.vue` | 884 | 13 | — | 6 | `desktop-gpui/src/settings/models_view.rs` `omp-core/src/omp_config.rs` | 部分 | GPUI 压缩阈值面板已实现；未影子验收 |
| `src/views/settings/components/ContextFilesPanel.vue` | 1040 | 8 | `list_context_files` `pick_directory` `save_context_file` | 25 | `desktop-gpui/src/settings/context_view.rs` | 部分 | GPUI 上下文与记忆页上下文文件面板已实现；未影子验收 |
| `src/views/settings/components/ContextOptimizeDialog.vue` | 445 | 10 | `list_context_backups` `prune_context_backups` `read_context_backup` `restore_context_backup` `save_context_file` `snapshot_context_file` | 20 | `desktop-gpui/src/settings/context_view.rs` | 部分 | GPUI 上下文与记忆页上下文优化已实现；未影子验收 |
| `src/views/settings/components/EvolutionPanel.vue` | 1299 | 24 | `evolution_apply` `evolution_auto_apply` `evolution_auto_scan` `evolution_auto_state` `evolution_block` `evolution_blocklist` `evolution_delete_suggestion` `evolution_disable` `evolution_enable` `evolution_list_suggestions` `evolution_preview_ttsr` `evolution_promote_ttsr` `evolution_reject` `evolution_save_suggestions` `evolution_scan` `evolution_set_auto_enabled` `evolution_set_enabled` `evolution_status` `evolution_unblock` | 34 | `desktop-gpui/src/settings/extensions_view.rs` | 部分 | GPUI 扩展页进化面板降级说明已实现；未影子验收 |
| `src/views/settings/components/ExpertLibraryDialog.vue` | 634 | 9 | — | 13 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/expert_teams.rs` | 部分 | GPUI 扩展页专家库列表已实现；未影子验收 |
| `src/views/settings/components/FallbackChainEditor.vue` | 365 | 6 | `list_omp_models` | 12 | `desktop-gpui/src/settings/reliability.rs` `desktop-gpui/src/reliability.rs` | 部分 | GPUI 可靠性页降级链编辑已实现；未影子验收 |
| `src/views/settings/components/HooksPanel.vue` | 174 | 6 | `delete_resource` `list_capabilities` `save_hook` `set_resource_enabled` | 8 | `desktop-gpui/src/settings/extensions_view.rs` | 部分 | GPUI 扩展页钩子只读列表已实现；未影子验收 |
| `src/views/settings/components/LoginCaptureDialog.vue` | 317 | 6 | `account_token_status` `login_capture_profiles_get` `login_capture_profiles_set` `open_login_capture` | 7 | `desktop-gpui/src/settings/models_view.rs` `omp-core/src/login_capture.rs` | 部分 | GPUI 登录捕获档案与令牌状态已实现；未影子验收 |
| `src/views/settings/components/MarketAuditList.vue` | 115 | 0 | — | 0 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/plugin_market.rs` | 部分 | GPUI 插件市场缓存列表已实现；未影子验收 |
| `src/views/settings/components/MarketSourcesDialog.vue` | 185 | 4 | `market_sources_get` `market_sources_set` | 2 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/plugin_market.rs` | 部分 | GPUI 市场来源列表已实现；未影子验收 |
| `src/views/settings/components/MarketplaceSourcesDialog.vue` | 217 | 12 | — | 0 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/plugin_market.rs` | 部分 | GPUI 市场来源管理与推荐源已实现；未影子验收 |
| `src/views/settings/components/McpMarketPanel.vue` | 573 | 9 | `market_mcp_install` `market_mcp_preview` `market_mcp_search` `market_sources_get` `open_url` | 6 | `desktop-gpui/src/settings/extensions_view.rs` | 部分 | GPUI MCP 市场降级说明已实现（市场刷新依赖 omp CLI）；未影子验收 |
| `src/views/settings/components/McpPanel.vue` | 599 | 12 | `delete_mcp_server` `list_capabilities` `probe_mcp_server` `save_mcp_server` `set_mcp_enabled` | 16 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/mcp_config.rs` | 部分 | GPUI MCP 服务器列表/编辑/启停/删除已实现；未影子验收 |
| `src/views/settings/components/McpServerFormDialog.vue` | 173 | 3 | — | 0 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/mcp_config.rs` | 部分 | GPUI MCP 表单内联编辑已实现；未影子验收 |
| `src/views/settings/components/McpToolsDialog.vue` | 242 | 3 | — | 0 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/mcp_config.rs` | 部分 | GPUI MCP 工具枚举降级说明已实现；未影子验收 |
| `src/views/settings/components/ModelsPanel.vue` | 4423 | 52 | `delete_models_provider` `export_models_config` `import_provider_config` `list_provider_models` `lookup_model_metadata` `open_url` `read_models_config` `save_models_provider` `test_provider_connection` `zai_auth_status` `zcode_proxy_info` | 53 | `desktop-gpui/src/settings/models_view.rs` `omp-core/src/model_catalog.rs` | 部分 | GPUI 供应商与模型增删改、启停、排序、登录入口已实现；未影子验收 |
| `src/views/settings/components/OmpConfigBrowser.vue` | 488 | 10 | `list_omp_config_entries` `save_omp_config_entries` | 6 | `desktop-gpui/src/settings/workspace_view.rs` `omp-core/src/omp_config.rs` | 部分 | GPUI 全量配置项浏览与写回已实现；未影子验收 |
| `src/views/settings/components/OmpConfigPanel.vue` | 742 | 14 | `list_omp_models` `open_in_app` `read_omp_config` `save_omp_config` `write_omp_config_raw` | 11 | `desktop-gpui/src/settings/workspace_view.rs` `omp-core/src/omp_config.rs` | 部分 | GPUI 工作区 omp 配置面板（表单/原始 YAML/全量条目）已实现；未影子验收 |
| `src/views/settings/components/OmpGcPanel.vue` | 202 | 5 | `omp_gc_apply` `omp_gc_preview` | 2 | `desktop-gpui/src/settings/data_view.rs` `omp-core/src/omp_env.rs` | 部分 | GPUI omp gc 预览/确认执行已实现；未影子验收 |
| `src/views/settings/components/PersonasPanel.vue` | 1085 | 15 | — | 13 | `desktop-gpui/src/settings/prompts_view.rs` | 部分 | GPUI 提示词与人格页人格管理已实现；未影子验收 |
| `src/views/settings/components/PetBrowser.vue` | 573 | 8 | `open_url` `pick_directory` | 7 | — | 不适用 | 桌宠功能废弃，GPUI 版本不迁移；保留台账登记 |
| `src/views/settings/components/PluginDetailDialog.vue` | 386 | 5 | `plugin_features` `plugin_set_features` | 2 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/plugin_market.rs` | 部分 | GPUI 插件详情内联展开已实现；未影子验收 |
| `src/views/settings/components/PluginsPanel.vue` | 4078 | 93 | `list_marketplace_plugins` `list_plugin_marketplaces` `list_plugins` `npm_descriptions_translate` `npm_translations_get` `open_url` `plugin_install` `plugin_marketplace_add` `plugin_marketplace_remove` `plugin_marketplace_update` `plugin_set_enabled` `plugin_source_audit` `plugin_source_verify` `plugin_uninstall` `plugin_upgrade` `project_stack_analyze` `skill_catalog_get_patch` `skill_catalog_set_patch` `skill_repair_rollback` `skill_repair_run` `skill_security_release` `skill_security_repair_prompt` `skill_security_scan_plugin` `skill_security_state` | 41 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/plugin_market.rs` | 部分 | GPUI 插件列表/启停/市场缓存已实现；未影子验收 |
| `src/views/settings/components/ProjectsPanel.vue` | 450 | 10 | `open_in_app` `pick_directory` | 13 | `desktop-gpui/src/settings/workspace_view.rs` `omp-core/src/sidebar_state.rs` | 部分 | GPUI 项目列表管理已实现；未影子验收 |
| `src/views/settings/components/PromptsPanel.vue` | 917 | 18 | — | 11 | `desktop-gpui/src/settings/prompts_view.rs` | 部分 | GPUI 提示词与人格页提示词管理已实现；未影子验收 |
| `src/views/settings/components/ProseThemePanel.vue` | 331 | 6 | — | 0 | `desktop-gpui/src/settings/appearance_view.rs` | 部分 | GPUI 正文主题 4 风格选择与预览已实现（31 套降级）；未影子验收 |
| `src/views/settings/components/ProviderLoginDialog.vue` | 29 | 2 | — | 14 | `desktop-gpui/src/settings/models_view.rs` | 部分 | GPUI 供应商登录入口已接入 RPC；未影子验收 |
| `src/views/settings/components/ProviderLoginPanel.vue` | 360 | 5 | — | 14 | `desktop-gpui/src/settings/models_view.rs` | 部分 | GPUI 供应商登录面板已接入 RPC；未影子验收 |
| `src/views/settings/components/ProviderLogoutDialog.vue` | 232 | 1 | — | 0 | `desktop-gpui/src/settings/models_view.rs` | 部分 | GPUI 供应商登出已接入 RPC；未影子验收 |
| `src/views/settings/components/QuotaQueryDialog.vue` | 1025 | 12 | `account_token_status` `open_login_capture` `quota_auth_session_clear` `quota_auth_session_status` `quota_default_script` `quota_login_profile` `quota_script_vars` | 22 | `desktop-gpui/src/settings/data_view.rs` `omp-core/src/quota/mod.rs` | 部分 | GPUI 配额试查询已实现（不联网，展示请求预览与变量）；未影子验收 |
| `src/views/settings/components/QuotaSpecEditor.vue` | 478 | 8 | — | 0 | `desktop-gpui/src/settings/data_view.rs` `omp-core/src/quota/mod.rs` | 部分 | GPUI 配额源编辑已实现；未影子验收 |
| `src/views/settings/components/QuotaVarsDialog.vue` | 483 | 7 | — | 0 | `desktop-gpui/src/settings/data_view.rs` `omp-core/src/quota/mod.rs` | 部分 | GPUI 配额脚本变量查看已实现；未影子验收 |
| `src/views/settings/components/RemoteControlPanel.vue` | 1096 | 30 | `remote_set_code` `remote_set_enabled` `remote_set_models_sync_enabled` `remote_set_models_sync_key` `remote_set_session_sync_enabled` `remote_set_session_sync_key` `remote_snapshot` `remote_update_config` | 28 | `desktop-gpui/src/settings/workspace_view.rs` `omp-core/src/session_sync.rs` | 部分 | GPUI 远程访问配置读写已实现；relay/同步服务未接通，未影子验收 |
| `src/views/settings/components/RemoteHostsPanel.vue` | 302 | 12 | — | 30 | `desktop-gpui/src/settings/workspace_view.rs` `omp-core/src/remote_host.rs` | 部分 | GPUI 远程主机管理与 SSH 配置导入已实现；未影子验收 |
| `src/views/settings/components/ResourceListPanel.vue` | 288 | 5 | — | 0 | — | 未核对/未迁移 | — |
| `src/views/settings/components/ShortcutsPanel.vue` | 76 | 3 | — | 0 | `desktop-gpui/src/settings/general_view.rs` `desktop-gpui/src/settings/view.rs` | 部分 | GPUI 快捷键只读清单已实现；未影子验收 |
| `src/views/settings/components/SkillMarketPanel.vue` | 584 | 10 | `market_skill_deep_scan` `market_skill_install` `market_skill_preview` `market_skill_search` `market_sources_get` `open_url` | 7 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/skill_market.rs` | 部分 | GPUI 技能市场缓存列表已实现；未影子验收 |
| `src/views/settings/components/SkillsPanel.vue` | 468 | 8 | `delete_skill` `list_capabilities` `save_skill` `set_skill_enabled` `skill_security_state` | 16 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/skill_market.rs` | 部分 | GPUI 技能列表与删除已实现；未影子验收 |
| `src/views/settings/components/SubagentsPanel.vue` | 777 | 12 | `delete_subagent` `list_capabilities` `list_omp_models` `save_subagent` `set_subagent_enabled` `set_subagent_model_override` | 18 | `desktop-gpui/src/settings/extensions_view.rs` `omp-core/src/expert_teams.rs` | 部分 | GPUI 子智能体只读列表已实现；未影子验收 |
| `src/views/settings/components/TelemetrySettings.vue` | 74 | 1 | — | 6 | `desktop-gpui/src/settings/general_view.rs` `omp-core/src/telemetry.rs` `omp-core/src/telemetry_client.rs` | 部分 | GPUI 遥测开关、配置/队列/最近发送/错误状态摘要已接入唯一同意真值；未影子验收 |
| `src/views/settings/components/TerminalPanel.vue` | 360 | 1 | — | 4 | `desktop-gpui/src/settings/workspace_view.rs` `desktop-gpui/src/terminal_dock.rs` | 部分 | GPUI 终端偏好面板并应用于终端坞；未影子验收 |
| `src/views/settings/components/TerminalThemePreview.vue` | 111 | 0 | — | 4 | `desktop-gpui/src/settings/workspace_view.rs` | 部分 | GPUI 终端主题预览已实现；未影子验收 |
| `src/views/settings/components/ToolsPanel.vue` | 194 | 6 | `delete_resource` `list_capabilities` `save_tool` `set_resource_enabled` | 8 | `desktop-gpui/src/settings/extensions_view.rs` | 部分 | GPUI 自定义工具只读列表已实现；未影子验收 |
| `src/views/settings/components/UsageDonut.vue` | 217 | 0 | — | 0 | `desktop-gpui/src/settings/usage_view.rs` `omp-core/src/usage.rs` | 部分 | 分模型（前 5 + 其他，6 行不折）/分供应商环形图 canvas 自绘（220px，内径 62%/外径 86%）；中心区间总量、图例（>6 行内滚）、扇区悬浮提示、空态；未影子验收 |
| `src/views/settings/components/UsageHeatmap.vue` | 270 | 1 | — | 0 | `desktop-gpui/src/settings/usage_view.rs` `omp-core/src/usage.rs` | 部分 | 整年热力图自绘（月份轴/周几/少→多图例/4 项统计/逐格悬浮/按卡片宽反推格子 6~12px，触底 4px 横向滚动）+ 年份下拉；未影子验收 |
| `src/views/settings/components/UsagePanel.vue` | 1024 | 4 | `get_usage_stats` | 12 | `desktop-gpui/src/settings/usage_view.rs` `omp-core/src/usage.rs` | 部分 | 全历史概览（左主卡累计 Token + 3×2 次级指标）、近 1/7/30/90 天/全部/自定义区间（日期框只读回填 + 应用）、Token 构成、平滑趋势（y/x 轴、图例、日总量线、逐点悬浮、单日点）、双环形、项目表（占比条/已归档/含已删除会话）、错误态/空态、窗口激活重拉、供应商别名与品牌名、窄窗口响应式；未影子验收 |
| `src/views/settings/components/ZaiLoginDialog.vue` | 42 | 2 | — | 3 | `desktop-gpui/src/settings/models_view.rs` | 部分 | GPUI Zai OAuth 登录已接入 RPC；未影子验收 |
| `src/views/settings/components/ZaiLoginPanel.vue` | 204 | 2 | — | 3 | `desktop-gpui/src/settings/models_view.rs` | 部分 | GPUI Zai 登录面板已接入 RPC；未影子验收 |
| `src/views/settings/components/mcp-args.ts` | 66 | 0 | — | 0 | `omp-core/src/mcp_config.rs` | 部分 | GPUI MCP 参数解析与格式化已实现（omp-core mcp_config）；未影子验收 |
| `src/views/settings/components/models-order.ts` | 72 | 0 | — | 4 | `desktop-gpui/src/settings/models_view.rs` `omp-core/src/model_catalog.rs` | 部分 | GPUI 供应商上下移排序已实现；未影子验收 |

## 2.6 独立窗口（悬浮球 / 悬浮面板 / 桌面活动；桌宠已废弃）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/views/float-ball/index.vue` | 334 | 6 | `ball_enter` `ball_leave` `float_open_menu` `float_panel_pinned` `show_float_panel` `show_main_window` `toggle_float_panel_pin` | 11 | `desktop-gpui/src/float_ball.rs` `desktop-gpui/src/app.rs` | 部分 | 独立悬浮球窗口已实现：64×64 透明置顶、拖拽落盘、悬停面板、单击固定、双击唤起主界面、右键菜单（显示主界面/固定/隐藏）；已接入配额查询（每 30 秒刷新），球心双环展示主配额源前两档占比、无数据时显示脉冲点；未迁移重置券/积分/登录窗口 |
| `src/views/float-panel/index.vue` | 1086 | 14 | `close_float_panel` `float_panel_pinned` `float_panel_reposition` `hide_float_panel` `minimax_credit_set_fallback` `minimax_credit_status` `minimax_reset_status` `minimax_reset_use` `open_login_capture` `zcode_reset_idempotency_key` `zcode_reset_status` `zcode_reset_use` | 16 | `desktop-gpui/src/float_ball.rs` | 部分 | 悬停配额面板已实现：多源标签切换、主配额环与用量/重置时间、补充指标、错误与空态、手动刷新、已固定标记、打开配额设置；未迁移重置券/积分/登录窗口 |
| `src/views/desktop-pet/index.vue` | 476 | 1 | `pet_open_menu` `pet_set` `show_main_window` | 8 | — | 不适用 | 桌宠功能废弃，GPUI 版本不迁移；保留台账登记 |
| `src/views/desktop-activity/index.vue` | 121 | 0 | `desktop_activity_latest` | 4 | — | 降级登记 | 独立窗口（桌面活动）：docs/23 §6 降级登记，后续专项；首轮不迁移 |

## 2.7 业务服务与配置（services / config / stores / composables）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/services/hermes/gateway-client.ts` | 352 | 0 | — | 0 | — | 降级登记 | GPUI 未实现 Hermes 网关/远程开发（docs/23 §6 Hermes 网关/远程开发降级） |
| `src/services/hermes/session-adapter.ts` | 165 | 0 | — | 0 | — | 降级登记 | GPUI 未实现 Hermes 网关/远程开发（docs/23 §6 Hermes 网关/远程开发降级） |
| `src/services/hermes/session.ts` | 390 | 0 | — | 33 | — | 降级登记 | GPUI 未实现 Hermes 网关/远程开发（docs/23 §6 Hermes 网关/远程开发降级） |
| `src/services/http-get.ts` | 56 | 0 | — | 3 | — | 未核对/未迁移 | — |
| `src/services/logger.ts` | 566 | 0 | `remote_client_log` | 3 | — | 未核对/未迁移 | — |
| `src/services/market/market-view.ts` | 71 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/app-platform.ts` | 39 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/app-state.ts` | 285 | 0 | `app_state_load` `app_state_migrate_legacy` `app_state_save` `app_state_status` | 17 | — | 未核对/未迁移 | — |
| `src/services/omp/app-ui-actions.ts` | 800 | 0 | `remote_session_list` | 21 | `omp-core/src/app_ui_actions.rs` `desktop-gpui/src/app_ui_actions.rs` | 部分 | GPUI 白名单 48 项与参数校验已实现，设置/提示词/人格/会话/流程核心动作已接通；未影子验收 |
| `src/services/omp/app-update-flag.ts` | 19 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/app-update.ts` | 210 | 0 | `fetch_releases_page` | 4 | — | 未核对/未迁移 | — |
| `src/services/omp/auto-retry.ts` | 980 | 0 | `probe_model_health` | 13 | `desktop-gpui/src/reliability.rs` `desktop-gpui/src/session_actor.rs` | 部分 | 重试策略、桌面接管（abort_retry 静音引擎文案）、重试/降级/空回合/自动切换文案与系统行、retry_in_flight 置位复位已迁移；maxTokensRepaired 自动修复与 maxTokens 配置写回未接；未影子验收 |
| `src/services/omp/auto-switch.ts` | 336 | 0 | — | 11 | `desktop-gpui/src/reliability.rs` | 部分 | 自动切换规则与日志已迁移到 reliability.rs；未影子验收 |
| `src/services/omp/branch-name.ts` | 83 | 0 | — | 14 | — | 未核对/未迁移 | — |
| `src/services/omp/browser-mcp-overlap.ts` | 90 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/config-capabilities.ts` | 16 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/config-dir-migration.ts` | 113 | 0 | `get_omp_config_dir_status` `migrate_omp_config_dir` | 5 | `omp-core/src/omp_config.rs` `desktop-gpui/src/settings/data_view.rs` | 部分 | GPUI 配置目录检测/迁移/跳过链接汇总/忽略标记已实现；未影子验收 |
| `src/services/omp/config-refresh.ts` | 24 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/context-events.ts` | 65 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/context-fill.ts` | 26 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/context-guard.ts` | 145 | 0 | — | 0 | `omp-core/src/context_guard.rs` `desktop-gpui/src/session_panels.rs` `desktop-gpui/src/workbench.rs` | 部分 | GPUI 上下文压缩/交接 RPC、越界守卫与 no-op 判定已实现；本轮未改该链路；未影子验收 |
| `src/services/omp/context-optimizer.ts` | 349 | 0 | — | 14 | — | 未核对/未迁移 | — |
| `src/services/omp/cron.ts` | 187 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/cross-session.ts` | 156 | 0 | `cross_session_sync_config` | 20 | `omp-core/src/cross_session.rs` `omp-core/src/cross_session_bridge.rs` `omp-core/src/ompdesktop_cross_session.js` `desktop-gpui/src/session_actor.rs` `desktop-gpui/src/workbench.rs` `desktop-gpui/src/app.rs` | 部分 | GPUI 跨项目 HTTP 桥、独占进程、started/awaiting-ui 事件与原会话点击复用已实现；未影子验收 |
| `src/services/omp/desktop-activity.ts` | 154 | 0 | `desktop_activity_show` | 4 | — | 降级登记 | 桌面活动服务：docs/23 §6 降级登记，后续专项；首轮不迁移 |
| `src/services/omp/desktop-sessions.ts` | 70 | 0 | `desktop_sessions_state` `enable_desktop_only` `mark_desktop_session` | 8 | — | 未核对/未迁移 | — |
| `src/services/omp/desktop-transfer.ts` | 110 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/dictation-model.ts` | 106 | 0 | `prepare_dictation_model` `read_omp_config` `restart_dictation_worker` `save_omp_config_entries` | 7 | — | 降级登记 | GPUI 使用系统语音识别（welcome_view.rs），不经 omp dictation worker 与本地 whisper 模型（docs/23 §6 系统听写按能力降级） |
| `src/services/omp/dictation.ts` | 80 | 0 | — | 0 | — | 降级登记 | 系统听写：docs/23 §6 降级登记；omp 侧 dictation 事件已订阅 |
| `src/services/omp/diff-comment.ts` | 38 | 0 | — | 0 | `omp-core/src/diff_comment.rs` `desktop-gpui/src/git_panel.rs` | 部分 | GPUI 行范围归一化、评审提示词构建与填入输入框已实现；未影子验收 |
| `src/services/omp/diff-lines.ts` | 119 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/done-notice.ts` | 55 | 0 | `last_quota` `play_done_sound` | 6 | — | 未核对/未迁移 | — |
| `src/services/omp/empty-turn.ts` | 106 | 0 | — | 4 | `desktop-gpui/src/reliability.rs` `desktop-gpui/src/session_actor.rs` | 部分 | EMPTY_TURN_RESUME_LIMIT=1、detect_empty_turn、emptyTurnResume/emptyTurnGaveUp 文案与空回合自动发送「继续」/超限提示已迁移；未影子验收 |
| `src/services/omp/error-explain.ts` | 94 | 0 | — | 3 | — | 未核对/未迁移 | — |
| `src/services/omp/evolution-engine.ts` | 73 | 0 | `evolution_auto_apply` `evolution_auto_scan` `evolution_auto_state` | 18 | — | 未核对/未迁移 | — |
| `src/services/omp/evolution.ts` | 302 | 0 | `list_context_files` | 15 | — | 未核对/未迁移 | — |
| `src/services/omp/expert-library.ts` | 792 | 0 | `save_subagent` `workflow_save_saved` | 13 | — | 未核对/未迁移 | — |
| `src/services/omp/expert-team.ts` | 192 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/fallback-chain.ts` | 131 | 0 | — | 11 | `desktop-gpui/src/reliability.rs` | 部分 | 降级链配置已迁移到 reliability.rs；未影子验收 |
| `src/services/omp/fast-mode.ts` | 88 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/file-highlight.ts` | 213 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/file-reference.ts` | 46 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/file-search.ts` | 35 | 0 | `search_project_files` | 23 | — | 未核对/未迁移 | — |
| `src/services/omp/file-tree.ts` | 144 | 0 | `list_project_dir` `read_project_file` `write_project_file` | 6 | — | 未核对/未迁移 | — |
| `src/services/omp/flow-compose.ts` | 323 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/flow-search.ts` | 66 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/frontmatter.ts` | 17 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/git-graph.ts` | 112 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/git-workspace.ts` | 157 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/image-src.ts` | 217 | 0 | `read_omp_blob` | 4 | — | 未核对/未迁移 | — |
| `src/services/omp/login-carrier.ts` | 132 | 0 | — | 14 | — | 未核对/未迁移 | — |
| `src/services/omp/manual-qa.ts` | 40 | 0 | — | 6 | — | 未核对/未迁移 | — |
| `src/services/omp/markdown.ts` | 643 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/max-tokens-repair.ts` | 110 | 0 | `read_models_config` `save_models_provider` | 2 | — | 未核对/未迁移 | — |
| `src/services/omp/mcp-pending.ts` | 34 | 0 | — | 0 | `desktop-gpui/src/mcp_pending.rs` `desktop-gpui/src/workbench.rs` | 降级登记 | 待应用表、MCP_PENDING_POLL_MS=1000、drain（关闭/退出丢弃、忙留到下一拍、空闲先清表）与 live_mcp_reload_supported 已实现并测试；因 omp-recommended.json 缺 liveMcpReloadMinVersion 且 omp-core 未暴露该键，默认走重启路径（workbench 1s 轮询空闲后 --resume 重启会话）；overlay 热重载、/mcp reload 与 enabledServers 临时解禁未接，见 docs/23 §6 |
| `src/services/omp/memory-pressure.ts` | 33 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/model-caps.ts` | 72 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/model-catalog.ts` | 124 | 0 | `list_omp_models` | 5 | — | 未核对/未迁移 | — |
| `src/services/omp/model-sync.ts` | 226 | 0 | `remote_models_pull` `remote_models_push` `remote_snapshot` | 8 | — | 降级登记 | GPUI 尚未接通远程访问 relay 模型同步（docs/23 §6 远程端同源 Web 不计入纯 GPUI 复刻） |
| `src/services/omp/npm-market.ts` | 309 | 0 | — | 3 | — | 未核对/未迁移 | — |
| `src/services/omp/omp-compat.ts` | 39 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/omp-version.ts` | 239 | 0 | — | 3 | — | 未核对/未迁移 | — |
| `src/services/omp/oneshot.ts` | 118 | 0 | — | 14 | — | 未核对/未迁移 | — |
| `src/services/omp/persona-display.ts` | 87 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/persona-market-engine.ts` | 105 | 0 | — | 13 | — | 未核对/未迁移 | — |
| `src/services/omp/persona-market.ts` | 517 | 0 | `save_subagent` `workflow_save_saved` | 13 | — | 未核对/未迁移 | — |
| `src/services/omp/pet-bridge.ts` | 122 | 0 | — | 5 | — | 不适用 | 桌宠功能废弃，GPUI 版本不迁移；保留台账登记 |
| `src/services/omp/pet-cache.ts` | 112 | 0 | — | 3 | — | 不适用 | 桌宠功能废弃，GPUI 版本不迁移；保留台账登记 |
| `src/services/omp/pet-frames.ts` | 102 | 0 | — | 0 | — | 不适用 | 桌宠功能废弃，GPUI 版本不迁移；保留台账登记 |
| `src/services/omp/petdex.ts` | 80 | 0 | — | 3 | — | 不适用 | 桌宠功能废弃，GPUI 版本不迁移；保留台账登记 |
| `src/services/omp/plan-annotations.ts` | 160 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/plan-store.ts` | 108 | 0 | `load_session_plan` `save_session_plan` | 5 | — | 未核对/未迁移 | — |
| `src/services/omp/plugin-markets.ts` | 51 | 0 | `plugin_marketplace_add` | 1 | — | 未核对/未迁移 | — |
| `src/services/omp/prompt-optimizer.ts` | 82 | 0 | — | 14 | — | 未核对/未迁移 | — |
| `src/services/omp/question-tree.ts` | 170 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/queue-auto-drain.ts` | 89 | 0 | — | 5 | — | 未核对/未迁移 | — |
| `src/services/omp/queue-consolidator.ts` | 108 | 0 | — | 14 | `desktop-gpui/src/queue_consolidation.rs` `desktop-gpui/src/workbench.rs` | 已迁移 | AI 整合：优先当前会话 btw 侧问（marker 记录定位、get_btw_history 200ms 轮询、btw_cancel 取消、120s 超时、忙则回退一次性只读会话 ask_cancellable_with，thinking minimal，allowed read/grep/glob）；60_000 字超限 TooLarge、revision stale、解析失败不动队列；toast Done/Timeout/TooLarge/Stale/Failed。btw 与 oneshot 旗标在本机 omp 19.8.0 上未实测（manualQa pending） |
| `src/services/omp/recommended-version.ts` | 186 | 0 | — | 3 | — | 未核对/未迁移 | — |
| `src/services/omp/reference-audit.ts` | 226 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/reference-repair.ts` | 239 | 0 | `list_capabilities` `read_omp_config` `save_omp_config` `set_subagent_model_override` | 20 | — | 未核对/未迁移 | — |
| `src/services/omp/remote-cmd-policy.ts` | 521 | 0 | — | 0 | — | 降级登记 | GPUI 尚未接通远程访问 relay（docs/23 §6 远程端同源 Web 不计入纯 GPUI 复刻） |
| `src/services/omp/remote-dev.ts` | 219 | 0 | `hermes_config_get` `hermes_config_save` `hermes_gateway_attach` `hermes_gateway_disconnect` `remote_file_read` `remote_file_write` `remote_git_diff` `remote_git_status` `remote_host_fingerprint` `remote_host_import_ssh_config` `remote_host_list` `remote_host_list_dirs` `remote_host_probe` `remote_host_remove` `remote_host_save` `remote_host_trust` `remote_path_resolve` `remote_search_files` `remote_sessions_list` | 22 | — | 未核对/未迁移 | — |
| `src/services/omp/remote-flag.ts` | 63 | 0 | `remote_snapshot` | 4 | — | 降级登记 | GPUI 尚未接通远程访问 relay（docs/23 §6 远程端同源 Web 不计入纯 GPUI 复刻） |
| `src/services/omp/remote-host.ts` | 355 | 0 | `remote_cmd_send` | 17 | — | 降级登记 | GPUI 尚未接通远程访问 relay（docs/23 §6 远程端同源 Web 不计入纯 GPUI 复刻）；remote_host.rs 仅 SSH 主机管理 |
| `src/services/omp/remote-index.ts` | 397 | 0 | `list_sessions` `remote_publish_index` `remote_snapshot` | 13 | — | 降级登记 | GPUI 尚未接通远程访问 relay（docs/23 §6 远程端同源 Web 不计入纯 GPUI 复刻） |
| `src/services/omp/remote-mirror.ts` | 167 | 0 | — | 16 | — | 降级登记 | GPUI 尚未接通远程访问 relay（docs/23 §6 远程端同源 Web 不计入纯 GPUI 复刻） |
| `src/services/omp/remote-projects.ts` | 80 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/remote-session.ts` | 184 | 0 | `list_sessions` | 11 | — | 降级登记 | GPUI 尚未接通远程访问 relay（docs/23 §6 远程端同源 Web 不计入纯 GPUI 复刻） |
| `src/services/omp/review-comments.ts` | 225 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/rpc-client.ts` | 2369 | 0 | `agent_send` `agent_start` `agent_stop` `set_approval_overlay` `set_session_agent_model_overrides` | 14 | — | 未核对/未迁移 | — |
| `src/services/omp/runtime-capabilities.ts` | 65 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/schedule-manager.ts` | 5 | 0 | — | 0 | `desktop-gpui/src/management.rs` | 部分 | 定时任务状态与调度计算已迁移到 management.rs；UI 未影子验收 |
| `src/services/omp/schedule-runner.ts` | 249 | 0 | — | 17 | — | 未核对/未迁移 | — |
| `src/services/omp/session-changes.ts` | 341 | 0 | — | 3 | `omp-core/src/session_changes.rs` | 部分 | 路径方言提取/根目录约束/变更聚合/子智能体合并已移植并接入输入栏胶囊与会话变更面板；未影子验收 |
| `src/services/omp/session-contract.ts` | 23 | 0 | — | 3 | — | 未核对/未迁移 | — |
| `src/services/omp/session-copy-names.ts` | 39 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/session-events.ts` | 146 | 0 | — | 0 | `desktop-gpui/src/session_actor.rs` `desktop-gpui/src/reliability.rs` | 部分 | set_event_filter 白名单补入 extension_error 并抽为 EVENT_FILTER（九类等待帧齐备，有测试）；引擎重试/压缩/降级/扩展错误/ttsr/配置警告/顾问笔记系统行与 todo_auto_clear 转发已接；advisor_catchup 由 core 状态维护；未影子验收 |
| `src/services/omp/session-exit-reason.ts` | 214 | 0 | — | 3 | `desktop-gpui/src/session_exit_reason.rs` `desktop-gpui/src/session_actor.rs` | 部分 | classify_omp_exit 六类、fallback_exit_detail(stderr,200)（跳过源码帧/hook 信息行）、pick_session_fallback（model/session-model/resume 各一次）、安装与运行时引导每生命周期一次、exit_text 文案已实现并测试；actor 退出分支接入分类与引导提示，会话列表按回退结果重开未接；未影子验收 |
| `src/services/omp/session-lean.ts` | 43 | 0 | — | 4 | — | 未核对/未迁移 | — |
| `src/services/omp/session-mcp-overrides.ts` | 136 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/session-memories.ts` | 479 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/session-namer.ts` | 86 | 0 | — | 14 | — | 未核对/未迁移 | — |
| `src/services/omp/session-recovery.ts` | 238 | 0 | — | 3 | `desktop-gpui/src/reliability.rs` | 部分 | 恢复阶段常量（FIRST_RESPONSE_TIMEOUT_MS=180000 / TURN_STALL_TIMEOUT_MS=900000 / RECOVERY_ABORT_TIMEOUT_MS=10000 / RECOVERY_CHECK_INTERVAL_MS=15000 / MAX_RECOVERY_ATTEMPTS=2）与提示文案已备；Transcript::set_recovery_phase 可用；resumeMissing 文案在 session_exit_reason.rs；自动超时中止与 abortAndRestoreQueue 恢复循环未接 actor；未影子验收 |
| `src/services/omp/session-registry.ts` | 1247 | 0 | — | 5 | — | 未核对/未迁移 | — |
| `src/services/omp/session-run-log.ts` | 580 | 0 | `get_session_tail_state` | 4 | — | 未核对/未迁移 | — |
| `src/services/omp/session-start-args.ts` | 177 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/session-sync.ts` | 351 | 0 | `git_remote_url` `list_sessions` `remote_session_list` `remote_session_pull` `remote_session_push` `remote_snapshot` `session_lease_probe` | 17 | — | 未核对/未迁移 | — |
| `src/services/omp/settings-search.ts` | 27 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/sidebar-labels.ts` | 46 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/sidebar-order.ts` | 169 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/skill-commands.ts` | 56 | 0 | `list_capabilities` | 1 | — | 未核对/未迁移 | — |
| `src/services/omp/status-semantics.ts` | 130 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/telemetry-errors.ts` | 430 | 0 | `telemetry_health_note` `telemetry_record_error` | 3 | `omp-core/src/telemetry_v2.rs` `omp-core/src/telemetry.rs` | 部分 | 错误分类映射为封闭枚举与指纹，不上报原始错误文本；未影子验收 |
| `src/services/omp/terminal-font.ts` | 101 | 0 | `read_windows_terminal_font` | 1 | — | 未核对/未迁移 | — |
| `src/services/omp/thinking-levels.ts` | 308 | 0 | — | 4 | — | 未核对/未迁移 | — |
| `src/services/omp/tool-category.ts` | 35 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/transcript-collapse.ts` | 62 | 0 | — | 0 | `desktop-gpui/src/transcript_store.rs` | 已迁移 | CollapseState{expanded,user_toggled} / MessageCollapse{thinking_open,markdown,tools} 按会话 HashMap，MAX_COLLAPSE_SESSIONS=20 FIFO，discard_session；测试覆盖 |
| `src/services/omp/transcript-viewport.ts` | 74 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/transcript.ts` | 4598 | 0 | — | 3 | `omp-core/src/session_transcript.rs` `desktop-gpui/src/transcript_store.rs` | 部分 | 第六轮 core-frames（docs/19 §5.8.1）：帧归并补齐工具时间 started_at/ended_at/last_activity_at、终态四档（success 布尔 > isError > status 文本 > unknown）与打断 message_end 收口（正常 message_end 不动工具状态，对齐 Tauri）、truncation（parse_tool_truncation）/browser_details/file_output、background_job 与 background_jobs、native_queue（queuedMessages 对象才置 Some）、retry_deadline、advisor_catchup、last_extension_error、recovery_phase/retry_in_flight/history_* setter、push_system_line、八类仅记录新帧分支、clampToolText（头 192K + 尾 32K，上限 256K）；界面呈现由 transcript-ui / session-stats / composer-queue / reliability-notice 接线，未做影子比对 |
| `src/services/omp/turn-stats.ts` | 279 | 0 | — | 0 | `omp-core/src/turn_stats.rs` | 部分 | 第六轮 core-frames：TurnSummary 新增 background_jobs，会话内全部后台任务数只挂最后一轮（对齐 turn-stats.ts computeTurnSummaries）；统计界面展示由 session-stats 接线，未做影子比对 |
| `src/services/omp/usage-refresh.ts` | 15 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/view-diagnostics.ts` | 30 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/workflow-center.ts` | 18 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/workflow-compile.ts` | 193 | 0 | — | 0 | `omp-core/src/workflow_dag.rs` `desktop-gpui/src/flow_panel.rs` | 部分 | GPUI DAG→动态工作流脚本编译（分层并行/模板参数/降级警告）、编译预览与待执行脚本运行已实现；未影子验收 |
| `src/services/omp/workflow-compose.ts` | 27 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/workflow-definition.ts` | 172 | 0 | — | 0 | `omp-core/src/workflow_dag.rs` `desktop-gpui/src/flow_panel.rs` | 部分 | GPUI 结构化诊断（ID/依赖/环/schema/maxRepairs）与拓扑/最大并行分析已实现；未影子验收 |
| `src/services/omp/workflow-graph.ts` | 112 | 0 | — | 0 | `omp-core/src/workflow_dag.rs` `desktop-gpui/src/flow_panel.rs` | 部分 | GPUI 依赖分层布局与节点/边模型已实现；未影子验收 |
| `src/services/omp/workspace-aliases.ts` | 85 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/services/omp/worktree-owners.ts` | 221 | 0 | `git_worktree_list` | 1 | — | 未核对/未迁移 | — |
| `src/config/appearanceThemes.ts` | 242 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/appLinks.ts` | 10 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/compactTiers.ts` | 244 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/index.ts` | 15 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/nprogress.ts` | 13 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/ompCommands.ts` | 100 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/ompInstall.ts` | 178 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/ompMarketplaces.ts` | 70 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/ompOpen.ts` | 18 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/ompPlugins.ts` | 40 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/ompPrompts.ts` | 647 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/ompProviders.ts` | 962 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/ompSettings.ts` | 365 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/ompSubcommands.ts` | 111 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/proseThemes.ts` | 184 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/shortcuts.ts` | 273 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/skillCatalog.ts` | 298 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/config/terminalThemes.ts` | 250 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/helper/persist.ts` | 11 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/index.ts` | 8 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/interface/index.ts` | 128 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/modules/app-update.ts` | 225 | 0 | `download_app_update` `install_app_update` | 6 | — | 未核对/未迁移 | — |
| `src/stores/modules/auth.ts` | 128 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/modules/global.ts` | 144 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/modules/keepAlive.ts` | 21 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/modules/omp-autoswitch.ts` | 101 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/modules/omp-flow-library.ts` | 285 | 0 | `list_capabilities` `workflow_list_saved` | 5 | `omp-core/src/flow_library.rs` `desktop-gpui/src/flow_panel.rs` | 部分 | GPUI 流程库读写/列表/保存/删除/导出已实现；未影子验收 |
| `src/stores/modules/omp-personas.ts` | 414 | 0 | — | 11 | — | 未核对/未迁移 | — |
| `src/stores/modules/omp-projects.ts` | 853 | 0 | `delete_sessions` `list_sessions` | 11 | — | 未核对/未迁移 | — |
| `src/stores/modules/omp-prompts.ts` | 367 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/modules/omp-queue.ts` | 348 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/stores/modules/omp-schedules.ts` | 152 | 0 | — | 3 | — | 未核对/未迁移 | — |
| `src/stores/modules/omp-session-flags.ts` | 97 | 0 | `session_lean_list` `session_lean_set` | 5 | — | 未核对/未迁移 | — |
| `src/stores/modules/omp-session-sync.ts` | 128 | 0 | — | 0 | `omp-core/src/session_sync.rs` `desktop-gpui/src/settings/workspace_view.rs` | 部分 | GPUI 远程访问配置读写 remote.json 已实现；relay/同步服务未接通，未影子验收 |
| `src/stores/modules/omp-settings.ts` | 819 | 0 | `read_models_config` | 4 | `desktop-gpui/src/settings/store.rs` `omp-core/src/omp_config.rs` | 部分 | GPUI 设置持久化与 config.yml 读写已实现；未影子验收 |
| `src/stores/modules/omp-tasks.ts` | 244 | 0 | `list_sessions` | 11 | — | 未核对/未迁移 | — |
| `src/stores/modules/omp-terminal.ts` | 166 | 0 | — | 0 | `desktop-gpui/src/settings/store.rs` `desktop-gpui/src/terminal_dock.rs` | 部分 | GPUI 终端偏好持久化并应用于终端坞；未影子验收 |
| `src/stores/modules/quota.ts` | 477 | 0 | `broadcast_quota` `quota_login_profile` `quota_query_test` `quota_sources_get` `quota_sources_set` | 16 | `omp-core/src/quota/mod.rs` `desktop-gpui/src/settings/data_view.rs` | 部分 | GPUI 配额源存储与试查询已实现（不发起网络请求）；未影子验收 |
| `src/stores/modules/tabs.ts` | 44 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/lib/useObjectUrl.ts` | 34 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useAccountLogin.ts` | 129 | 0 | `account_token_status` `open_login_capture` `quota_login_profile` | 6 | `desktop-gpui/src/settings/models_view.rs` | 部分 | GPUI 模型供应商登录/登出/登录捕获已实现；未影子验收 |
| `src/composables/useAppPerf.ts` | 187 | 0 | `app_perf_snapshot` `omp_daemon_units` | 2 | — | 未核对/未迁移 | — |
| `src/composables/useAsyncState.ts` | 58 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useAutoCompact.ts` | 154 | 0 | — | 5 | `omp-core/src/auto_compact.rs` `desktop-gpui/src/workbench.rs` `desktop-gpui/src/live_sessions.rs` | 部分 | GPUI 30 秒自动压缩/空闲退出/存活上限驱逐已实现；未影子验收 |
| `src/composables/useBusinessTypeLabel.ts` | 31 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useCompactThresholds.ts` | 203 | 0 | `list_omp_config_entries` `save_omp_config_entries` | 2 | `desktop-gpui/src/settings/models_view.rs` `omp-core/src/omp_config.rs` | 部分 | GPUI 压缩阈值面板已实现（读写 config.yml compaction.modelThresholds）；未影子验收 |
| `src/composables/useDateShortcuts.ts` | 74 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useFontSizeShortcuts.ts` | 72 | 0 | — | 4 | — | 未核对/未迁移 | — |
| `src/composables/useImageSrcs.ts` | 118 | 0 | — | 4 | — | 未核对/未迁移 | — |
| `src/composables/useLocale.ts` | 32 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useMcpDefaultSet.ts` | 197 | 0 | `list_capabilities` `list_omp_config_entries` | 6 | — | 未核对/未迁移 | — |
| `src/composables/useMinimaxOauth.ts` | 166 | 0 | `minimax_code_auth_status` `minimax_code_login_poll` `minimax_code_login_start` `open_url` | 4 | — | 未核对/未迁移 | — |
| `src/composables/useNow.ts` | 73 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useOmpAutoUpdate.ts` | 109 | 0 | `read_omp_config` `save_omp_config` | 6 | — | 未核对/未迁移 | — |
| `src/composables/useOmpHealth.ts` | 440 | 0 | `check_omp_install` `get_omp_info` `install_omp` `update_omp` | 7 | — | 未核对/未迁移 | — |
| `src/composables/usePageRefresh.ts` | 16 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/usePagination.ts` | 37 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/usePermission.ts` | 21 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/usePluginUpdates.ts` | 346 | 0 | `list_plugin_marketplaces` `list_plugins` `plugin_marketplace_update` `plugin_upgrade` `skill_security_scan_plugin` `skill_security_state` | 11 | — | 未核对/未迁移 | — |
| `src/composables/usePointerFocusGuard.ts` | 37 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useShortcuts.ts` | 190 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useSticky.ts` | 52 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useTableDrag.ts` | 56 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useTableQuery.ts` | 114 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useTelemetry.ts` | 75 | 0 | `telemetry_acknowledge` `telemetry_get` `telemetry_set` | 6 | — | 未核对/未迁移 | — |
| `src/composables/useTerminalAppearance.ts` | 69 | 0 | — | 4 | — | 未核对/未迁移 | — |
| `src/composables/useViewActive.ts` | 18 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/composables/useWindowVisible.ts` | 55 | 0 | — | 3 | — | 未核对/未迁移 | — |
| `src/composables/useWorkspaceScopedRefresh.ts` | 50 | 0 | — | 4 | — | 未核对/未迁移 | — |
| `src/composables/useZaiOauth.ts` | 131 | 0 | `open_url` `zai_oauth_poll` `zai_oauth_start` | 3 | — | 未核对/未迁移 | — |

## 2.8 壳层与移动端（顶栏 / 标签栏 / 页脚 / 错误页 / 移动端远程页）

| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |
| --- | ---: | ---: | --- | ---: | --- | --- | --- |
| `src/App.vue` | 442 | 0 | — | 4 | — | 不适用 | Vue 应用入口/根组件；GPUI 由 desktop-gpui/src/main.rs 与 app.rs 承接 |
| `src/main.ts` | 144 | 0 | — | 4 | — | 不适用 | Vue 前端启动入口（挂载/路由/全局插件）；GPUI 由 desktop-gpui/src/main.rs 承接 |
| `src/components/AppControlDialog.vue` | 250 | 4 | `app_control_ui_cancel` `app_control_ui_resolve` | 23 | `desktop-gpui/src/app_control_dialog.rs` `desktop-gpui/src/control.rs` `desktop-gpui/src/main.rs` `omp-core/src/control.rs` `omp-core/src/control_http.rs` `omp-core/src/control_store.rs` `omp-core/src/app_control.rs` | 部分 | 统一应用控制接口：127.0.0.1 HTTP + 隐藏 control 子命令、确认弹窗二次鉴权与超时、作业/批量回滚/回收站；契约见 docs/25-app-control-contract.md；未影子验收 |
| `src/components/WindowControls/index.vue` | 174 | 3 | — | 3 | — | 未核对/未迁移 | — |
| `src/components/ErrorMessage/403.vue` | 27 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/components/ErrorMessage/404.vue` | 27 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/components/ErrorMessage/500.vue` | 27 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/AppShell.vue` | 385 | 5 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/AppMain/page-refresh.ts` | 23 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/Footer/index.vue` | 36 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/Sidebar/index.vue` | 148 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/Sidebar/SubMenu.vue` | 100 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TabsBar/index.vue` | 353 | 12 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TabsBar/components/TabsActions.vue` | 98 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TopBar/index.vue` | 100 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TopBar/components/Breadcrumb.vue` | 85 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TopBar/components/CollapseToggle.vue` | 43 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TopBar/components/Fullscreen.vue` | 43 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TopBar/components/LocaleToggle.vue` | 50 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TopBar/components/SearchMenu.vue` | 213 | 4 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TopBar/components/SettingsDrawer.vue` | 220 | 15 | — | 0 | `desktop-gpui/src/dialogs.rs` `desktop-gpui/src/settings/view.rs` | 部分 | 设置入口由 DialogKind::Settings 承接；抽屉形态未核对 |
| `src/layouts/components/TopBar/components/ThemeToggle.vue` | 28 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/components/TopBar/components/UserMenu.vue` | 111 | 1 | — | 0 | — | 未核对/未迁移 | — |
| `src/layouts/hooks/useResponsive.ts` | 46 | 0 | — | 0 | — | 未核对/未迁移 | — |
| `src/mobile/App.vue` | 253 | 3 | — | 11 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |
| `src/mobile/cmd-bridge.ts` | 419 | 0 | — | 0 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |
| `src/mobile/link-fragment.ts` | 73 | 0 | — | 0 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |
| `src/mobile/main.ts` | 162 | 0 | — | 11 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |
| `src/mobile/remote-crypto.ts` | 99 | 0 | — | 0 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |
| `src/mobile/store.ts` | 946 | 0 | — | 11 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |
| `src/mobile/tab-run-states.ts` | 25 | 0 | — | 0 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |
| `src/mobile/transport.ts` | 744 | 0 | — | 0 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |
| `src/mobile/views/CodeView.vue` | 168 | 3 | — | 11 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |
| `src/mobile/views/VersionMismatchView.vue` | 76 | 0 | — | 11 | — | 降级登记 | 移动端远程页（同源 Web）：docs/23 §6 降级登记，不计入纯 GPUI 复刻 |

## 3. 主题文件交互点全量清单

> 每个文件只列一次（按路径排序）；行号指向 `src/` 下文件。

<details>
<summary><code>src/App.vue</code> · 0 个交互点 · 0 个 v-model · 13 个函数 · 主题 shell</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：4
- 引用文案键数：5

</details>

<details>
<summary><code>src/components/AppControlDialog.vue</code> · 4 个交互点 · 1 个 v-model · 5 个函数 · 主题 shell</summary>

- L169 `update:model-value` <MyDialog> 输入 API Key（omp.appControlSecretTitle） → `(open: boolean) => !open && decline()`
- L190 `keydown` <MyInput> 请输入 API Key（omp.appControlSecretPlaceholder） → `approve`
- L201 `click` <MyButton> 取消（common.cancel） → `decline`
- L202 `click` <MyButton> 保存密钥（omp.appControlSaveSecret） → `approve`
- L190 `v-model` <MyInput> → `secret`
- 直接命令：`app_control_ui_cancel` `app_control_ui_resolve`
- 可达命令数：23
- 引用文案键数：9

</details>

<details>
<summary><code>src/components/AppFeedbackDialog/index.vue</code> · 10 个交互点 · 0 个 v-model · 10 个函数 · 主题 home/sidebar</summary>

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
<summary><code>src/components/AppImageViewer.vue</code> · 16 个交互点 · 0 个 v-model · 20 个函数 · 主题 home/session</summary>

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
<summary><code>src/components/AppUpdateNotice/index.vue</code> · 14 个交互点 · 0 个 v-model · 1 个函数 · 主题 home</summary>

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
<summary><code>src/components/ErrorMessage/403.vue</code> · 1 个交互点 · 0 个 v-model · 0 个函数 · 主题 shell</summary>

- L12 `click` <MyButton> 返回首页 → `router.push(HOME_URL)`
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/components/ErrorMessage/404.vue</code> · 1 个交互点 · 0 个 v-model · 0 个函数 · 主题 shell</summary>

- L12 `click` <MyButton> 返回首页 → `router.push(HOME_URL)`
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/components/ErrorMessage/500.vue</code> · 1 个交互点 · 0 个 v-model · 0 个函数 · 主题 shell</summary>

- L12 `click` <MyButton> 返回首页 → `router.push(HOME_URL)`
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/components/OmpInstallGuideDialog/index.vue</code> · 5 个交互点 · 0 个 v-model · 4 个函数 · 主题 home</summary>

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
<summary><code>src/components/OmpInstallNotice/index.vue</code> · 3 个交互点 · 0 个 v-model · 3 个函数 · 主题 home</summary>

- L70 `click` <MyButton> 重新安装（omp.installNoticeRetry） → `retry`
- L82 `click` <MyButton> 立即重启（omp.installNoticeRestart） → `restartNow`
- L85 `click` <MyButton> 稍后再说（omp.installNoticeLater） → `later`
- 直接命令：`app_restart`
- 可达命令数：8
- 引用文案键数：8

</details>

<details>
<summary><code>src/components/RemoteAccessDialog/index.vue</code> · 20 个交互点 · 4 个 v-model · 15 个函数 · 主题 home/sidebar</summary>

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
- L359 `v-model` <el-input> → `relayUrl`
- L378 `v-model` <el-input> → `secretDraft`
- L398 `v-model` <el-input> → `enrollIdDraft`
- L447 `v-model` <el-input> → `customCode`
- 直接命令：`app_log_tail` `remote_set_code` `remote_set_enabled` `remote_snapshot` `remote_update_config`
- 可达命令数：10
- 引用文案键数：50

</details>

<details>
<summary><code>src/components/TelemetryConsentDialog.vue</code> · 2 个交互点 · 0 个 v-model · 1 个函数 · 主题 home</summary>

- L30 `update:model-value` <MyDialog> 匿名使用统计说明（omp.telemetryConsentTitle） → `() => undefined`
- L57 `click` <MyButton> 同意并继续（omp.telemetryAgree） → `agree`
- 可达命令数：6
- 引用文案键数：10

</details>

<details>
<summary><code>src/components/WindowControls/index.vue</code> · 3 个交互点 · 0 个 v-model · 4 个函数 · 主题 shell</summary>

- L121 `minimize` <MyWindowControls> （无文案） → `onMinimize`
- L121 `toggle-maximize` <MyWindowControls> （无文案） → `onToggleMaximize`
- L121 `close` <MyWindowControls> （无文案） → `onClose`
- 可达命令数：3
- 引用文案键数：4

</details>

<details>
<summary><code>src/components/runtime/MainWindowRuntime.vue</code> · 0 个交互点 · 1 个 v-model · 14 个函数 · 主题 home</summary>

- 模板无交互点（纯展示组件）
- L470 `v-model` <OmpInstallGuideDialog> → `guideOpen`
- 直接命令：`pick_directory`
- 可达命令数：43
- 引用文案键数：20

</details>

<details>
<summary><code>src/components/workbench/SearchPalette.vue</code> · 3 个交互点 · 0 个 v-model · 3 个函数 · 主题 home</summary>

- L202 `update:model-value` <MyCommandPalette> 搜索操作、任务、历史问题或文件（omp.palettePlaceholder） → `emit('update:open', $event)`
- L202 `update:scope` <MyCommandPalette> 搜索操作、任务、历史问题或文件（omp.palettePlaceholder） → `scope = $event`
- L202 `select` <MyCommandPalette> 搜索操作、任务、历史问题或文件（omp.palettePlaceholder） → `onSelect`
- 直接命令：`list_session_prompts` `pick_directory`
- 可达命令数：13
- 引用文案键数：12

</details>

<details>
<summary><code>src/composables/lib/useObjectUrl.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`useObjectUrl` `revoke`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useAccountLogin.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`formatStamp` `useAccountLogin` `reset` `refresh` `start` `next`
- 直接命令：`account_token_status` `open_login_capture` `quota_login_profile`
- 可达命令数：6
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useAppPerf.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`poll` `pollDaemonUnits` `stopTimer` `useAppPerf`
- 直接命令：`app_perf_snapshot` `omp_daemon_units`
- 可达命令数：2
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useAsyncState.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`isAbortError` `cancel` `execute` `retry`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useAutoCompact.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 services</summary>

- 导出/顶层函数：`effectiveSessionIdleExitMinutes` `evaluateAutoCompactOnce` `startAutoCompact` `stopAutoCompact` `resetAutoCompactForTest`
- 直接命令：—
- 可达命令数：5
- 引用文案键数：1

</details>

<details>
<summary><code>src/composables/useBusinessTypeLabel.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`useBusinessTypeLabel` `typeLabel` `defaultTypeLabel`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useCompactThresholds.ts</code> · 0 个交互点 · 0 个 v-model · 9 个函数 · 主题 services</summary>

- 导出/顶层函数：`readCompactThresholds` `parseThresholdRecords` `serializeThresholdRecords` `saveCompactThresholds` `readCompactIdleState` `saveCompactIdleState` `resolveCompactTiers` `ensureThresholdsForModels` `dropThresholdsForProvider`
- 直接命令：`list_omp_config_entries` `save_omp_config_entries`
- 可达命令数：2
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useDateShortcuts.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`dayRange` `monthRange` `useDateShortcuts`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：8

</details>

<details>
<summary><code>src/composables/useFontSizeShortcuts.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`useFontSizeShortcuts` `step` `reset`
- 直接命令：—
- 可达命令数：4
- 引用文案键数：2

</details>

<details>
<summary><code>src/composables/useImageSrcs.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`useImageSrcs` `ensureVisibleBlobs` `openImagePreview`
- 直接命令：—
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useLocale.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`useLocale` `changeLocale`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useMcpDefaultSet.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`invalidateMcpDefaultSetCache` `useMcpDefaultSet` `load` `loadBrowserAvailability` `globallyEnabledFor` `defaultSetFor`
- 直接命令：`list_capabilities` `list_omp_config_entries`
- 可达命令数：6
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useMinimaxOauth.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`useMinimaxOauth` `stop` `clearPrompt` `refresh` `tick` `start`
- 直接命令：`minimax_code_auth_status` `minimax_code_login_poll` `minimax_code_login_start` `open_url`
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useNow.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 services</summary>

- 导出/顶层函数：`useNow` `stop` `cancelHold` `start` `scheduleStop`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useOmpAutoUpdate.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`shouldAutoInstallOmp` `useOmpAutoUpdate` `load` `set`
- 直接命令：`read_omp_config` `save_omp_config`
- 可达命令数：6
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useOmpHealth.ts</code> · 0 个交互点 · 0 个 v-model · 14 个函数 · 主题 services</summary>

- 导出/顶层函数：`translate` `sanitizeVersion` `isConfirmedMissing` `check` `firstLine` `update` `dismissNotice` `openGuide` `closeGuide` `dismissInstallNotice` `ensureNotified` `install` `useOmpHealth` `trimmed`
- 直接命令：`check_omp_install` `get_omp_info` `install_omp` `update_omp`
- 可达命令数：7
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/usePageRefresh.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`usePageRefresh`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/usePagination.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`usePagination` `onPaginationChange` `search`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/usePermission.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`usePermission` `hasPermission`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/usePluginUpdates.ts</code> · 0 个交互点 · 0 个 v-model · 15 个函数 · 主题 services</summary>

- 导出/顶层函数：`canCheckUpdates` `ignoreSignature` `checkMarketUpdates` `checkNpmUpdates` `checkPluginUpdates` `reasonOf` `upgradeAll` `rescanUpgraded` `refreshMarketplaces` `seedDefaultMarketplaces` `ensureNotified` `ignoreCurrentVersions` `usePluginUpdates` `translate` `note`
- 直接命令：`list_plugin_marketplaces` `list_plugins` `plugin_marketplace_update` `plugin_upgrade` `skill_security_scan_plugin` `skill_security_state`
- 可达命令数：11
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/usePointerFocusGuard.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`installPointerFocusGuard` `onPointerDown`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useShortcuts.ts</code> · 0 个交互点 · 0 个 v-model · 12 个函数 · 主题 services</summary>

- 导出/顶层函数：`registerShortcutHandler` `onKeydown` `installShortcuts` `uninstallShortcuts` `syncShortcutBindings` `useShortcutSettings` `stopRecording` `setBinding` `onCaptureKeydown` `resetBinding` `resetAllBindings` `startRecording`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：3

</details>

<details>
<summary><code>src/composables/useSticky.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`useSticky` `cancel`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useTableDrag.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`useTableDrag` `init`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useTableQuery.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`isAbortError` `cancel` `fetchData` `onPaginationChange` `search` `resetFields`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useTelemetry.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`messageOf` `normalize` `load` `persist` `set` `acknowledge` `useTelemetry`
- 直接命令：`telemetry_acknowledge` `telemetry_get` `telemetry_set`
- 可达命令数：6
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useTerminalAppearance.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`clampTerminalFontSize` `terminalAppearanceOptions` `watchTerminalAppearance`
- 直接命令：—
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useViewActive.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`useViewActive`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useWindowVisible.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 services</summary>

- 导出/顶层函数：`useWindowVisible` `installWindowVisibility` `apply` `ensureInstalled` `next`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useWorkspaceScopedRefresh.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`useWorkspaceScopedRefresh` `run`
- 直接命令：—
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/composables/useZaiOauth.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`useZaiOauth` `stop` `tick` `start`
- 直接命令：`open_url` `zai_oauth_poll` `zai_oauth_start`
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/appLinks.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/appearanceThemes.ts</code> · 0 个交互点 · 0 个 v-model · 11 个函数 · 主题 services</summary>

- 导出/顶层函数：`clampNumber` `normalizeAppearanceValues` `readAppearanceValues` `applyAppearanceValues` `appearanceValuesEqual` `appearanceThemesBytes` `appearanceThemesWithinBudget` `newAppearanceThemeId` `validAppearanceThemeName` `appearanceThemeNameTaken` `source`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/compactTiers.ts</code> · 0 个交互点 · 0 个 v-model · 12 个函数 · 主题 services</summary>

- 导出/顶层函数：`engineDefaultPercent` `pickTierPercent` `thresholdKey` `buildThresholds` `syncThresholdsWithTiers` `wildcardKeyFor` `resolveModelThreshold` `parseThresholdPercent` `formatThresholdTokens` `formatThresholdPercent` `sortTiersDesc` `validateTiers`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/index.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/nprogress.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/ompCommands.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`commandSourceRank` `isKnownCommandSource`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/ompInstall.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`bunUpgradeCommandOf` `normalizePlatform` `guideSupports` `guidesForPlatform` `installCommandOf` `resolveGuide`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/ompMarketplaces.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/ompOpen.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/ompPlugins.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/ompPrompts.ts</code> · 0 个交互点 · 0 个 v-model · 17 个函数 · 主题 services</summary>

- 导出/顶层函数：`shouldAutoAnswerAsk` `autoAskAnswers` `autoFormData` `formChoiceValue` `unitVisualRows` `isHeavyFormUnit` `paginateFormSections` `normalizeChatMode` `pendingModeDirectiveKeys` `modeDirectiveKeysFor` `isPlanApprovalText` `directiveMarkerOf` `stripModeDirective` `stripSkillExpansion` `bilingual` `quickPromptsFor` `flush`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/ompProviders.ts</code> · 0 个交互点 · 0 个 v-model · 31 个函数 · 主题 services</summary>

- 导出/顶层函数：`isChatModelApi` `clampOutputTokens` `outputTokensOutOfRange` `presetModelToCustom` `presetToProvider` `mergePresetModels` `mergeModelIds` `filterDisabledSelectors` `selectorProvider` `isSelectorProviderDisabled` `matchesKnownSelector` `selectorState` `isProviderUsable` `liveProviderIds` `normalizedPath` `isZcodePlanChannel` `zhipuChannelOf` `supportsZcodeParity` `zhipuOfficialOrigin` `isMinimaxCodeProxyUrl` `minimaxChannelOf` `supportsMinimaxChannel` `minimaxCodeProxyBaseUrl` `applyMinimaxChannel` `canonicalizeMinimaxForSave` `isProxyPlanBaseUrl` `planProxyBaseUrl` `canonicalizePlanForSave` `channelBaseUrl` `applyChannelFields` `applyZcodeChannel`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/ompSettings.ts</code> · 0 个交互点 · 0 个 v-model · 11 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalizeSubagentModelPolicy` `resolveSubagentModelOverrides` `normalizeOutputLanguage` `outputLanguageAppendPrompt` `askToolAppendPrompt` `challengeGateAppendPrompt` `verificationLoopAppendPrompt` `communicationAppendPrompt` `richBlocksAppendPrompt` `personaAppendPrompt` `sessionInjectSoftLimit`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/ompSubcommands.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`hasSubcommands`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/proseThemes.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`proseThemeById` `proseThemesFor` `splitLegacyProseTheme` `newCustomProseThemeId` `proseThemeWithCustom` `toProseTheme` `allProseThemes`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/shortcuts.ts</code> · 0 个交互点 · 0 个 v-model · 14 个函数 · 主题 services</summary>

- 导出/顶层函数：`isMacPlatform` `normalizeKey` `displayKey` `parseBinding` `isValidBinding` `bindingSignature` `matchBinding` `bindingFromEvent` `formatBinding` `effectiveBinding` `isBindingCustom` `findBindingConflict` `isEditableTarget` `isTerminalTarget`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/skillCatalog.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`mp` `stackTagsOf` `mergeCatalogEntries` `matchCatalog`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/config/terminalThemes.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`resolveRgba` `rgbaOf` `parseColorViaDom` `withAlpha` `resolveTerminalTheme` `read`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/layouts/AppShell.vue</code> · 5 个交互点 · 0 个 v-model · 8 个函数 · 主题 shell</summary>

- L132 `click` <button> 退出内容最大化（settings.exitMaximize） → `exitMaximize`
- L147 `click` <div> （无文案） → `closeMobileDrawer`
- L151 `keydown` <aside> 打开菜单（nav.openMenu） → `trapDrawerFocus`
- L170 `navigate` <Sidebar> （无文案） → `closeMobileDrawer`
- L171 `mousedown` <div> 拖拽调整侧栏宽度（omp.sidebarResize） → `startSidebarResize`
- 可达命令数：0
- 引用文案键数：3

</details>

<details>
<summary><code>src/layouts/WorkbenchSidebar.vue</code> · 81 个交互点 · 10 个 v-model · 86 个函数 · 主题 sidebar</summary>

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
- L2835 `v-model` <AboutDialog> → `aboutOpen`
- L2836 `v-model` <AppFeedbackDialog> → `feedbackOpen`
- L2837 `v-model` <RemoteAccessDialog> → `remoteAccessOpen`
- L2839 `v-model` <MyDialog> → `projectDialog.visible`
- L2866 `v-model` <MyInput> → `projectDialog.name`
- L2876 `v-model` <ExpertTeamPicker> → `projectDialog.expertAgentNames`
- L2934 `v-model` <MyInput> → `projectTagsQuery`
- L2964 `v-model` <RecycleBinDialog> → `recycleVisible`
- L2969 `v-model` <FlowLibraryDialog> → `flowLibraryOpen`
- L2975 `v-model` <ScheduleManagerDialog> → `schedulesOpen`
- 直接命令：`copy_session` `open_in_app` `pick_directory`
- 可达命令数：31
- 引用文案键数：156

</details>

<details>
<summary><code>src/layouts/components/AppMain/index.vue</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 home</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/layouts/components/AppMain/page-refresh.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 shell</summary>

- 导出/顶层函数：`remountCurrentPage`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/layouts/components/AppPerfPanel.vue</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 sidebar</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：11

</details>

<details>
<summary><code>src/layouts/components/Footer/index.vue</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 shell</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：1

</details>

<details>
<summary><code>src/layouts/components/Sidebar/SubMenu.vue</code> · 1 个交互点 · 0 个 v-model · 2 个函数 · 主题 shell</summary>

- L46 `click` <el-menu-item> （无文案） → `handleClick(item)`
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/layouts/components/Sidebar/index.vue</code> · 1 个交互点 · 0 个 v-model · 1 个函数 · 主题 shell</summary>

- L46 `select` <el-menu> （无文案） → `onMenuSelect`
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/layouts/components/SidebarLabelSubmenu.vue</code> · 1 个交互点 · 0 个 v-model · 2 个函数 · 主题 sidebar</summary>

- L74 `command` <MyDropdown> （无文案） → `(item: MyDropdownItem) => emit('command', item)`
- 可达命令数：0
- 引用文案键数：1

</details>

<details>
<summary><code>src/layouts/components/SidebarSessionRow.vue</code> · 6 个交互点 · 0 个 v-model · 0 个函数 · 主题 sidebar</summary>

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
<summary><code>src/layouts/components/TabsBar/components/TabsActions.vue</code> · 1 个交互点 · 0 个 v-model · 6 个函数 · 主题 shell</summary>

- L70 `command` <MyDropdown> （无文案） → `handleCommand`
- 可达命令数：0
- 引用文案键数：5

</details>

<details>
<summary><code>src/layouts/components/TabsBar/index.vue</code> · 12 个交互点 · 0 个 v-model · 14 个函数 · 主题 shell</summary>

- L176 `click` <div> （无文案） → `handleClick(item.path)`
- L176 `keydown` <div> （无文案） → `handleClick(item.path)`
- L176 `keydown` <div> （无文案） → `handleClick(item.path)`
- L176 `keydown` <div> （无文案） → `onTabKeydown(index, $event)`
- L176 `contextmenu` <div> （无文案） → `openCtxMenu(item.path, $event)`
- L191 `click` <button> 关闭 {title}（tabs.closeSuffix） → `handleClose(item.path, $event)`
- L207 `contextmenu` <div> 标签操作（tabs.actions） → `（空）`
- L215 `click` <button> 刷新当前（tabs.refresh） → `onCtxCommand('refresh')`
- L216 `click` <button> 关闭当前（tabs.closeCurrent） → `onCtxCommand('closeCurrent')`
- L217 `click` <button> 关闭左侧（tabs.closeLeft） → `onCtxCommand('left')`
- L218 `click` <button> 关闭右侧（tabs.closeRight） → `onCtxCommand('right')`
- L219 `click` <button> 关闭其他（tabs.closeOthers） → `onCtxCommand('others')`
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/layouts/components/TopBar/components/Breadcrumb.vue</code> · 1 个交互点 · 0 个 v-model · 2 个函数 · 主题 shell</summary>

- L42 `click` <button> （无文案） → `onClick(item, false)`
- 可达命令数：0
- 引用文案键数：1

</details>

<details>
<summary><code>src/layouts/components/TopBar/components/CollapseToggle.vue</code> · 1 个交互点 · 0 个 v-model · 1 个函数 · 主题 shell</summary>

- L35 `click` <MyIconButton> （无文案） → `toggle`
- 可达命令数：0
- 引用文案键数：4

</details>

<details>
<summary><code>src/layouts/components/TopBar/components/Fullscreen.vue</code> · 1 个交互点 · 0 个 v-model · 2 个函数 · 主题 shell</summary>

- L36 `click` <MyIconButton> （无文案） → `toggle`
- 可达命令数：0
- 引用文案键数：2

</details>

<details>
<summary><code>src/layouts/components/TopBar/components/LocaleToggle.vue</code> · 1 个交互点 · 0 个 v-model · 1 个函数 · 主题 shell</summary>

- L24 `command` <MyDropdown> （无文案） → `onCommand`
- 可达命令数：0
- 引用文案键数：1

</details>

<details>
<summary><code>src/layouts/components/TopBar/components/SearchMenu.vue</code> · 4 个交互点 · 2 个 v-model · 4 个函数 · 主题 shell</summary>

- L74 `click` <MyIconButton> 搜索菜单（nav.searchMenu） → `openSearch`
- L89 `keydown` <input> 搜索菜单（nav.searchMenu） → `onInputKeydown`
- L105 `mouseenter` <button> （无文案） → `activeIndex = i`
- L105 `click` <button> （无文案） → `go(item.path)`
- L76 `v-model` <MyDialog> → `visible`
- L89 `v-model` <input> → `keyword`
- 可达命令数：0
- 引用文案键数：3

</details>

<details>
<summary><code>src/layouts/components/TopBar/components/SettingsDrawer.vue</code> · 15 个交互点 · 2 个 v-model · 5 个函数 · 主题 shell</summary>

- L70 `click` <MyIconButton> 系统设置（nav.settings） → `visible = true`
- L79 `change` <el-select> 语言（nav.language） → `(value: LocaleCode) => changeLocale(value)`
- L98 `change` <el-switch> 暗色模式（settings.labelDark） → `setDark`
- L102 `change` <el-switch> 红涨绿跌（A 股惯例）（settings.labelMarketColor） → `(v: string | number | boolean) => set('cnMarketColor', Boolean(v))`
- L108 `change` <el-select> 背景模式（settings.labelBackgroundMode） → `setBackgroundMode`
- L120 `keyup` <el-input> 背景图 URL（settings.labelBackgroundUrl） → `applyBackgroundUrl`
- L127 `click` <el-button> 确认（common.confirm） → `applyBackgroundUrl`
- L131 `input` <input> 背景强度（settings.labelBackgroundOpacity） → `(event) => globalStore.setGlobalState('backgroundOpacity', Number((event.target as HTMLInputEleme…`
- L148 `change` <el-switch> 侧边栏折叠（settings.labelSidebarCollapse） → `(v: string | number | boolean) => set('isCollapse', Boolean(v))`
- L152 `change` <el-switch> 菜单手风琴（settings.labelAccordion） → `(v: string | number | boolean) => set('accordion', Boolean(v))`
- L156 `change` <el-switch> 面包屑（settings.labelBreadcrumb） → `(v: string | number | boolean) => set('breadcrumb', Boolean(v))`
- L160 `change` <el-switch> 多标签页（settings.labelTabs） → `(v: string | number | boolean) => set('tabs', Boolean(v))`
- L164 `change` <el-switch> 页脚（settings.labelFooter） → `(v: string | number | boolean) => set('footer', Boolean(v))`
- L168 `change` <el-switch> 内容最大化（settings.labelMaximize） → `(v: string | number | boolean) => set('maximize', Boolean(v))`
- L173 `click` <el-button> 恢复默认（settings.resetAll） → `resetAll`
- L76 `v-model` <el-drawer> → `visible`
- L120 `v-model` <el-input> → `backgroundUrlDraft`
- 可达命令数：0
- 引用文案键数：24

</details>

<details>
<summary><code>src/layouts/components/TopBar/components/ThemeToggle.vue</code> · 1 个交互点 · 0 个 v-model · 0 个函数 · 主题 shell</summary>

- L22 `click` <MyIconButton> （无文案） → `globalStore.toggleTheme()`
- 可达命令数：0
- 引用文案键数：2

</details>

<details>
<summary><code>src/layouts/components/TopBar/components/UserMenu.vue</code> · 1 个交互点 · 0 个 v-model · 1 个函数 · 主题 shell</summary>

- L43 `command` <MyDropdown> （无文案） → `handleCommand`
- 可达命令数：0
- 引用文案键数：6

</details>

<details>
<summary><code>src/layouts/components/TopBar/index.vue</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 shell</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/layouts/hooks/useResponsive.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 shell</summary>

- 导出/顶层函数：`useResponsive` `update`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/layouts/index.vue</code> · 5 个交互点 · 1 个 v-model · 12 个函数 · 主题 home</summary>

- L246 `keydown` <div> （无文案） → `onDrawerKeydown`
- L267 `click` <button> 关闭（common.close） → `closeSidebarDrawer`
- L280 `click` <button> 展开侧栏（omp.sidebarExpand） → `openSidebar`
- L293 `mousedown` <div> 侧边栏折叠（settings.labelSidebarCollapse） → `startSidebarResize`
- L293 `keydown` <div> 侧边栏折叠（settings.labelSidebarCollapse） → `onSidebarResizeKeydown`
- L326 `v-model:open` <SearchPalette> → `paletteOpen`
- 可达命令数：31
- 引用文案键数：4

</details>

<details>
<summary><code>src/main.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 shell</summary>

- 导出/顶层函数：`type`
- 直接命令：—
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/mobile/App.vue</code> · 3 个交互点 · 0 个 v-model · 2 个函数 · 主题 shell</summary>

- L91 `click` <button> 立即重连（mobile.app.retryNow） → `remote.retryNow()`
- L107 `click` <button> 刷新（mobile.app.webUpdatedReload） → `reloadPage`
- L110 `click` <button> 关闭（common.close） → `dismissUpdate`
- 可达命令数：11
- 引用文案键数：8

</details>

<details>
<summary><code>src/mobile/cmd-bridge.ts</code> · 0 个交互点 · 0 个 v-model · 20 个函数 · 主题 shell</summary>

- 导出/顶层函数：`bindCmdTransport` `sendFrame` `requestRemote` `stableStringify` `isPendingAck` `resultChannelOf` `subscribeResultChannel` `settleWaiter` `ingestCmdFrame` `knownDesktopHello` `resetHandshakeForTest` `handshakeWithDesktop` `dispatchEventToHandlers` `feedSessionFrameEvent` `publishSubscriptions` `installRemoteCmdBridge` `republishOnReady` `failAllPendingCmd` `onResult` `unsub`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/mobile/link-fragment.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 shell</summary>

- 导出/顶层函数：`extractLinkKey` `stripLinkFragment`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/mobile/main.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 shell</summary>

- 导出/顶层函数：`type`
- 直接命令：—
- 可达命令数：11
- 引用文案键数：4

</details>

<details>
<summary><code>src/mobile/remote-crypto.ts</code> · 0 个交互点 · 0 个 v-model · 9 个函数 · 主题 shell</summary>

- 导出/顶层函数：`concat` `decodeBase64url` `encodeBase64url` `contentKey` `generateContentSecret` `wrapContentSecret` `encryptRemoteFrame` `remoteFrameCounter` `decryptRemoteFrame`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/mobile/store.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 shell</summary>

- 导出/顶层函数：`setModelPayload` `toTabView` `buildEnvelope` `nextEnvelopeId`
- 直接命令：—
- 可达命令数：11
- 引用文案键数：0

</details>

<details>
<summary><code>src/mobile/tab-run-states.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 shell</summary>

- 导出/顶层函数：`runStatesOf`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/mobile/transport.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 shell</summary>

- 导出/顶层函数：`describeFailure` `parseLink`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/mobile/views/CodeView.vue</code> · 3 个交互点 · 0 个 v-model · 2 个函数 · 主题 shell</summary>

- L58 `input` <input> 6 位数字验证码（mobile.code.inputLabel） → `onInput`
- L58 `keyup` <input> 6 位数字验证码（mobile.code.inputLabel） → `submit`
- L75 `click` <button> 验证中…（mobile.code.verifying） → `submit`
- 可达命令数：11
- 引用文案键数：10

</details>

<details>
<summary><code>src/mobile/views/VersionMismatchView.vue</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 shell</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：11
- 引用文案键数：5

</details>

<details>
<summary><code>src/services/hermes/gateway-client.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`record` `parseJson`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/hermes/session-adapter.ts</code> · 0 个交互点 · 0 个 v-model · 8 个函数 · 主题 services</summary>

- 导出/顶层函数：`record` `textOf` `timestampOf` `historyRowsToFrames` `eventToFrames` `optionsOf` `serverRequestToUi` `uiResponseToHermes`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/hermes/session.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`record` `historyText`
- 直接命令：—
- 可达命令数：33
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/http-get.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`httpGetText`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/logger.ts</code> · 0 个交互点 · 0 个 v-model · 37 个函数 · 主题 services</summary>

- 导出/顶层函数：`currentWindowLabel` `serialize` `argToString` `maskSecrets` `clamp` `formatLine` `enqueue` `drainPending` `loadPlugin` `write` `flushLogWritesForTest` `sendRemote` `remoteContext` `deliverRemote` `drainRemote` `withViewContext` `aggregateKey` `evictOldestAggregate` `suppressAggregate` `flushAggregate` `sweepAggregates` `scheduleAggregateSweep` `registerLogContext` `flushLogAggregatesForTest` `resetLogAggregatesForTest` `emit` `output` `logDebug` `logInfo` `logWarn` `logError` `resourceName` `resourceKindOf` `resourceSchemeOf` `resourceDetailOf` `installLogger` `task`
- 直接命令：`remote_client_log`
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/market/market-view.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`searchReady` `supportsBrowse` `describeMcpDraft` `marketDescription` `reportTone` `verdictTone` `canInstallMcp`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/app-platform.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`detectAppPlatform` `platform`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/app-state.ts</code> · 0 个交互点 · 0 个 v-model · 13 个函数 · 主题 services</summary>

- 导出/顶层函数：`parseLegacyValue` `readLegacyLocalState` `pickStateForDomain` `currentSnapshot` `saveNow` `scheduleSave` `applyLoaded` `applyLegacyFallback` `wireSubscriptions` `handleExternalChange` `bootstrapAppState` `refreshAppStateStatus` `watch`
- 直接命令：`app_state_load` `app_state_migrate_legacy` `app_state_save` `app_state_status`
- 可达命令数：17
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/app-ui-actions.ts</code> · 0 个交互点 · 0 个 v-model · 13 个函数 · 主题 services</summary>

- 导出/顶层函数：`isFallbackChain` `isCompactTiers` `settingsSnapshot` `settingMatchesKind` `appearanceValueValid` `appearanceSnapshot` `resolveQueueScope` `requiredString` `sessionSummary` `requireSession` `promptListOf` `dispatch` `dispatchAppUiAction`
- 直接命令：`remote_session_list`
- 可达命令数：21
- 引用文案键数：1

</details>

<details>
<summary><code>src/services/omp/app-update-flag.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`setAppUpdateFlag`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/app-update.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`isRemoteNewer` `firstReleaseBlock` `decodeEntities` `pickPlatformAsset` `parseReleasesPage` `fetchLatestRelease` `RELEASE_TAG_URL`
- 直接命令：`fetch_releases_page`
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/auto-retry.ts</code> · 0 个交互点 · 0 个 v-model · 37 个函数 · 主题 services</summary>

- 导出/顶层函数：`stateOf` `clearTimer` `clearQueuedRetries` `ensureSettingsWatch` `cancelRecovery` `scheduleRecovery` `waitUntilIdle` `probeRecovery` `restoreOriginalModel` `syncModelView` `cancelAutoRetry` `normalizeErrorCodes` `shouldRetryCode` `normalizeBlockRules` `regexPartsOf` `matchBlockRule` `firstMatchingBlockRule` `validateBlockRule` `clampAttempts` `clampIntervalSeconds` `finishFallbackSwitch` `runFallback` `startFallback` `maybeRepairMaxTokens` `handleTurnEnd` `scheduleRetry` `fireRetry` `awaitTurnStart` `toastResumeFailure` `continueFailedTurn` `nudgeContinue` `handleModelSwitched` `ownsEngineRetry` `skipAutoRetryForCurrentFailure` `attachAutoRetry` `resetAutoRetryForTest` `flags`
- 直接命令：`probe_model_health`
- 可达命令数：13
- 引用文案键数：21

</details>

<details>
<summary><code>src/services/omp/auto-switch.ts</code> · 0 个交互点 · 0 个 v-model · 14 个函数 · 主题 services</summary>

- 导出/顶层函数：`selectorMatches` `quotaDrained` `sessionProviderId` `localDateKey` `modelBelongsTo` `applyRule` `runRuleNow` `evaluateQuotaDrain` `fireScheduleRules` `onSystemLine` `startAutoSwitchEngine` `stopAutoSwitchEngine` `value` `passesFrom`
- 直接命令：—
- 可达命令数：11
- 引用文案键数：2

</details>

<details>
<summary><code>src/services/omp/branch-name.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`sanitizeBranchName` `uniqueBranchName` `generateBranchName`
- 直接命令：—
- 可达命令数：14
- 引用文案键数：3

</details>

<details>
<summary><code>src/services/omp/browser-mcp-overlap.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`overlapsBuiltinBrowser`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/config-capabilities.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`isCapabilityConfigEntry` `matchesConfigSearch`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/config-dir-migration.ts</code> · 0 个交互点 · 0 个 v-model · 9 个函数 · 主题 services</summary>

- 导出/顶层函数：`readFlag` `writeFlag` `markConfigMigrationDismissed` `markConfigMigrationNotified` `decideConfigMigration` `inspectConfigMigration` `listenMigrationProgress` `migrateConfigDir` `skippedLinksSummary`
- 直接命令：`get_omp_config_dir_status` `migrate_omp_config_dir`
- 可达命令数：5
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/config-refresh.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`requestConfigRefresh` `onConfigRefreshRequested`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/context-events.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`emitContextChanged` `onContextChanged` `emitContextFocus` `consumePendingContextFocus` `onContextFocus` `listener` `detail`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/context-fill.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`computeContextFill`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/context-guard.ts</code> · 0 个交互点 · 0 个 v-model · 10 个函数 · 主题 services</summary>

- 导出/顶层函数：`effectiveWindowOf` `isContextOverflow` `sessionContextOverflow` `canCompact` `refreshUsage` `isCompactNoOpError` `errorText` `compactSession` `handoffSession` `compactIfModelOverflow`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/services/omp/context-optimizer.ts</code> · 0 个交互点 · 0 个 v-model · 16 个函数 · 主题 services</summary>

- 导出/顶层函数：`sleep` `lastAssistantOf` `splitSections` `parseJsonArray` `localeIsZh` `adviceInstruction` `rewriteInstruction` `runOnce` `reviewContext` `isImportLine` `splitImportLine` `bodyIndexToOriginal` `verifyUnconfirmed` `rewriteContext` `flush` `localMerge`
- 直接命令：—
- 可达命令数：14
- 引用文案键数：2

</details>

<details>
<summary><code>src/services/omp/cron.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`parseField` `isFullRange` `parseCron` `dayMatches` `cronMatches` `nextCronRun` `cronDescribeKey`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/cross-session.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`collectLocalProjects` `startCrossSessionBridge` `push` `sync` `record` `project` `taskId`
- 直接命令：`cross_session_sync_config`
- 可达命令数：20
- 引用文案键数：2

</details>

<details>
<summary><code>src/services/omp/desktop-activity.ts</code> · 0 个交互点 · 0 个 v-model · 9 个函数 · 主题 services</summary>

- 导出/顶层函数：`setDesktopActivitySession` `forgetDesktopActivitySession` `tokenize` `parseDesktopActivity` `truncate` `shouldThrottle` `commandOf` `reportDesktopToolStart` `verb`
- 直接命令：`desktop_activity_show`
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/desktop-sessions.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`desktopBaselineAt` `ensureDesktopBaseline` `markOwnedSession` `resetDesktopSessionsForTest`
- 直接命令：`desktop_sessions_state` `enable_desktop_only` `mark_desktop_session`
- 可达命令数：8
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/desktop-transfer.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`readObject` `writeObject` `welcomeDrafts` `readGoal` `collectDesktopTransferSnapshot` `applyDesktopTransferImport` `drafts`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/dictation-model.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 services</summary>

- 导出/顶层函数：`dictationLanguageOf` `ensureDictationModel` `restartDictationSession` `syncDictationConfig` `syncDictationLanguage`
- 直接命令：`prepare_dictation_model` `read_omp_config` `restart_dictation_worker` `save_omp_config_entries`
- 可达命令数：7
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/dictation.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`isDictationFrame` `reduceDictation` `insertDictationText`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/diff-comment.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalizeDiffLineRange` `buildDiffCommentPrompt`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/diff-lines.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`parseUnifiedDiff` `inlineDiffOf`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/done-notice.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`attachDoneNotice` `notice`
- 直接命令：`last_quota` `play_done_sound`
- 可达命令数：6
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/empty-turn.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`detectEmptyTurn` `attachEmptyTurnResume`
- 直接命令：—
- 可达命令数：4
- 引用文案键数：3

</details>

<details>
<summary><code>src/services/omp/error-explain.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`parseMaxTokensCeiling` `isNetworkFailure` `explainError`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/evolution-engine.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`runOnce` `startEvolutionEngine` `stopEvolutionEngine`
- 直接命令：`evolution_auto_apply` `evolution_auto_scan` `evolution_auto_state`
- 可达命令数：18
- 引用文案键数：2

</details>

<details>
<summary><code>src/services/omp/evolution.ts</code> · 0 个交互点 · 0 个 v-model · 13 个函数 · 主题 services</summary>

- 导出/顶层函数：`sleep` `lastAssistantOf` `unwrapJson` `extractJsonArray` `extractRuleLines` `contextRulePriority` `extractRulesFromContextFiles` `loadExistingRules` `buildInstruction` `distillationPrompt` `toSuggestion` `distillCandidates` `fp`
- 直接命令：`list_context_files`
- 可达命令数：15
- 引用文案键数：2

</details>

<details>
<summary><code>src/services/omp/expert-library.ts</code> · 0 个交互点 · 0 个 v-model · 25 个函数 · 主题 services</summary>

- 导出/顶层函数：`expertChannelOf` `listExpertChannels` `parseSection` `kebab` `parseSubsection` `parseRow` `parseFileList` `parseExpertIndex` `parseReadmeIndex` `buildExpertLibrary` `readCache` `writeCache` `readExpertCache` `fetchText` `fetchJson` `fetchExpertLibrary` `parseRunbooks` `fetchRunbooks` `importExpertTeam` `expertPromptUrl` `frontmatterValue` `splitRole` `ompToolsOf` `importExperts` `resetExpertLibraryForTest`
- 直接命令：`save_subagent` `workflow_save_saved`
- 可达命令数：13
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/expert-team.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`teamSlug` `teamAgentName` `buildMemberSystemPrompt` `buildLeadSystemPrompt` `buildTeamWorkflow` `teamsFromWorkflows`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/fallback-chain.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`rankFallbackCandidates` `minutesOf` `expandWeekdayRange` `isTimeInWindow` `isModelUnavailableNow` `fallbackCandidates`
- 直接命令：—
- 可达命令数：11
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/fast-mode.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`text` `selectorProvider` `selectorNamespace` `selectorIdentity` `serviceTierFamily` `supportsFastMode`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/file-highlight.ts</code> · 0 个交互点 · 0 个 v-model · 8 个函数 · 主题 services</summary>

- 导出/顶层函数：`loadHighlight` `highlightLanguageOf` `escapeHtml` `ensureFileHighlight` `highlightLineCached` `splitHighlighted` `highlightLines` `highlightDraft`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/file-reference.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalizeLineRange` `buildFileMention` `buildSelectionMention`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/file-search.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`searchProjectFiles`
- 直接命令：`search_project_files`
- 可达命令数：23
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/file-tree.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`previewFileTarget` `listProjectDir` `readProjectFile` `writeProjectFile`
- 直接命令：`list_project_dir` `read_project_file` `write_project_file`
- 可达命令数：6
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/flow-compose.ts</code> · 0 个交互点 · 0 个 v-model · 15 个函数 · 主题 services</summary>

- 导出/顶层函数：`clip` `digestLine` `buildSessionDigest` `buildFlowComposePrompt` `composeSlug` `recordOf` `stringOf` `extractFlowComposeJson` `normalizeStep` `parseFlowComposeAnswer` `flowComposeBlockReason` `startFlowCompose` `steps` `promise` `latestRecord`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/flow-search.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalizeFlowText` `charBigrams` `flowMatchScore`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/frontmatter.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`splitFrontmatter`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/git-graph.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`layoutGitLanes` `claim`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/git-workspace.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalize` `workspacePrefixOf` `toWorkspaceRelative` `toRepoRelativePath` `buildDirCounts` `workspaceStatusOf`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/image-src.ts</code> · 0 个交互点 · 0 个 v-model · 13 个函数 · 主题 services</summary>

- 导出/顶层函数：`resolveBlobsDir` `cachedBlobsDir` `ensureBlobsDir` `pruneRemoteBlobCache` `resetRemoteBlobCacheForTest` `remoteBlobCacheStats` `ensureRemoteBlob` `imageSrcOf` `convertFileSrc` `imageSrcsOf` `blobHashesOf` `task` `internals`
- 直接命令：`read_omp_blob`
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/login-carrier.ts</code> · 0 个交互点 · 0 个 v-model · 9 个函数 · 主题 services</summary>

- 导出/顶层函数：`setLoginCarrierBusy` `isAlive` `clearDeadTemp` `invalidatePendingStart` `cancelledStartError` `ensureLoginCarrier` `releaseLoginCarrier` `teardownLoginCarrier` `promise`
- 直接命令：—
- 可达命令数：14
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/manual-qa.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`manualQaChecklistPresent`
- 直接命令：—
- 可达命令数：6
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/markdown.ts</code> · 0 个交互点 · 0 个 v-model · 16 个函数 · 主题 services</summary>

- 导出/顶层函数：`splitPathAndLine` `pathAnchor` `linkifyPaths` `linkifyInlineCode` `loadRenderer` `evictOldestHighlight` `evictFor` `codeBlockLanguage` `codeLanguageLabel` `codeLanguageDot` `countVisibleLines` `isSvgChartSegment` `escapeHtmlText` `splitMarkdown` `renderMarkdown` `flush`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/max-tokens-repair.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`splitSelector` `repairValueFor` `shouldRepair` `repairMaxTokens`
- 直接命令：`read_models_config` `save_models_provider`
- 可达命令数：2
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/mcp-pending.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`markMcpApplyPending` `clearMcpApplyPending` `resetPendingMcpApply`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/memory-pressure.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`recordAppWorkingSetBytes` `appWorkingSetBytes` `resetAppWorkingSetBytesForTest`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/model-caps.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`modelCaps` `isTextOnlyModel` `knownModalities`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/model-catalog.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 services</summary>

- 导出/顶层函数：`fetchModelCatalog` `catalogToModelInfos` `ensureModelCatalogFresh` `promise` `clear`
- 直接命令：`list_omp_models`
- 可达命令数：5
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/model-sync.ts</code> · 0 个交互点 · 0 个 v-model · 14 个函数 · 主题 services</summary>

- 导出/顶层函数：`today` `lastPullDate` `markPulledToday` `readRevision` `writeRevision` `localRevision` `pullModels` `pushModels` `conflictOf` `pushModelsQuietly` `pullQuietly` `startModelSyncEngine` `stopModelSyncEngine` `resetModelSyncEngineForTest`
- 直接命令：`remote_models_pull` `remote_models_push` `remote_snapshot`
- 可达命令数：8
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/npm-market.ts</code> · 0 个交互点 · 0 个 v-model · 19 个函数 · 主题 services</summary>

- 导出/顶层函数：`str` `strArray` `objStr` `normalizeLicense` `normalizeDependencies` `normalizeHomepage` `normalizeAuthor` `inferNpmPackageTypes` `sortNpmPackages` `mapNpmSearchObject` `mapNpmLatestDoc` `searchNpmPackages` `npmPackageTypesOf` `npmPackageDetail` `markInstalledNpmPackages` `npmLatestVersion` `npmLatestVersions` `field` `entries`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/omp-compat.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`stdinDisconnectNotice`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/omp-version.ts</code> · 0 个交互点 · 0 个 v-model · 20 个函数 · 主题 services</summary>

- 导出/顶层函数：`fetchJson` `normalize` `normalizeRegistry` `readNpmLatest` `readGithubVersion` `nativesPackageSuffix` `resetNativesVersionsCacheForTests` `readNativesVersions` `readNativesDistLatest` `isPlainVersion` `pickAlignedLatest` `alignWithNatives` `latestSourceForChannel` `fetchLatestOmpVersion` `segments` `compareVersions` `isVersionOutdated` `trimmed` `latest` `diff`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/oneshot.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`sleep` `lastAssistantOf` `askOnce` `cancel`
- 直接命令：—
- 可达命令数：14
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/persona-display.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`personaAvatarTone` `personaAvatarLabel` `formatPersonaSize` `firstMeaningfulLine` `personaSummaryOf` `personaProfessionOf`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/persona-market-engine.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`today` `lastRefreshDate` `markRefreshedToday` `refreshPersonaMarket` `startPersonaMarketEngine` `stopPersonaMarketEngine` `resetPersonaMarketEngineForTest`
- 直接命令：—
- 可达命令数：13
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/persona-market.ts</code> · 0 个交互点 · 0 个 v-model · 22 个函数 · 主题 services</summary>

- 导出/顶层函数：`allChannels` `listPersonaChannels` `personaChannelOf` `localizedName` `localized` `stringArray` `parsePersonaMarket` `parseMembers` `readCache` `writeCache` `readMarketCache` `fetchPersonaMarket` `promptUrl` `stripFrontmatter` `importPersonaFromMarket` `isExpertImported` `fetchPromptBody` `frontmatterDescription` `importTeamFromMarket` `root` `categories` `experts`
- 直接命令：`save_subagent` `workflow_save_saved`
- 可达命令数：13
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/pet-bridge.ts</code> · 0 个交互点 · 0 个 v-model · 9 个函数 · 主题 services</summary>

- 导出/顶层函数：`sample` `startPetStateBridge` `stopPetStateBridge` `setPetBridgeActive` `notifyPetReload` `notifyPetSlugChanged` `notifyPetManageRequest` `notifyPetHidden` `notifyPetTool`
- 直接命令：—
- 可达命令数：5
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/pet-cache.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`toBytes` `toSheetBlobUrl` `loadCachedPetSheet` `fetchAndCachePetSheet` `listCachedPets` `removeCachedPet` `importPetFromFolder`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/pet-frames.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 services</summary>

- 导出/顶层函数：`pickGoodFrames` `analyzeSheetRows` `buildKeyframesCSS` `median` `from`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/petdex.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 services</summary>

- 导出/顶层函数：`fetchPetdexPets` `fetchViaRust` `fetchViaHttp` `extractPetSlug` `manifest`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/plan-annotations.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 services</summary>

- 导出/顶层函数：`excerptOf` `indexPlanBlocks` `numberPlanSegments` `buildPlanFeedback` `writePlanNotes`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：4

</details>

<details>
<summary><code>src/services/omp/plan-store.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`latestPlanText` `persistPlan` `planResumeNote` `readStoredPlan`
- 直接命令：`load_session_plan` `save_session_plan`
- 可达命令数：5
- 引用文案键数：1

</details>

<details>
<summary><code>src/services/omp/plugin-markets.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`addMissingRecommended` `disabledMarketNames` `setMarketDisabled`
- 直接命令：`plugin_marketplace_add`
- 可达命令数：1
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/prompt-optimizer.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`unwrapAnswer` `looksLikeMeta` `optimizePrompt`
- 直接命令：—
- 可达命令数：14
- 引用文案键数：5

</details>

<details>
<summary><code>src/services/omp/question-tree.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`defaultNormalize` `matchActiveNodes` `buildQuestionRows` `squash` `findFrom` `clean` `messageRows`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/queue-auto-drain.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`evaluateQueueAutoDrainOnce` `startQueueAutoDrain` `stopQueueAutoDrain` `resetQueueAutoDrainForTest`
- 直接命令：—
- 可达命令数：5
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/queue-consolidator.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`btwRecordOf` `cancelBtw` `consolidateQueueTasksViaBtw` `consolidateQueueTasks`
- 直接命令：—
- 可达命令数：14
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/recommended-version.ts</code> · 0 个交互点 · 0 个 v-model · 9 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalizeVersionField` `parseRecommendedPayload` `parseRecommendedVersion` `isLiveMcpReloadSupported` `fetchRecommendedVersions` `fetchRecommendedOmpVersion` `fetchLiveMcpReloadMinVersion` `resetRecommendedVersionCacheForTests` `request`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/reference-audit.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`push` `auditModelReferences` `planReferenceRepair` `conflictStateLabelKey`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/reference-repair.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`loadSubagents` `readModelRoles` `collectReferenceConflicts` `applyReferenceRepair` `describeConflicts` `confirmProviderDisable` `fail`
- 直接命令：`list_capabilities` `read_omp_config` `save_omp_config` `set_subagent_model_override`
- 可达命令数：20
- 引用文案键数：6

</details>

<details>
<summary><code>src/services/omp/remote-cmd-policy.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`classifyRemoteCmd` `remoteCmdAllowed` `remoteEventChannelAllowed`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/remote-dev.ts</code> · 0 个交互点 · 0 个 v-model · 23 个函数 · 主题 services</summary>

- 导出/顶层函数：`sameRemoteScope` `listRemoteHosts` `saveRemoteHost` `removeRemoteHost` `probeRemoteHost` `fingerprintRemoteHost` `trustRemoteHost` `resolveRemotePath` `listRemoteDirs` `importSshConfig` `readRemoteFile` `writeRemoteFile` `searchRemoteFiles` `remoteGitStatus` `stripRemoteErrorCode` `isRemoteLeaseStale` `remoteTreeEntry` `remoteGitDiff` `listRemoteSessions` `getHermesConfig` `saveHermesConfig` `attachHermesGateway` `detachHermesGateway`
- 直接命令：`hermes_config_get` `hermes_config_save` `hermes_gateway_attach` `hermes_gateway_disconnect` `remote_file_read` `remote_file_write` `remote_git_diff` `remote_git_status` `remote_host_fingerprint` `remote_host_import_ssh_config` `remote_host_list` `remote_host_list_dirs` `remote_host_probe` `remote_host_remove` `remote_host_save` `remote_host_trust` `remote_path_resolve` `remote_search_files` `remote_sessions_list`
- 可达命令数：22
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/remote-flag.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`setRemoteControlled` `setRemoteEnabled` `startRemoteEnabledSync`
- 直接命令：`remote_snapshot`
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/remote-host.ts</code> · 0 个交互点 · 0 个 v-model · 10 个函数 · 主题 services</summary>

- 导出/顶层函数：`resultChannel` `handleLongCmd` `receiptKey` `rememberReceipt` `recallReceipt` `pushToPhone` `syncEventSubscriptions` `handleCmdRequest` `startRemoteCmdHost` `rawArgs`
- 直接命令：`remote_cmd_send`
- 可达命令数：17
- 引用文案键数：1

</details>

<details>
<summary><code>src/services/omp/remote-index.ts</code> · 0 个交互点 · 0 个 v-model · 19 个函数 · 主题 services</summary>

- 导出/顶层函数：`statusOf` `titleOf` `updatedAtOf` `createdAtOf` `liveTab` `historyTab` `buildRemoteIndex` `buildSidebarSnapshot` `sameSidebar` `sameIndex` `hiddenFilter` `onlyDesktopEnabled` `tagsOfProject` `pinnedOfSession` `sidebarSnapshot` `startRemoteIndexPublisher` `stopRemoteIndexPublisher` `vec` `map`
- 直接命令：`list_sessions` `remote_publish_index` `remote_snapshot`
- 可达命令数：13
- 引用文案键数：1

</details>

<details>
<summary><code>src/services/omp/remote-mirror.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`mirrorRemoteSession` `migrateTaskId`
- 直接命令：—
- 可达命令数：16
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/remote-projects.ts</code> · 0 个交互点 · 0 个 v-model · 8 个函数 · 主题 services</summary>

- 导出/顶层函数：`isRemoteProjectKey` `remoteProjectKey` `parseRemoteProjectKey` `isRemotePathLike` `remotePathBasename` `remoteRelativePath` `sameRemotePath` `tailOf`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/remote-session.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 services</summary>

- 导出/顶层函数：`liveSessionOf` `handleSessionOpen` `handleSessionCreate` `handleSessionMode` `handleSessionModel` `handleTagUpdate` `startRemoteSessionRequests`
- 直接命令：`list_sessions`
- 可达命令数：11
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/review-comments.ts</code> · 0 个交互点 · 0 个 v-model · 14 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalizeWorkspaceKey` `diffFingerprint` `normalizeReviewInput` `parseComments` `readComments` `writeComments` `workspaceComments` `listReviewComments` `createReviewComment` `saveReviewComment` `deleteReviewComment` `reviewCommentMatchesLine` `updateReviewCommentsStale` `belongs`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/rpc-client.ts</code> · 0 个交互点 · 0 个 v-model · 12 个函数 · 主题 services</summary>

- 导出/顶层函数：`isTransientHistoryError` `isHistoryBusyError` `isUnknownCommandError` `isTodoFrame` `withoutContextSnapshot` `setModelPayload` `parseLoginProviders` `parseLogoutAccounts` `decodeBase64Bytes` `code` `name` `activeModel`
- 直接命令：`agent_send` `agent_start` `agent_stop` `set_approval_overlay` `set_session_agent_model_overrides`
- 可达命令数：14
- 引用文案键数：4

</details>

<details>
<summary><code>src/services/omp/runtime-capabilities.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalizeCommandName` `deriveRuntimeCapabilities`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/schedule-manager.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/schedule-runner.ts</code> · 0 个交互点 · 0 个 v-model · 11 个函数 · 主题 services</summary>

- 导出/顶层函数：`usableScheduleModel` `buildScheduleMessage` `waitTurnEnd` `waitSessionId` `executeSchedule` `fireDueSchedules` `runScheduleNow` `startScheduleEngine` `stopScheduleEngine` `finish` `failRun`
- 直接命令：—
- 可达命令数：17
- 引用文案键数：6

</details>

<details>
<summary><code>src/services/omp/session-changes.ts</code> · 0 个交互点 · 0 个 v-model · 16 个函数 · 主题 services</summary>

- 导出/顶层函数：`decodeQuotedPath` `sloppyOpenPath` `detectEditInputDialect` `extractEditInputPaths` `countSloppyAddedLines` `record` `normalizedRoot` `sessionFileTarget` `targetsOf` `keyOf` `collectToolChanges` `collectSessionChanges` `mergeSubagentChanges` `push` `text` `add`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-contract.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-copy-names.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`nextCopyName`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：2

</details>

<details>
<summary><code>src/services/omp/session-events.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-exit-reason.ts</code> · 0 个交互点 · 0 个 v-model · 8 个函数 · 主题 services</summary>

- 导出/顶层函数：`classifyOmpExit` `restoreFailedModel` `pickRetryModel` `pickSessionFallback` `firstLine` `firstMeaningfulLine` `errorLine` `fallbackExitDetail`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-lean.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`resolveLeanSessionArgs` `isLeanSkippedInjection`
- 直接命令：—
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-mcp-overrides.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 services</summary>

- 导出/顶层函数：`resolveSessionMcpAllowed` `setSessionMcpAllowed` `sessionUnlistedMcpServers` `discardSessionMcpOverrides` `resetSessionMcpOverrides`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-memories.ts</code> · 0 个交互点 · 0 个 v-model · 37 个函数 · 主题 services</summary>

- 导出/顶层函数：`newId` `readMemory` `readGuardrail` `loadFromStorage` `persist` `projectKey` `itemsOf` `writeItems` `listMemoriesOf` `listGuardrailsOf` `createMemory` `updateMemory` `cleanAllow` `createGuardrail` `updateGuardrail` `deleteMemory` `deleteGuardrail` `memoryIdsOf` `guardrailIdsOf` `writeBinding` `setIds` `setSessionMemories` `setSessionGuardrails` `detachFromAllSessions` `rekeySessionMemories` `claimPendingSessionMemories` `flatten` `composeSessionMemoryPrompt` `memoriesOf` `sessionMemoryPromptFor` `guardAllowListFor` `rekeyProjectMemories` `pruneSessionMemoriesForProject` `pruneSessionMemories` `resetSessionMemoriesForTest` `memories` `guardrails`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-namer.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`sanitizeTitle` `nameSessionTitle`
- 直接命令：—
- 可达命令数：14
- 引用文案键数：1

</details>

<details>
<summary><code>src/services/omp/session-recovery.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`noteTurnStart` `noteTurnProgress` `hasRecentActivity` `diagnoseTurnStall` `delay` `awaitTurnStart`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：5

</details>

<details>
<summary><code>src/services/omp/session-registry.ts</code> · 0 个交互点 · 0 个 v-model · 73 个函数 · 主题 services</summary>

- 导出/顶层函数：`stashSessionTodos` `takeStashedTodos` `liveSessionLimit` `liveSessionLimitArmed` `isAliveSession` `sessionStartKey` `claimSessionStart` `finishSessionStart` `sessionStartSourceOf` `injectRemoteRunStates` `remoteRunStateOf` `injectRemoteLiveSessions` `isSessionFileLive` `isSessionKeepAlive` `setSessionKeepAlive` `rekeySessionKeepAlive` `resetKeepAliveForTest` `isTabKeepAlive` `detachRuntimeRelease` `attachRuntimeRelease` `pruneSnapshots` `moveToSnapshot` `enforceLiveLimit` `countedLiveSessions` `registerSession` `getSession` `removeSession` `getRenderSession` `allSessions` `sessionRegistryCounts` `sessionSnapshotTextChars` `runningSessionCount` `refreshAllSessionModels` `disposeAllSessions` `bindTaskSession` `killTaskSession` `killSessionByTabId` `unbindTaskSession` `dropTaskBinding` `isTaskAlive` `isPlanAwaitingConfirm` `planViewedVersion` `markPlanViewed` `isPlanViewed` `markSessionPlansViewed` `isTaskAwaitingInput` `hasRunHistory` `taskRunState` `resolveTaskSession` `sessionByFileId` `getTaskSession` `remoteIdentityOfTask` `isSessionBusy` `idleLiveSessions` `isStaleBusy` `hasLiveWork` `hasRunningTool` `hasRunningSubagent` `hasPendingUiRequest` `isTaskBusy` `setUiCarrierPreferred` `isAlive` `displayRunState` `isRemoteFallback` `failureAt` `visibleRunState` `acknowledgeTaskFailure` `clearTaskFailure` `normalizePath` `hook` `promise` `worker` `clear`
- 直接命令：—
- 可达命令数：5
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-run-log.ts</code> · 0 个交互点 · 0 个 v-model · 27 个函数 · 主题 services</summary>

- 导出/顶层函数：`summarizeReason` `isExpired` `loadFromStorage` `persist` `loadHandled` `persistHandled` `loadUserStops` `persistUserStops` `getRunRecord` `setRecord` `markRunStarted` `markRunFailed` `clearRunRecord` `clearAbnormalMark` `clearRunningRecord` `markFailureHandled` `isFailureHandled` `handledFailuresOf` `injectHandledFailures` `failedRunRecords` `reconcileOnStart` `reconcileUnfinishedSessions` `pruneExpired` `rekeyRunLog` `attachRunLog` `resetRunLogForTest` `keyOf`
- 直接命令：`get_session_tail_state`
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-start-args.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalizeRecordedSelector` `usableRecordedModel` `sessionSpawnModelArgs` `usable` `trimmed` `recordedUsable`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/session-sync.ts</code> · 0 个交互点 · 0 个 v-model · 11 个函数 · 主题 services</summary>

- 导出/顶层函数：`projectDirName` `identityOf` `resolveProjectIdentity` `pickPushCandidates` `pushOne` `pushProject` `pullOne` `autoSyncProjects` `startSessionSyncLoop` `stopSessionSyncLoop` `tick`
- 直接命令：`git_remote_url` `list_sessions` `remote_session_list` `remote_session_pull` `remote_session_push` `remote_snapshot` `session_lease_probe`
- 可达命令数：17
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/settings-search.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`matchesSettingsSearch`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/sidebar-labels.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`isLabelColor` `labelColorVar`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/sidebar-order.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`mergeProjectOrder` `adoptNewProjects`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/skill-commands.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`skillToCommand` `skillSlashCommands` `loadSkillCommands` `fallbackSlashCommands`
- 直接命令：`list_capabilities`
- 可达命令数：1
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/status-semantics.ts</code> · 0 个交互点 · 0 个 v-model · 8 个函数 · 主题 services</summary>

- 导出/顶层函数：`semantic` `taskRunStateSemantics` `todoStatusSemantics` `toolStatusSemantics` `subagentStatusSemantics` `agentRunStateSemantics` `statusCssStyle` `projectTypeClass`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/telemetry-errors.ts</code> · 0 个交互点 · 0 个 v-model · 23 个函数 · 主题 services</summary>

- 导出/顶层函数：`classifyTelemetryError` `sanitizeTelemetryAction` `normalizeTelemetryAssetPath` `sanitizeTelemetryLocation` `localDiagnosticTexts` `classifyTelemetryReason` `sanitizeTelemetryErrorCode` `extractTelemetryErrorType` `extractTelemetryErrorCode` `extractTelemetryDetail` `extractTelemetryOperation` `extractTelemetryWindowLabel` `extractTelemetryResourceKind` `extractTelemetryResourceScheme` `telemetryErrorHttpStatus` `extractTelemetryAction` `extractTelemetryLocation` `createTelemetryErrorLimiter` `reportTelemetryError` `raw` `status` `reportDrops` `noteDrop`
- 直接命令：`telemetry_health_note` `telemetry_record_error`
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/terminal-font.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`measure` `isFontAvailable` `readShellFontStack`
- 直接命令：`read_windows_terminal_font`
- 可达命令数：1
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/thinking-levels.ts</code> · 0 个交互点 · 0 个 v-model · 15 个函数 · 主题 services</summary>

- 导出/顶层函数：`supportsThinking` `effortsOf` `effortsOfSpec` `thinkingLevelsFor` `thinkingLevelsForSpec` `configuredLevelOf` `defaultLevelOf` `normalizeThinkingLevel` `thinkingModelBySelector` `leanDefaultThinkingOf` `isLeanThinkingManuallyOverridden` `leanThinkingSwitchOf` `carryThinkingLevelAfterSwitch` `carryThinkingLevelToModel` `base`
- 直接命令：—
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/tool-category.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`toolCategoryOf`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/transcript-collapse.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`sessionMap` `readMessageCollapse` `patchMessageCollapse` `discardTranscriptCollapse`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/transcript-viewport.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 services</summary>

- 导出/顶层函数：`buildRowOffsets` `rowAtOffset` `computeVisibleRange` `updateRowHeight`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/transcript.ts</code> · 0 个交互点 · 0 个 v-model · 147 个函数 · 主题 services</summary>

- 导出/顶层函数：`isFileChangeTool` `recordFileChange` `setTranscriptNoticeHandler` `setSessionFileObserver` `clampToolText` `clampMessageText` `parseBrowserDetails` `parseBrowserDetailsFromTool` `groupMcpTools` `parseUsageLimit` `createTranscriptState` `responseOutcome` `isRecord` `field` `sub` `usageTotalOf` `str` `num` `bool` `list` `stringsOf` `modelLabel` `modelSelector` `assignModel` `findMessage` `ensureMessage` `lastAssistant` `applyContentParts` `imagesOfParts` `stringifyArgs` `toolResultImages` `contentText` `toolResultText` `upsertTool` `parseToolTruncation` `stripExtensionAnsi` `clipExtensionText` `utf8Bytes` `applyExtStatus` `applyExtWidget` `applyEditorText` `flattenLabel` `fallbackLabel` `parseFormHtml` `parseFormPayload` `parseAskQuestions` `parseUiRequest` `applySnapshot` `parseTodoPhases` `applyContextUsage` `applySessionStats` `cacheHitRateOf` `isCjk` `estimateTokens` `applyContextSources` `syncMessageTokens` `applyModels` `parseThinkingSpec` `timestampOf` `completedAtOf` `mergeHistoryPage` `trimOldestTurns` `appendHistoryTurns` `messageTextChars` `transcriptTextChars` `enforceTextBudget` `summarizeHistoryTurns` `singleLineText` `findToolByCallId` `nearestRunningTool` `toolOfFrame` `assignPendingAsyncWork` `clearAdvisorCatchup` `applyAgentEventGroup` `applyMessageEventGroup` `backgroundJobState` `applyBackgroundJobState` `clearRestoredBackgroundJobs` `toolTerminalStatus` `applyToolEventGroup` `applySessionEventGroup` `applyEngineEventGroup` `applySubagentEventGroup` `applyExtensionEventGroup` `applyFrame` `setSystemLineListener` `pushSystemLine` `clearRetryState` `skillPromptText` `daemonNoticeText` `pushSkillPromptMessage` `pushEngineNote` `pushWorkflowNote` `engineNoteText` `engineNoteKind` `pushSystem` `isDeviceRosterNotice` `persistenceNoticeText` `slashLineOf` `pushCommand` `applyCommands` `parseSlashCommand` `targetMessage` `applyMessageEvent` `extractErrorStatus` `condenseErrorDetail` `partsToText` `applyAssistantEventDelta` `parseBtwStatus` `splitBtwInject` `extractBtwInject` `stripBtwInject` `parseBtwRecord` `upsertBtwRecord` `applyBtwDelta` `parseGoal` `parseGoalState` `parseSubagentProgress` `parseSubagentStatus` `presentField` `subagentText` `subagentOptionalFields` `parseSubagent` `upsertSubagent` `isTerminalSubagent` `applySubagents` `applySubagentFrame` `subagentTranscriptToMessages` `findToolIn` `parseSessionTree` `items` `openSection` `labelOf` `registerField` `controlOf` `type` `deckLabel` `deckCardText` `visit` `collectDeckMedia` `src` `collectDeck` `walk` `raw` `stringMap` `lastImageSignature` `convert`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：41

</details>

<details>
<summary><code>src/services/omp/turn-stats.ts</code> · 0 个交互点 · 0 个 v-model · 12 个函数 · 主题 services</summary>

- 导出/顶层函数：`isPlanMessage` `isIncompleteAssistant` `computePlanCards` `findPendingPlanId` `evidenceOf` `toolEvidenceOf` `computeTurnSummaries` `sumTurnDuration` `averageTokensPerSecond` `formatDurationLong` `stop` `flush`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：5

</details>

<details>
<summary><code>src/services/omp/usage-refresh.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`requestUsageRefresh`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/view-diagnostics.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`updateViewDiagnostics`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/workflow-center.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/workflow-compile.ts</code> · 0 个交互点 · 0 个 v-model · 8 个函数 · 主题 services</summary>

- 导出/顶层函数：`stepVariable` `escapeTemplate` `renderTemplate` `dependencyRefs` `agentOptions` `stepExpression` `compileWorkflowToScript` `layerTitle`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/workflow-compose.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`requestWorkflowCompose` `takeWorkflowCompose`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/workflow-definition.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`diagnostic` `validateSchema` `analyzeWorkflowDefinition` `interpolateWorkflowText` `defaultWorkflowParameters` `remaining`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/workflow-graph.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`computeStepDepths` `stepsToGraph` `graphToSteps` `nextStepId` `nextNodePosition` `depthOf`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/workspace-aliases.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`readAliases` `persist` `resolveWorkspacePath` `rekeyWorkspacePath` `forgetWorkspaceAliasSource` `resetWorkspaceAliasesForTest`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/services/omp/worktree-owners.ts</code> · 0 个交互点 · 0 个 v-model · 17 个函数 · 主题 services</summary>

- 导出/顶层函数：`normalizeOwnerPath` `sameWorkspacePath` `looksLikeWorktree` `rebuildIndex` `readOwners` `persist` `trimToLimit` `setOwner` `worktreeOwnerOf` `worktreeOwnerEntries` `hydrateWorktreeOwners` `isWorktreeWorkspace` `rememberWorktreeOwner` `resolveWorktreeOwners` `worktreePathsOwnedBy` `rekeyWorktreeOwners` `resetWorktreeOwnersForTest`
- 直接命令：`git_worktree_list`
- 可达命令数：1
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/helper/persist.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`piniaPersistConfig`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/index.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/interface/index.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/app-update.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`stopProgressListener` `startProgressListener`
- 直接命令：`download_app_update` `install_app_update`
- 可达命令数：6
- 引用文案键数：3

</details>

<details>
<summary><code>src/stores/modules/auth.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/global.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/keepAlive.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-autoswitch.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-flow-library.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`entryId` `add`
- 直接命令：`list_capabilities` `workflow_list_saved`
- 可达命令数：5
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-personas.ts</code> · 0 个交互点 · 0 个 v-model · 27 个函数 · 主题 services</summary>

- 导出/顶层函数：`newId` `readPersona` `loadFromStorage` `persist` `listPersonas` `activePersona` `personaById` `sessionPersona` `legacySessionPersonaName` `setSessionPersona` `setLegacySessionPersonaName` `resolveSessionPersona` `rekeySessionPersona` `detachPersonaFromSessions` `createPersona` `updatePersona` `setPersonaEnabled` `removePersona` `selectPersona` `draftPersona` `selectDraftPersona` `resetPersonasForTest` `composePersonaPromptFor` `composePersonaPrompt` `list` `name` `body`
- 直接命令：—
- 可达命令数：11
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-projects.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 services</summary>

- 导出/顶层函数：`errorText` `sessionBelongsToProject` `pruneProjectMemories` `removeSessionFiles` `removeSessionFilesOrThrow` `cutoffSec`
- 直接命令：`delete_sessions` `list_sessions`
- 可达命令数：11
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-prompts.ts</code> · 0 个交互点 · 0 个 v-model · 16 个函数 · 主题 services</summary>

- 导出/顶层函数：`projectScopeOf` `projectPathOfScope` `newId` `nextTypeCode` `builtinsOf` `applyBuiltinEdit` `customListOf` `customEntriesOf` `orderedBuiltinsOf` `isShowable` `entriesOf` `resolvedPrompts` `sortCandidatesOf` `toBuiltinItem` `toBuiltin` `toCustom`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-queue.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 services</summary>

- 导出/顶层函数：`toOmpImages` `nextId`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-schedules.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 services</summary>

- 导出/顶层函数：`isScheduleDue`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-session-flags.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：`session_lean_list` `session_lean_set`
- 可达命令数：5
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-session-sync.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-settings.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`providerKey` `normalizeModelSelector` `serializeSettingsForPersist`
- 直接命令：`read_models_config`
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/omp-tasks.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 services</summary>

- 导出/顶层函数：`projectNameOf` `unnamedTitle` `relativeTimeKey`
- 直接命令：`list_sessions`
- 可达命令数：11
- 引用文案键数：1

</details>

<details>
<summary><code>src/stores/modules/omp-terminal.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/quota.ts</code> · 0 个交互点 · 0 个 v-model · 8 个函数 · 主题 services</summary>

- 导出/顶层函数：`quotaIntervalMs` `blankQuotaSource` `captureTemplateOf` `usableProviderCheck` `explicitDefaultQuotaProvider` `quotaDisplayMode` `seq` `isCurrent`
- 直接命令：`broadcast_quota` `quota_login_profile` `quota_query_test` `quota_sources_get` `quota_sources_set`
- 可达命令数：16
- 引用文案键数：0

</details>

<details>
<summary><code>src/stores/modules/tabs.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 services</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/desktop-activity/index.vue</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 windows</summary>

- 模板无交互点（纯展示组件）
- 直接命令：`desktop_activity_latest`
- 可达命令数：4
- 引用文案键数：1

</details>

<details>
<summary><code>src/views/desktop-pet/index.vue</code> · 1 个交互点 · 0 个 v-model · 19 个函数 · 主题 windows</summary>

- L430 `keydown` <div> 桌宠（omp.desktopPetLabel） → `onPetStageKeydown`
- 直接命令：`pet_open_menu` `pet_set` `show_main_window`
- 可达命令数：8
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/float-ball/index.vue</code> · 6 个交互点 · 0 个 v-model · 13 个函数 · 主题 windows</summary>

- L281 `keydown` <div> 面板已固定：单击球收起，双击打开主界面（omp.floatBallPinnedHint） → `onKeydown`
- L281 `mouseenter` <div> 面板已固定：单击球收起，双击打开主界面（omp.floatBallPinnedHint） → `onMouseEnter`
- L281 `mouseleave` <div> 面板已固定：单击球收起，双击打开主界面（omp.floatBallPinnedHint） → `onMouseLeave`
- L281 `click` <div> 面板已固定：单击球收起，双击打开主界面（omp.floatBallPinnedHint） → `onClick`
- L281 `dblclick` <div> 面板已固定：单击球收起，双击打开主界面（omp.floatBallPinnedHint） → `onDoubleClick`
- L281 `contextmenu` <div> 面板已固定：单击球收起，双击打开主界面（omp.floatBallPinnedHint） → `onContextMenu`
- 直接命令：`ball_enter` `ball_leave` `float_open_menu` `float_panel_pinned` `show_float_panel` `show_main_window` `toggle_float_panel_pin`
- 可达命令数：11
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/float-panel/index.vue</code> · 14 个交互点 · 0 个 v-model · 28 个函数 · 主题 windows</summary>

- L798 `mouseenter` <div> （无文案） → `onPanelEnter`
- L798 `mouseleave` <div> （无文案） → `onPanelLeave`
- L805 `click` <button> 正在刷新配额（omp.floatPanelRefreshing） → `refreshNow`
- L819 `click` <button> 收起面板（取消固定）（omp.floatPanelCollapsePinned） → `closeFloatPanel().catch(() => undefined)`
- L830 `click` <button> （无文案） → `selectedId = snapshot.providerId`
- L848 `click` <button> （无文案） → `starClick(current.providerId)`
- L880 `click` <button> 去登录（omp.quotaResetGoLogin） → `quotaLogin`
- L944 `click` <button> 重置（omp.quotaResetAction） → `runReset(win.resetType, win.label)`
- L957 `click` <button> 去登录（omp.quotaResetGoLogin） → `goLoginCapture`
- L970 `click` <button> 重置（omp.quotaResetAction） → `runMinimaxReset(minimaxCards[0])`
- L982 `click` <button> 去登录（omp.quotaResetGoLogin） → `goMinimaxLogin`
- L1003 `click` <button> 去登录（omp.quotaResetGoLogin） → `goMinimaxLogin`
- L1033 `click` <button> 去登录（omp.quotaResetGoLogin） → `goMinimaxLogin`
- L1065 `click` <button> 积分自动消耗（omp.creditFallback） → `toggleCreditFallback(!(credit?.fallbackEnabled ?? false))`
- 直接命令：`close_float_panel` `float_panel_pinned` `float_panel_reposition` `hide_float_panel` `minimax_credit_set_fallback` `minimax_credit_status` `minimax_reset_status` `minimax_reset_use` `open_login_capture` `zcode_reset_idempotency_key` `zcode_reset_status` `zcode_reset_use`
- 可达命令数：16
- 引用文案键数：39

</details>

<details>
<summary><code>src/views/settings/components/AppControlPanel.vue</code> · 4 个交互点 · 0 个 v-model · 4 个函数 · 主题 settings</summary>

- L134 `update:model-value` <MyToggle> 启用应用控制接口（omp.appControlEnabled） → `(value) => update({ enabled: Boolean(value) })`
- L147 `update:model-value` <MyToggle> 允许写操作（omp.appControlWrite） → `(value) => update({ writeEnabled: Boolean(value) })`
- L161 `update:model-value` <MyToggle> 允许系统级动作（omp.appControlAdmin） → `(value) => update({ adminEnabled: Boolean(value) })`
- L205 `click` <MyButton> 清空审计日志（omp.appControlAuditClear） → `clearAudit`
- 直接命令：`app_control_audit_clear` `app_control_audit_tail` `app_control_settings_get` `app_control_settings_set` `app_state_status`
- 可达命令数：21
- 引用文案键数：20

</details>

<details>
<summary><code>src/views/settings/components/AppearanceThemePanel.vue</code> · 5 个交互点 · 0 个 v-model · 5 个函数 · 主题 settings</summary>

- L134 `click` <MyButton> 确认（common.confirm） → `apply(theme)`
- L135 `click` <MyButton> 更新（settings.themeUpdate） → `update(theme)`
- L136 `click` <MyButton> 重命名（settings.themeRename） → `rename(theme)`
- L137 `click` <MyButton> （无文案） → `remove(theme)`
- L144 `click` <MyButton> （无文案） → `save`
- 可达命令数：4
- 引用文案键数：20

</details>

<details>
<summary><code>src/views/settings/components/AutoFallbackSection.vue</code> · 0 个交互点 · 3 个 v-model · 0 个函数 · 主题 settings</summary>

- 模板无交互点（纯展示组件）
- L31 `v-model` <MyToggle> → `fallbackEnabled`
- L39 `v-model` <el-radio-group> → `settings.modelFallbackMode`
- L51 `v-model` <MyToggle> → `settings.autoRetryRecoverOriginal`
- 可达命令数：12
- 引用文案键数：11

</details>

<details>
<summary><code>src/views/settings/components/AutoRetryPanel.vue</code> · 8 个交互点 · 6 个 v-model · 12 个函数 · 主题 settings</summary>

- L228 `keyup` <el-input> 输入错误码后回车，如 429（omp.autoRetryCodesPlaceholder） → `onAdd`
- L235 `click` <MyButton> 添加（omp.autoRetryCodesAdd） → `onAdd`
- L245 `close` <el-tag> （无文案） → `removeCode(code)`
- L265 `click` <button> （无文案） → `addPreset(preset.code)`
- L284 `keyup` <el-input> 输入关键字或正则，如 已达到 5 小时的使用上限（omp.autoRetryBlockPlaceholder） → `onAddRule`
- L290 `click` <MyButton> 添加（omp.autoRetryBlockAdd） → `onAddRule`
- L300 `close` <el-tag> （无文案） → `removeRule(rule)`
- L321 `click` <button> （无文案） → `addRule(preset.rule)`
- L212 `v-model` <MyToggle> → `settings.autoRetryEnabled`
- L219 `v-model` <MyToggle> → `settings.emptyTurnResumeEnabled`
- L228 `v-model` <el-input> → `draft`
- L284 `v-model` <el-input> → `ruleDraft`
- L340 `v-model` <MySlider> → `attempts`
- L347 `v-model` <MySlider> → `interval`
- 直接命令：`list_omp_config_entries`
- 可达命令数：14
- 引用文案键数：43

</details>

<details>
<summary><code>src/views/settings/components/AutoSwitchPanel.vue</code> · 10 个交互点 · 8 个 v-model · 11 个函数 · 主题 settings</summary>

- L230 `click` <MyButton> （无文案） → `logsOpen = true`
- L234 `click` <MyButton> （无文案） → `startCreate`
- L246 `change` <el-switch> （无文案） → `(value: string | number | boolean) => store.setRuleEnabled(rule.id, Boolean(value))`
- L256 `click` <MyButton> 立即对所有可用会话执行一次本规则（跳过触发条件，用于验证规则）（omp.autoSwitchRunHint） → `runNow(rule)`
- L267 `click` <MyButton> 编辑（omp.autoSwitchEdit） → `edit(rule)`
- L268 `click` <MyButton> 移除（omp.remove） → `removeRule(rule)`
- L324 `click` <MyButton> 保存（common.save） → `saveRule`
- L325 `click` <MyButton> 取消（common.cancel） → `cancelEdit`
- L359 `click` <MyButton> 清空记录（omp.autoSwitchClearLogs） → `store.clearLogs()`
- L362 `click` <MyButton> 关闭（common.close） → `logsOpen = false`
- L279 `v-model` <el-input> → `editing.name`
- L283 `v-model` <el-select> → `editing.kind`
- L293 `v-model` <el-time-picker> → `editing.time`
- L297 `v-model` <el-checkbox-group> → `editing.weekdays`
- L307 `v-model` <el-select> → `editing.fromSelector`
- L313 `v-model` <el-select> → `editing.toSelector`
- L320 `v-model` <el-checkbox> → `editing.switchPrimary`
- L330 `v-model` <MyDialog> → `logsOpen`
- 直接命令：`list_omp_models`
- 可达命令数：12
- 引用文案键数：49

</details>

<details>
<summary><code>src/views/settings/components/CcSafetyNetPanel.vue</code> · 4 个交互点 · 0 个 v-model · 4 个函数 · 主题 settings</summary>

- L120 `click` <MyButton> 打开管理界面（omp.ccSafetyNetOpenGui） → `openGui`
- L123 `click` <MyButton> 重新检查（omp.ccSafetyNetRefresh） → `load`
- L126 `click` <MyButton> 生成最小授权提案（omp.ccSafetyNetCreateProposal） → `createProposal`
- L135 `click` <MyButton> 复制授权命令（omp.ccSafetyNetCopyCommand） → `copyApplyCommand`
- 直接命令：`cc_safety_net_create_proposal` `cc_safety_net_open_gui` `cc_safety_net_state`
- 可达命令数：6
- 引用文案键数：20

</details>

<details>
<summary><code>src/views/settings/components/CommandsPanel.vue</code> · 6 个交互点 · 5 个 v-model · 6 个函数 · 主题 settings</summary>

- L127 `create` <ResourceListPanel> 斜杠命令（omp.settingsCommands） → `openCreate`
- L127 `refresh` <ResourceListPanel> 斜杠命令（omp.settingsCommands） → `refresh`
- L127 `toggle` <ResourceListPanel> 斜杠命令（omp.settingsCommands） → `toggle`
- L127 `remove` <ResourceListPanel> 斜杠命令（omp.settingsCommands） → `remove`
- L159 `click` <MyButton> 取消（common.cancel） → `dialogVisible = false`
- L160 `click` <MyButton> 确认（common.confirm） → `confirmSave`
- L143 `v-model` <MyDialog> → `dialogVisible`
- L146 `v-model` <MyInput> → `draft.name`
- L149 `v-model` <MyInput> → `draft.description`
- L152 `v-model` <MyInput> → `draft.argumentHint`
- L155 `v-model` <MyTextArea> → `draft.content`
- 直接命令：`delete_resource` `list_capabilities` `save_command` `set_resource_enabled`
- 可达命令数：8
- 引用文案键数：21

</details>

<details>
<summary><code>src/views/settings/components/CompactThresholdDialog.vue</code> · 13 个交互点 · 6 个 v-model · 18 个函数 · 主题 settings</summary>

- L438 `update:model-value` <MyDialog> 压缩阈值管理（omp.compactDialogTitle） → `requestClose`
- L453 `click` <MyButton> 一键补齐（omp.compactFillUncovered） → `fillUncovered`
- L492 `click` <MyButton> 恢复默认（omp.compactTiersReset） → `resetTiers`
- L496 `click` <MyButton> 把按旧分档写入的阈值改成新分档；手调过的模型保持不变。（omp.compactTiersSyncHint） → `syncTiers`
- L554 `click` <button> （无文案） → `toggleGroup(group.provider)`
- L561 `click` <span> （无文案） → `（空）`
- L562 `click` <MyButton> 整组批量调整（omp.compactBatch） → `batchOpen = batchOpen === group.provider ? '' : group.provider; expanded = group.provider`
- L577 `click` <MyButton> 应用到本组（omp.compactBatchApply） → `applyBatch`
- L578 `click` <MyButton> 改用通配规则（omp.compactWildcardApply） → `applyWildcard`
- L594 `update:model-value` <el-slider> （无文案） → `(value: unknown) => setRowPercent(row, Number(value))`
- L604 `click` <MyButton> 恢复默认（omp.compactClearRow） → `clearRow(row)`
- L623 `click` <MyButton> 取消（common.cancel） → `requestClose`
- L624 `click` <MyButton> 保存（common.save） → `save`
- L466 `v-model` <el-input-number> → `tier.percent`
- L476 `v-model` <el-input-number> → `tier.minWindow`
- L517 `v-model` <el-switch> → `idleState.enabled`
- L523 `v-model` <el-input-number> → `idleState.thresholdTokens`
- L533 `v-model` <el-input-number> → `idleState.timeoutSeconds`
- L575 `v-model` <el-slider> → `batchPercent`
- 可达命令数：6
- 引用文案键数：43

</details>

<details>
<summary><code>src/views/settings/components/ContextFilesPanel.vue</code> · 8 个交互点 · 2 个 v-model · 20 个函数 · 主题 settings</summary>

- L498 `click` <button> 新会话（omp.newSession） → `startFreshSession`
- L520 `click` <button> （无文案） → `selectSlot(slot)`
- L556 `update:model-value` <MySelect> 目标项目（omp.contextProjectLabel） → `onPickProject`
- L565 `click` <button> 选择其他文件夹…（omp.contextProjectPick） → `pickProject`
- L571 `click` <button> 复制路径（omp.contextCopyPath） → `copyPath`
- L590 `click` <MyButton> 优化提示词（omp.contextOptimizeOpen） → `optimizeOpen = true`
- L597 `click` <MyButton> 保存（common.save） → `save`
- L608 `applied` <ContextOptimizeDialog> （无文案） → `onOptimized`
- L584 `v-model` <MyTextArea> → `currentDraft`
- L608 `v-model` <ContextOptimizeDialog> → `optimizeOpen`
- 直接命令：`list_context_files` `pick_directory` `save_context_file`
- 可达命令数：25
- 引用文案键数：29

</details>

<details>
<summary><code>src/views/settings/components/ContextOptimizeDialog.vue</code> · 10 个交互点 · 1 个 v-model · 11 个函数 · 主题 settings</summary>

- L257 `click` <MyButton> 按驳回意见重新生成（omp.contextOptimizeRegenerate） → `generate`
- L266 `click` <MyButton> 应用已确认（{n}）（omp.contextOptimizeApply） → `apply`
- L292 `update:model-value` <MyTextArea> （无文案） → `(value: string) => (drafts[item.index] = value)`
- L299 `click` <MyButton> 确认（omp.contextOptimizeConfirm） → `confirmAdvice(item)`
- L302 `click` <MyButton> 驳回（omp.contextOptimizeReject） → `rejectAdvice(item)`
- L306 `update:model-value` <MyTextArea> 填写修改意见，重新生成时只针对这一段（omp.contextOptimizeFeedbackPlaceholder） → `(value: string) => setFeedback(item, value)`
- L320 `click` <MyButton> 清理旧备份（omp.contextBackupPrune） → `prune`
- L328 `click` <MyButton> 预览（omp.contextBackupPreview） → `preview(entry)`
- L331 `click` <MyButton> 回滚到此备份（omp.contextBackupRestore） → `rollback(entry)`
- L338 `click` <MyButton> 关闭（common.close） → `previewing = null`
- L252 `v-model` <MyDialog> → `open`
- 直接命令：`list_context_backups` `prune_context_backups` `read_context_backup` `restore_context_backup` `save_context_file` `snapshot_context_file`
- 可达命令数：20
- 引用文案键数：25

</details>

<details>
<summary><code>src/views/settings/components/EvolutionPanel.vue</code> · 24 个交互点 · 7 个 v-model · 31 个函数 · 主题 settings</summary>

- L645 `click` <MyButton> 扫描会话（omp.evolutionScan） → `scan`
- L648 `click` <MyButton> 生成建议（omp.evolutionDistill） → `distill()`
- L675 `click` <MyButton> 立即运行一次（omp.evolutionAutoRunNow） → `runAutoNow`
- L722 `click` <MyButton> 前往 MCP 配置（omp.evolutionOpenMcp） → `openMcpSettings`
- L730 `click` <MyButton> 生成规避规则（omp.evolutionDistillSelected） → `distill([item])`
- L738 `click` <MyButton> 永久拉黑（omp.evolutionBlock） → `blockCandidate(item.fp)`
- L781 `update:model-value` <MyTextArea> （无文案） → `(value: string) => (edited[item.id] = value)`
- L790 `click` <MyButton> 保存草案（omp.evolutionSaveDrafts） → `savePending`
- L793 `click` <MyButton> 丢弃（omp.evolutionDiscardDrafts） → `discardDrafts`
- L805 `update:model-value` <MyTextArea> （无文案） → `(value: string) => (edited[item.id] = value)`
- L812 `click` <MyButton> 接受（omp.evolutionAccept） → `apply(item.id)`
- L820 `click` <MyButton> 拒绝（omp.evolutionReject） → `reject(item.id)`
- L833 `click` <MyButton> 整理与瘦身（omp.evolutionOrganizeRules） → `organizeEvolvedRules`
- L880 `click` <MyButton> 收起证据（omp.evolutionEvidenceHide） → `toggleEvidence(item.id)`
- L887 `click` <MyButton> 升级为流规则（omp.evolutionTtsrPromote） → `openTtsrDialog(item)`
- L896 `click` <MyButton> 停用（omp.evolutionDisable） → `act('disable', item)`
- L903 `click` <MyButton> 删除（omp.evolutionDelete） → `act('delete', item)`
- L906 `click` <MyButton> 永久拉黑（omp.evolutionBlock） → `act('block', item)`
- L929 `click` <MyButton> 重新启用（omp.evolutionReenable） → `act('enable', item)`
- L937 `click` <MyButton> 删除（omp.evolutionDelete） → `act('delete', item)`
- L950 `click` <MyButton> 解除（omp.evolutionUnblock） → `unblock(entry.fp)`
- L976 `click` <MyButton> 重新回测（omp.evolutionTtsrRetest） → `retestTtsrCondition`
- L1020 `click` <MyButton> 取消（common.cancel） → `ttsrDialogOpen = false`
- L1021 `click` <MyButton> 写入流规则（omp.evolutionTtsrConfirm） → `confirmPromoteTtsr`
- L632 `v-model` <MyToggle> → `enabled`
- L668 `v-model` <MyToggle> → `autoEnabled`
- L963 `v-model` <MyDialog> → `ttsrDialogOpen`
- L975 `v-model` <MyInput> → `ttsrCondition`
- L984 `v-model` <MyInput> → `ttsrScope`
- L989 `v-model` <MyTextArea> → `ttsrBody`
- L1012 `v-model` <MyToggle> → `ttsrRemoveFromEvolved`
- 直接命令：`evolution_apply` `evolution_auto_apply` `evolution_auto_scan` `evolution_auto_state` `evolution_block` `evolution_blocklist` `evolution_delete_suggestion` `evolution_disable` `evolution_enable` `evolution_list_suggestions` `evolution_preview_ttsr` `evolution_promote_ttsr` `evolution_reject` `evolution_save_suggestions` `evolution_scan` `evolution_set_auto_enabled` `evolution_set_enabled` `evolution_status` `evolution_unblock`
- 可达命令数：34
- 引用文案键数：95

</details>

<details>
<summary><code>src/views/settings/components/ExpertLibraryDialog.vue</code> · 9 个交互点 · 3 个 v-model · 14 个函数 · 主题 settings</summary>

- L322 `update:model-value` <MyDialog> 专家角色库（omp.expertLibraryTitle） → `open = $event`
- L345 `update:model-value` <MySelect> 来源渠道（omp.expertChannel） → `switchChannel`
- L365 `click` <MyButton> 刷新（omp.expertRefresh） → `refresh`
- L383 `click` <MyButton> 装这一队（omp.expertTeamInstall） → `importTeam(runbook)`
- L402 `update:model-value` <MyCheckbox> 全选当前筛选（omp.expertSelectAll） → `(value: boolean | Array<string | number>) => toggleAll(value === true)`
- L414 `update:model-value` <MyCheckbox> （无文案） → `(value: boolean | Array<string | number>) => toggle(item, value === true)`
- L445 `click` <MyButton> 清空选择（omp.expertClearSelection） → `clearSelection`
- L446 `click` <MyButton> 导入所选（{n}）（omp.expertImportSelected） → `importSelected`
- L451 `click` <MyButton> 关闭（common.close） → `open = false`
- L332 `v-model` <MySegmented> → `mode`
- L336 `v-model` <MyInput> → `keyword`
- L353 `v-model` <MySelect> → `deptId`
- 可达命令数：13
- 引用文案键数：42

</details>

<details>
<summary><code>src/views/settings/components/FallbackChainEditor.vue</code> · 6 个交互点 · 5 个 v-model · 7 个函数 · 主题 settings</summary>

- L153 `click` <MyButton> 添加降级模型（omp.autoRetryFallbackCustomAdd） → `addModel`
- L160 `update:model-value` <MyDraggableList> （无文案） → `persist`
- L176 `click` <button> 移除（omp.autoRetryFallbackCustomRemove） → `removeModel(entry.selector)`
- L183 `close` <el-tag> （无文案） → `removeWindow(entry.selector, windowIndex)`
- L195 `click` <button> 添加时间段（omp.autoRetryFallbackWindowAdd） → `toggleWindow(entry.selector)`
- L221 `click` <MyButton> 添加时间段（omp.autoRetryFallbackWindowAdd） → `addWindow(entry.selector)`
- L141 `v-model` <el-select> → `adding`
- L201 `v-model` <el-select> → `windowFromDay`
- L203 `v-model` <el-select> → `windowToDay`
- L204 `v-model` <el-time-picker> → `windowStart`
- L213 `v-model` <el-time-picker> → `windowEnd`
- 直接命令：`list_omp_models`
- 可达命令数：12
- 引用文案键数：11

</details>

<details>
<summary><code>src/views/settings/components/HooksPanel.vue</code> · 6 个交互点 · 4 个 v-model · 6 个函数 · 主题 settings</summary>

- L121 `create` <ResourceListPanel> 钩子（omp.settingsHooks） → `openCreate`
- L121 `refresh` <ResourceListPanel> 钩子（omp.settingsHooks） → `refresh`
- L121 `toggle` <ResourceListPanel> 钩子（omp.settingsHooks） → `toggle`
- L121 `remove` <ResourceListPanel> 钩子（omp.settingsHooks） → `remove`
- L151 `click` <MyButton> 取消（common.cancel） → `dialogVisible = false`
- L152 `click` <MyButton> 确认（common.confirm） → `confirmSave`
- L137 `v-model` <MyDialog> → `dialogVisible`
- L140 `v-model` <MySelect> → `draft.hookType`
- L143 `v-model` <el-input> → `draft.tool`
- L146 `v-model` <el-input> → `draft.content`
- 直接命令：`delete_resource` `list_capabilities` `save_hook` `set_resource_enabled`
- 可达命令数：8
- 引用文案键数：20

</details>

<details>
<summary><code>src/views/settings/components/LoginCaptureDialog.vue</code> · 6 个交互点 · 6 个 v-model · 10 个函数 · 主题 settings</summary>

- L158 `update:model-value` <MyDialog> 登录抓取配置（omp.authCaptureManageTitle） → `onModelValueChange`
- L187 `click` <MyButton> 登录（omp.authCaptureStart） → `startCapture(profile)`
- L190 `click` <MyButton> 移除该供应商（omp.authCaptureRemove） → `removeRow(profile)`
- L202 `update:model-value` <el-input> 如 bigmodel_token_production（多个用逗号分隔；支持 前缀* 通配）（omp.authCaptureKeysPlaceholder） → `setKeys(profile, String($event))`
- L227 `click` <MyButton> （无文案） → `addRow`
- L234 `click` <MyButton> 保存（common.save） → `persist`
- L172 `v-model` <el-input> → `profile.label`
- L178 `v-model` <el-input> → `profile.providerId`
- L197 `v-model` <el-input> → `profile.loginUrl`
- L211 `v-model` <el-checkbox> → `profile.detectJwt`
- L212 `v-model` <el-input-number> → `profile.minLength`
- L221 `v-model` <el-input> → `profile.windowTitle`
- 直接命令：`account_token_status` `login_capture_profiles_get` `login_capture_profiles_set` `open_login_capture`
- 可达命令数：7
- 引用文案键数：22

</details>

<details>
<summary><code>src/views/settings/components/MarketAuditList.vue</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 settings</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：2

</details>

<details>
<summary><code>src/views/settings/components/MarketSourcesDialog.vue</code> · 4 个交互点 · 2 个 v-model · 4 个函数 · 主题 settings</summary>

- L103 `update:model-value` <MyCheckbox> （无文案） → `(value) => toggle(item.id, value === true)`
- L126 `click` <MyButton> 清除密钥（omp.marketSkillhubKeyClear） → `clearKey = !clearKey`
- L134 `click` <MyButton> 取消（common.cancel） → `visible = false`
- L135 `click` <MyButton> 保存（common.save） → `save`
- L97 `v-model` <MyDialog> → `visible`
- L114 `v-model` <MyInput> → `keyInput`
- 直接命令：`market_sources_get` `market_sources_set`
- 可达命令数：2
- 引用文案键数：15

</details>

<details>
<summary><code>src/views/settings/components/MarketplaceSourcesDialog.vue</code> · 12 个交互点 · 0 个 v-model · 1 个函数 · 主题 settings</summary>

- L37 `update:model-value` <MyDialog> 市场源管理（omp.pluginMarketManageTitle） → `emit('update:modelValue', $event)`
- L46 `click` <MyButton> 全部刷新（omp.pluginMarketRefreshAll） → `emit('refreshAll')`
- L59 `click` <p> （无文案） → `copyText(source.sourceUri)`
- L59 `keydown` <p> （无文案） → `copyText(source.sourceUri)`
- L59 `keydown` <p> （无文案） → `copyText(source.sourceUri)`
- L70 `click` <p> 目录清单路径未定位（omp.pluginMarketPathMissing） → `copyText(source.catalogPath)`
- L70 `keydown` <p> 目录清单路径未定位（omp.pluginMarketPathMissing） → `copyText(source.catalogPath)`
- L70 `keydown` <p> 目录清单路径未定位（omp.pluginMarketPathMissing） → `copyText(source.catalogPath)`
- L84 `click` <MyButton> 刷新此源（omp.pluginMarketRefreshOne） → `emit('refresh', source.name)`
- L87 `click` <MyButton> 启用（omp.pluginMarketEnable） → `emit('toggle-disable', source.name, !disabledNames.includes(source.name))`
- L95 `click` <MyButton> 删除（common.delete） → `emit('remove', source.name)`
- L103 `click` <MyButton> 关闭（common.close） → `emit('update:modelValue', false)`
- 可达命令数：0
- 引用文案键数：12

</details>

<details>
<summary><code>src/views/settings/components/McpMarketPanel.vue</code> · 9 个交互点 · 8 个 v-model · 7 个函数 · 主题 settings</summary>

- L230 `click` <MyButton> 刷新（omp.capRefresh） → `runSearch(1)`
- L233 `click` <MyButton> 来源管理（omp.marketSourcesButton） → `sourcesVisible = true`
- L263 `click` <MyButton> 安装（omp.marketInstall） → `openPreview(entry)`
- L269 `click` <MyButton> 加载更多（omp.marketLoadMore） → `loadMore`
- L349 `click` <MyButton> 主页（omp.marketOpenWebsite） → `openUrl(preview.website)`
- L352 `click` <MyButton> 代码仓库（omp.marketOpenRepository） → `openUrl(preview.repository)`
- L369 `click` <MyButton> 取消（common.cancel） → `previewVisible = false`
- L370 `click` <MyButton> 安装（omp.marketConfirmInstall） → `install`
- L376 `changed` <MarketSourcesDialog> （无文案） → `loadSources`
- L222 `v-model` <MySegmented> → `source`
- L223 `v-model` <MyInput> → `keyword`
- L281 `v-model` <MyDialog> → `previewVisible`
- L296 `v-model` <MyInput> → `serverName`
- L301 `v-model` <MySegmented> → `dialogScope`
- L313 `v-model` <MyInput> → `inputs[input.name]`
- L364 `v-model` <MyCheckbox> → `acceptRisky`
- L376 `v-model` <MarketSourcesDialog> → `sourcesVisible`
- 直接命令：`market_mcp_install` `market_mcp_preview` `market_mcp_search` `market_sources_get` `open_url`
- 可达命令数：6
- 引用文案键数：42

</details>

<details>
<summary><code>src/views/settings/components/McpPanel.vue</code> · 12 个交互点 · 4 个 v-model · 17 个函数 · 主题 settings</summary>

- L264 `click` <MyButton> 刷新（omp.capRefresh） → `refresh`
- L265 `click` <MyButton> 新建服务器（omp.mcpNew） → `openCreate`
- L269 `installed` <McpMarketPanel> （无文案） → `refresh`
- L280 `click` <MyButton> 新建服务器（omp.mcpNew） → `openCreate`
- L307 `change` <el-switch> 这个服务器全局已停用：先打开上面的启用开关才会参与默认加载（omp.mcpDefaultLoadDisabledHint） → `(value: string | number | boolean) => setDefaultEnabled(entry, Boolean(value))`
- L330 `change` <el-switch> （无文案） → `(value: string | number | boolean) => toggle(entry, Boolean(value))`
- L332 `click` <MyButton> 编辑（omp.mcpEdit） → `openEdit(entry)`
- L334 `click` <MyButton> 该服务器已停用，omp 不会启动它（omp.mcpProbeDisabled） → `probe(entry)`
- L342 `click` <MyButton> 重新检测并查看服务器暴露的工具契约（omp.mcpToolsHint） → `openTools(entry)`
- L350 `click` <el-button> 移除（omp.remove） → `remove(entry)`
- L357 `submit` <McpServerFormDialog> （无文案） → `submitDraft`
- L364 `refresh` <McpToolsDialog> （无文案） → `refreshTools`
- L259 `v-model` <MySegmented> → `view`
- L263 `v-model` <el-input> → `keyword`
- L357 `v-model` <McpServerFormDialog> → `formVisible`
- L364 `v-model` <McpToolsDialog> → `toolsVisible`
- 直接命令：`delete_mcp_server` `list_capabilities` `probe_mcp_server` `save_mcp_server` `set_mcp_enabled`
- 可达命令数：16
- 引用文案键数：33

</details>

<details>
<summary><code>src/views/settings/components/McpServerFormDialog.vue</code> · 3 个交互点 · 7 个 v-model · 3 个函数 · 主题 settings</summary>

- L109 `update:model-value` <MyDialog> （无文案） → `emit('update:modelValue', $event)`
- L150 `click` <MyButton> 取消（common.cancel） → `close`
- L151 `click` <MyButton> 确认（common.confirm） → `submit`
- L112 `v-model` <el-input> → `draft.name`
- L116 `v-model` <el-radio-group> → `draft.transport`
- L123 `v-model` <el-radio-group> → `draft.scope`
- L134 `v-model` <el-input> → `draft.command`
- L137 `v-model` <el-input> → `draft.args`
- L141 `v-model` <el-input> → `draft.url`
- L144 `v-model` <el-input> → `draft.env`
- 可达命令数：0
- 引用文案键数：27

</details>

<details>
<summary><code>src/views/settings/components/McpToolsDialog.vue</code> · 3 个交互点 · 0 个 v-model · 2 个函数 · 主题 settings</summary>

- L39 `update:model-value` <MyDialog> {name} · 工具清单（omp.mcpToolsTitle） → `emit('update:modelValue', $event)`
- L92 `click` <MyButton> 刷新（omp.capRefresh） → `emit('refresh')`
- L93 `click` <MyButton> 关闭（common.close） → `emit('update:modelValue', false)`
- 可达命令数：0
- 引用文案键数：15

</details>

<details>
<summary><code>src/views/settings/components/ModelsPanel.vue</code> · 52 个交互点 · 30 个 v-model · 89 个函数 · 主题 settings</summary>

- L2114 `click` <MyButton> （无文案） → `openImportDialog`
- L2118 `click` <MyButton> 导出配置（omp.modelExport） → `exportConfig`
- L2121 `click` <MyButton> 订阅登录（omp.settingsLogin） → `loginOpen = true`
- L2125 `click` <MyButton> 配额管理（omp.quotaQuery） → `openQuotaDialog(selection.id, activeProviderName || selection.id)`
- L2136 `click` <MyButton> （无文案） → `openCompactDialog`
- L2140 `click` <MyButton> （无文案） → `startNewProvider`
- L2154 `click` <MyButton> 查看并清理（omp.refConflictReview） → `openReferenceRepair`
- L2171 `click` <button> （无文案） → `openPresetDialog`
- L2175 `click` <button> （无文案） → `startNewProvider`
- L2182 `update:model-value` <MyDraggableList> （无文案） → `onProviderReorder`
- L2190 `click` <article> （无文案） → `selectProvider(entry.kind, entry.id)`
- L2199 `click` <button> （无文案） → `selectProvider(entry.kind, entry.id)`
- L2236 `click` <button> 需先开启配额查询才能设为默认供应商（omp.quotaPrimaryNeedQuota） → `setPrimaryQuotaProvider(entry)`
- L2255 `click` <button> （无文案） → `openQuotaDialog(entry.id, entry.alias)`
- L2266 `click` <button> （无文案） → `toggleProvider(entry)`
- L2279 `click` <button> 删除供应商（omp.providerDelete） → `removeEntry(entry)`
- L2295 `click` <button> 已移除 {n} 个（omp.providerHiddenCount） → `restoreHidden`
- L2300 `mousedown` <div> 拖动调整供应商栏宽度（omp.providerListResize） → `startProviderResize`
- L2300 `keydown` <div> 拖动调整供应商栏宽度（omp.providerListResize） → `onProviderResizerKeydown`
- L2300 `dblclick` <div> 拖动调整供应商栏宽度（omp.providerListResize） → `resetProviderWidth`
- L2325 `click` <MyButton> 连接测试（omp.modelTest） → `testConnection`
- L2335 `click` <MyButton> （无文案） → `enrichDraftModels`
- L2346 `click` <MyButton> （无文案） → `convertToCustom(activeProviderId)`
- L2355 `click` <el-button> 移除（omp.remove） → `removeProvider(activeProviderId)`
- L2498 `click` <MyButton> （无文案） → `startMinimaxLogin`
- L2502 `click` <MyButton> （无文案） → `minimaxOauth.refresh()`
- L2522 `click` <MyButton> （无文案） → `recheckZaiAuth(true)`
- L2526 `click` <MyButton> （无文案） → `zaiLoginOpen = true`
- L2545 `click` <MyButton> （无文案） → `startAccountLogin`
- L2568 `click` <MyButton> （无文案） → `pullModels`
- L2578 `click` <MyButton> （无文案） → `addDraftModel`
- L2582 `click` <MyButton> 保存（common.save） → `saveProvider`
- L2600 `update:model-value` <MyDraggableList> （无文案） → `onModelReorder`
- L2625 `change` <el-input-number> 上下文长度（omp.modelContextWindow） → `(value: number | undefined) => { row.contextWindow = value ?? 0 }`
- L2635 `change` <el-input-number> 最大输出（omp.modelMaxOutput） → `(value: number | undefined) => { row.maxTokens = value ?? 0 }`
- L2679 `click` <el-button> 修改（omp.modelEdit） → `openModelEdit(index)`
- L2680 `click` <el-button> 移除（omp.remove） → `removeDraftModel(index)`
- L2756 `update:model-value` <el-select> 默认思考强度（omp.modelThinkingDefault） → `(value: unknown) => setCatalogThinkingLevel(row, value)`
- L2781 `authenticated` <ProviderLoginDialog> （无文案） → `handleProviderAuthenticated`
- L2784 `granted` <ZaiLoginDialog> （无文案） → `handleZaiLoginGranted`
- L2787 `save` <QuotaQueryDialog> （无文案） → `saveQuotaSource`
- L2820 `click` <button> （无文案） → `presetRegion = item.value`
- L2840 `click` <MyButton> 合并模型（omp.presetMerge） → `importPreset(preset)`
- L2851 `click` <button> 获取 API Key（omp.presetsConsole） → `openConsole(preset)`
- L2874 `click` <MyButton> 直接导入（omp.importDirect） → `runToolImport(item.source, item.fileOnly)`
- L2882 `click` <MyButton> 选择文件（omp.importPickFile） → `runToolImport(item.source, true)`
- L2895 `click` <MyButton> 导入（omp.importAdopt） → `adoptImported(provider)`
- L2918 `change` <el-checkbox> 全选（omp.pullSelectAll） → `(checked: boolean | string | number) => togglePullVisible(Boolean(checked))`
- L2940 `click` <MyButton> 取消（common.cancel） → `pullOpen = false`
- L2941 `click` <MyButton> 导入所选（{n}）（omp.pullImportSelected） → `importPulledModels`
- L3008 `click` <MyButton> 取消（common.cancel） → `modelEdit.open = false`
- L3009 `click` <MyButton> 保存（common.save） → `saveModelEdit`
- L2374 `v-model` <el-input> → `draft.id`
- L2389 `v-model` <el-input> → `draft.alias`
- L2402 `v-model` <el-select> → `draft.api`
- L2417 `v-model` <el-input> → `draft.baseUrl`
- L2437 `v-model` <el-input> → `draft.apiKey`
- L2450 `v-model` <el-select> → `zcodeChannel`
- L2469 `v-model` <el-select> → `minimaxChannel`
- L2611 `v-model` <el-input> → `row.id`
- L2618 `v-model` <el-input> → `row.name`
- L2781 `v-model` <ProviderLoginDialog> → `loginOpen`
- L2784 `v-model` <ZaiLoginDialog> → `zaiLoginOpen`
- L2787 `v-model` <QuotaQueryDialog> → `quotaOpen`
- L2795 `v-model` <CompactThresholdDialog> → `compactOpen`
- L2802 `v-model` <MyDialog> → `presetOpen`
- L2811 `v-model` <el-input> → `presetKeyword`
- L2867 `v-model` <MyDialog> → `importOpen`
- L2903 `v-model` <MyDialog> → `pullOpen`
- L2908 `v-model` <el-input> → `pullQuery`
- L2929 `v-model` <el-checkbox-group> → `pullSelected`
- L2948 `v-model` <MyDialog> → `modelEdit.open`
- L2952 `v-model` <el-input> → `modelEdit.id`
- L2956 `v-model` <el-input> → `modelEdit.name`
- L2960 `v-model` <el-input-number> → `modelEdit.contextWindow`
- L2964 `v-model` <el-input-number> → `modelEdit.maxTokens`
- L2968 `v-model` <el-select> → `modelEdit.outputApi`
- L2984 `v-model` <el-checkbox> → `modelEdit.reasoning`
- L2985 `v-model` <el-checkbox> → `modelEdit.images`
- L2986 `v-model` <el-checkbox> → `modelEdit.tools`
- L2987 `v-model` <el-checkbox> → `modelEdit.setDefault`
- L2992 `v-model` <el-select> → `modelEdit.thinkingLevel`
- 直接命令：`delete_models_provider` `export_models_config` `import_provider_config` `list_provider_models` `lookup_model_metadata` `open_url` `read_models_config` `save_models_provider` `test_provider_connection` `zai_auth_status` `zcode_proxy_info`
- 可达命令数：53
- 引用文案键数：183

</details>

<details>
<summary><code>src/views/settings/components/OmpConfigBrowser.vue</code> · 10 个交互点 · 4 个 v-model · 12 个函数 · 主题 settings</summary>

- L239 `click` <MyButton> 重新读取（omp.configReload） → `load`
- L242 `click` <MyButton> 保存改动（omp.configSaveEntries） → `save`
- L252 `update:model-value` <MyCollapse> （无文案） → `(value: unknown) => (expanded = value as string[])`
- L278 `update:model-value` <MyToggle> （无文案） → `(value: boolean | string | number) => setValue(entry, value ? 'true' : 'false')`
- L285 `update:model-value` <MyNumberField> （无文案） → `(value: number | null) => setValue(entry, value === undefined || value === null ? '' : String(val…`
- L294 `update:model-value` <MySelect> （无文案） → `(value: unknown) => setValue(entry, (value as string) ?? '')`
- L304 `update:model-value` <MySelect> （无文案） → `(value: unknown) => setArrayItems(entry, value as string[])`
- L317 `update:model-value` <MyTextArea> （无文案） → `(value: string) => setValue(entry, value)`
- L329 `update:model-value` <MyInput> （无文案） → `(value: string) => setValue(entry, value)`
- L338 `click` <MyButton> 重置（omp.configResetItem） → `resetRow(entry)`
- L224 `v-model` <MyInput> → `keyword`
- L225 `v-model` <MySelect> → `groupFilter`
- L233 `v-model` <MyCheckbox> → `onlyChanged`
- L234 `v-model` <MyCheckbox> → `capabilityOnly`
- 直接命令：`list_omp_config_entries` `save_omp_config_entries`
- 可达命令数：6
- 引用文案键数：18

</details>

<details>
<summary><code>src/views/settings/components/OmpConfigPanel.vue</code> · 14 个交互点 · 15 个 v-model · 11 个函数 · 主题 settings</summary>

- L344 `click` <MyButton> 重新读取（omp.configReload） → `load`
- L347 `click` <MyButton> 保存配置（omp.configSave） → `save`
- L360 `click` <MyButton> 打开目录（omp.configOpenFolder） → `openTarget('explorer')`
- L363 `click` <MyButton> VS Code（omp.configOpenVscode） → `openTarget('vscode')`
- L411 `click` <el-button> 移除（omp.remove） → `removeRole(index)`
- L414 `click` <MyButton> 添加角色（omp.configAddRole） → `addRole`
- L494 `update:model-value` <el-switch> （无文案） → `setUpdateAuto`
- L544 `update:model-value` <el-switch> （无文案） → `hindsightGlobalScope = $event`
- L552 `update:model-value` <el-switch> （无文案） → `btwInject = $event`
- L560 `update:model-value` <el-switch> （无文案） → `composerPredictionAlternatives = $event`
- L574 `update:model-value` <el-switch> （无文案） → `(value: boolean) => { webSearchEnabled = value; webSearchEnabledDirty = true }`
- L585 `saved` <OmpConfigBrowser> （无文案） → `onBrowserSaved`
- L591 `click` <MyButton> 在终端查看（omp.configRunList） → `runConfigList`
- L599 `click` <MyButton> 保存 YAML（omp.configSaveRaw） → `saveRaw`
- L386 `v-model` <el-select> → `modelRoleStorage`
- L393 `v-model` <el-select> → `row.role`
- L396 `v-model` <el-select> → `row.selector`
- L423 `v-model` <el-input> → `themeDark`
- L429 `v-model` <el-input> → `themeLight`
- L435 `v-model` <el-select> → `symbolPreset`
- L447 `v-model` <el-select> → `memoryBackend`
- L455 `v-model` <el-select> → `approvalMode`
- L466 `v-model` <el-select> → `marketplaceAutoUpdate`
- L480 `v-model` <el-switch> → `startupQuiet`
- L486 `v-model` <el-switch> → `startupShowSplash`
- L507 `v-model` <MyNumberField> → `taskMaxConcurrency`
- L523 `v-model` <el-select> → `taskPerCallModel`
- L533 `v-model` <el-select> → `taskMaxEffort`
- L597 `v-model` <el-input> → `rawDraft`
- 直接命令：`list_omp_models` `open_in_app` `read_omp_config` `save_omp_config` `write_omp_config_raw`
- 可达命令数：11
- 引用文案键数：60

</details>

<details>
<summary><code>src/views/settings/components/OmpGcPanel.vue</code> · 5 个交互点 · 0 个 v-model · 3 个函数 · 主题 settings</summary>

- L127 `update:model-value` <MyCheckbox> （无文案） → `(value: unknown) => toggle(flag, value === true)`
- L144 `click` <MyButton> 预览（omp.gcPreview） → `run(false)`
- L151 `click` <MyButton> 执行清理（omp.gcApply） → `run(true)`
- L158 `update:model-value` <MyDialog> 执行存储回收（omp.gcApplyTitle） → `(value: boolean) => { if (!value) mode = null }`
- L174 `click` <MyButton> 关闭（common.close） → `mode = null`
- 直接命令：`omp_gc_apply` `omp_gc_preview`
- 可达命令数：2
- 引用文案键数：15

</details>

<details>
<summary><code>src/views/settings/components/PersonasPanel.vue</code> · 15 个交互点 · 12 个 v-model · 18 个函数 · 主题 settings</summary>

- L412 `click` <MyButton> （无文案） → `openMarket`
- L416 `click` <MyButton> （无文案） → `openAdd`
- L431 `click` <button> 编辑人格（omp.personaEdit） → `openEdit(item)`
- L448 `command` <MyDropdown> （无文案） → `(command: MyDropdownItem) => onCardCommand(item, command)`
- L471 `update:model-value` <MyToggle> 启用人格（omp.personaEnabled） → `(value: boolean | string | number) => setPersonaEnabled(item.id, Boolean(value))`
- L486 `click` <MyButton> （无文案） → `openAdd`
- L490 `click` <MyButton> （无文案） → `openMarket`
- L515 `click` <MyButton> 取消（common.cancel） → `addOpen = false`
- L516 `click` <MyButton> 保存（common.save） → `confirmAdd`
- L535 `click` <MyButton> 取消（common.cancel） → `editOpen = false`
- L536 `click` <MyButton> 保存（common.save） → `confirmEdit`
- L551 `update:model-value` <MySelect> 来源渠道（omp.personaMarketChannel） → `(value: unknown) => switchChannel(String(value))`
- L564 `click` <MyButton> 刷新（omp.personaMarketRefresh） → `refreshMarket`
- L589 `click` <MyButton> 导入团队（omp.personaMarketImportTeam） → `importExpert(expert)`
- L604 `click` <MyButton> 关闭（common.close） → `marketOpen = false`
- L404 `v-model` <MyInput> → `keyword`
- L499 `v-model` <MyDialog> → `addOpen`
- L502 `v-model` <MyInput> → `addDraft.name`
- L506 `v-model` <MyInput> → `addDraft.summary`
- L510 `v-model` <MyTextArea> → `addDraft.body`
- L521 `v-model` <MyDialog> → `editOpen`
- L524 `v-model` <MyInput> → `editDraft.name`
- L528 `v-model` <MyInput> → `editDraft.summary`
- L532 `v-model` <MyTextArea> → `editDraft.body`
- L541 `v-model` <MyDialog> → `marketOpen`
- L543 `v-model` <MyInput> → `marketKeyword`
- L559 `v-model` <MySelect> → `marketCategory`
- 可达命令数：13
- 引用文案键数：65

</details>

<details>
<summary><code>src/views/settings/components/PetBrowser.vue</code> · 8 个交互点 · 2 个 v-model · 14 个函数 · 主题 settings</summary>

- L287 `update:model-value` <MyDialog> 宠物管理（omp.petBrowserTitle） → `modelValue = $event`
- L308 `click` <MyButton> 切换随机（omp.petBrowserRandomBtn） → `pickRandom`
- L319 `keyup` <MyInput> 粘贴宠物页链接，如 https://petdex.dev/pet/boba（omp.petBrowserImportPlaceholder） → `importPet`
- L327 `click` <MyButton> 导入（omp.petBrowserImport） → `importPet`
- L330 `click` <MyButton> 打开 petdex 网站（omp.petBrowserSite） → `openSite`
- L341 `click` <MyButton> 选择宠物文件夹（omp.petBrowserLocalBtn） → `importLocal`
- L377 `click` <MyButton> 使用（omp.petBrowserApply） → `useCached(entry)`
- L380 `click` <MyButton> 删除（omp.petBrowserRemove） → `removeEntry(entry)`
- L319 `v-model` <MyInput> → `importSlug`
- L356 `v-model` <MyInput> → `libraryKeyword`
- 直接命令：`open_url` `pick_directory`
- 可达命令数：7
- 引用文案键数：33

</details>

<details>
<summary><code>src/views/settings/components/PluginDetailDialog.vue</code> · 5 个交互点 · 0 个 v-model · 1 个函数 · 主题 settings</summary>

- L156 `update:model-value` <MyDialog> （无文案） → `emit('update:modelValue', $event)`
- L178 `change` <el-switch> （无文案） → `(value: string | number | boolean) => plugin && emit('toggle-enabled', plugin.name, Boolean(value))`
- L202 `change` <el-switch> （无文案） → `(value: string | number | boolean) => toggleFeature(name, Boolean(value))`
- L231 `click` <MyButton> 重扫（omp.securityRescanShort） → `emit('rescan', plugin.name, plugin.name)`
- L244 `click` <MyButton> 关闭（common.close） → `emit('update:modelValue', false)`
- 直接命令：`plugin_features` `plugin_set_features`
- 可达命令数：2
- 引用文案键数：26

</details>

<details>
<summary><code>src/views/settings/components/PluginsPanel.vue</code> · 93 个交互点 · 33 个 v-model · 101 个函数 · 主题 settings</summary>

- L2140 `input` <el-input> 搜索市场插件…（omp.pluginSearchMarket） → `npmSource === 'npm' && scheduleNpmSearch()`
- L2149 `click` <MyButton> 刷新（omp.pluginRefresh） → `refreshWithUpdates`
- L2152 `click` <MyButton> 体检（omp.pluginDoctor） → `runDoctor(false)`
- L2155 `click` <MyButton> 自定义安装（omp.pluginCustomInstall） → `openInstall`
- L2162 `click` <button> 已安装（omp.pluginTabInstalled） → `view = 'installed'`
- L2165 `click` <button> 插件市场（omp.pluginTabMarket） → `view = 'market'`
- L2168 `click` <button> 安全（omp.pluginTabSecurity） → `view = 'security'`
- L2181 `click` <button> 扫描进度 {done}/{total}（omp.securityScanProgress） → `scanProgressCollapsed ? openScanProgress() : collapseScanProgress()`
- L2201 `click` <MyButton> 插件市场（omp.pluginTabMarket） → `view = 'market'`
- L2202 `click` <MyButton> 自定义安装（omp.pluginCustomInstall） → `openInstall`
- L2243 `change` <el-switch> （无文案） → `(value: string | number | boolean) => togglePlugin(entry.name, Boolean(value))`
- L2249 `click` <MyButton> 升级（omp.pluginUpgrade） → `upgradePlugin(entry.name)`
- L2257 `click` <MyButton> 详情（omp.pluginDetail） → `openPluginDetail(npmDetailOf(entry))`
- L2260 `click` <MyButton> 卸载（omp.pluginUninstall） → `removePluginEntry(entry.name)`
- L2300 `change` <el-switch> （无文案） → `(value: string | number | boolean) => togglePlugin(entry.id, Boolean(value), scopeOf(entry))`
- L2306 `click` <MyButton> 升级（omp.pluginUpgrade） → `upgradePlugin(entry.id, scopeOf(entry))`
- L2314 `click` <MyButton> 详情（omp.pluginDetail） → `openPluginDetail(marketDetailOf(entry))`
- L2317 `click` <MyButton> 卸载（omp.pluginUninstall） → `removePluginEntry(entry.id, scopeOf(entry))`
- L2330 `click` <MyButton> 升级全部（omp.pluginUpgradeAll） → `upgradeAllPlugins`
- L2348 `click` <button> omp 市场（omp.pluginMarketSourceOmp） → `switchNpmSource('omp')`
- L2356 `click` <button> npm 市场（omp.pluginMarketSourceNpm） → `switchNpmSource('npm')`
- L2371 `update:model-value` <MySelect> （无文案） → `loadMarketPlugins`
- L2373 `click` <MyButton> 市场源（omp.pluginMarketSources） → `sourcesVisible = true`
- L2376 `click` <MyButton> 添加市场（omp.pluginAddMarket） → `marketAddVisible = true`
- L2379 `click` <MyButton> 恢复推荐源（omp.pluginMarketRestore） → `restoreRecommendedSources`
- L2382 `click` <MyButton> 项目推荐（omp.pluginRecommend） → `openRecommend`
- L2385 `click` <MyButton> 推荐清单（omp.pluginManageCatalog） → `catalogVisible = true`
- L2392 `click` <MyButton> 添加市场（omp.pluginAddMarket） → `marketAddVisible = true`
- L2417 `click` <a> 主页（omp.pluginHomepage） → `openHomepage(entry.homepage)`
- L2427 `update:model-value` <MySelect> （无文案） → `(value: unknown) => (marketInstallScope = value === 'project' ? 'project' : 'user')`
- L2433 `click` <MyButton> 安装（omp.pluginInstall） → `installFromMarket(entry)`
- L2445 `update:model-value` <MySelect> （无文案） → `loadNpmPackages`
- L2449 `click` <MyButton> 刷新（omp.pluginRefresh） → `loadNpmPackages`
- L2454 `click` <MyButton> 译文由你的模型生成，按「包名 + 版本」缓存；英文原文悬停可见（omp.pluginNpmTranslateHint） → `translateVisibleNpm`
- L2474 `click` <MyButton> 刷新（omp.pluginRefresh） → `loadNpmPackages`
- L2483 `scroll` <div> （无文案） → `onNpmScroll`
- L2510 `click` <a> 主页（omp.pluginHomepage） → `openHomepage(row.entry.homepage)`
- L2516 `click` <MyButton> 详情（omp.pluginDetail） → `openNpmDetail(row.entry.name)`
- L2520 `click` <MyButton> 安装（omp.pluginInstall） → `installNpmPackage(row.entry)`
- L2530 `click` <MyButton> 加载更多（omp.pluginNpmLoadMore） → `loadMoreNpmPackages`
- L2579 `click` <a> 主页（omp.pluginHomepage） → `openHomepage(npmDetail.homepage)`
- L2584 `click` <MyButton> 关闭（common.close） → `npmDetailVisible = false`
- L2606 `click` <MyButton> 安装（omp.pluginInstall） → `installRecommendedPlugin(item.target)`
- L2618 `click` <MyButton> 扫描全部未过检（omp.securityScanAll） → `scanAllPending(false)`
- L2656 `click` <MyButton> 扫描（omp.securityScan） → `scanOne(item)`
- L2663 `click` <MyButton> 校验内容（omp.sourceVerify） → `runSourceVerify(item)`
- L2671 `click` <MyButton> 详情（omp.securityFindings） → `openSecurityFindings(item)`
- L2687 `click` <MyButton> 全部放出（omp.securityReleaseAll） → `releaseAllBlacklisted`
- L2711 `click` <MyButton> AI 修复（omp.securityAiRepair） → `runAiRepair(entry)`
- L2714 `click` <MyButton> 修复（omp.securityRepair） → `openRepair(entry)`
- L2717 `click` <MyButton> 放出（omp.securityRelease） → `releaseSkillEntry(entry)`
- L2728 `click` <MyButton> 收起（omp.securityScanCollapse） → `sourceAuditVisible = !sourceAuditVisible`
- L2745 `click` <MyButton> 审查中…（omp.sourceAuditing） → `runSourceAudit`
- L2783 `keyup` <el-input> npm 包名 / github:user/repo / ./本地路径 / name{'@'}marketplace（omp.pluginInstallTargetPlaceholder） → `performInstall(installTarget, installScope, installForce)`
- L2797 `click` <MyButton> 取消（common.cancel） → `installVisible = false`
- L2798 `click` <MyButton> 确认（common.confirm） → `performInstall(installTarget, installScope, installForce)`
- L2827 `refresh-all` <MarketplaceSourcesDialog> （无文案） → `refreshMarket()`
- L2827 `refresh` <MarketplaceSourcesDialog> （无文案） → `refreshMarket($event)`
- L2827 `remove` <MarketplaceSourcesDialog> （无文案） → `removeMarket($event)`
- L2827 `toggle-disable` <MarketplaceSourcesDialog> （无文案） → `toggleMarketDisabled`
- L2839 `rescan` <PluginDetailDialog> （无文案） → `(pluginId: string, name: string) => runScan(pluginId, name)`
- L2839 `toggle-enabled` <PluginDetailDialog> （无文案） → `(name: string, enabled: boolean) => togglePlugin(name, enabled, detailPlugin?.scope)`
- L2854 `click` <MyButton> 关闭（common.close） → `errorDetail.visible = false`
- L2855 `click` <MyButton> 复制输出（omp.commandFailedCopy） → `copyErrorDetail`
- L2860 `update:model-value` <MyDialog> 发现用途相近的插件（omp.pluginSimilarTitle） → `similarInstall = null`
- L2878 `click` <MyButton> 取消（common.cancel） → `similarInstall = null`
- L2879 `click` <MyButton> 仍要安装（omp.pluginSimilarContinue） → `proceedInstallDespiteSimilar`
- L2880 `click` <MyButton> 禁用相似插件并安装（omp.pluginSimilarReplace） → `replaceSimilarAndInstall`
- L2888 `keyup` <el-input> 例如 anthropics/claude-plugins-official（omp.pluginMarketSourcePlaceholder） → `submitMarketAdd`
- L2897 `click` <button> （无文案） → `marketSourceInput = item.source`
- L2910 `click` <MyButton> 取消（common.cancel） → `marketAddVisible = false`
- L2911 `click` <MyButton> 确认（common.confirm） → `submitMarketAdd`
- L2931 `click` <MyButton> 关闭（common.close） → `doctorVisible = false`
- L2932 `click` <MyButton> 尝试自动修复（omp.pluginDoctorFix） → `runDoctor(true)`
- L2963 `click` <MyButton> 关闭（common.close） → `findingsVisible = false`
- L2972 `click` <MyButton> 关闭（common.close） → `repairVisible = false`
- L2973 `click` <MyButton> 复制提示词（omp.securityRepairCopy） → `copyRepairText`
- L3005 `click` <MyButton> 回退（omp.securityRepairRollback） → `rollbackAiRepair`
- L3008 `click` <MyButton> 关闭（common.close） → `aiRepairResult.visible = false`
- L3009 `click` <MyButton> 重新扫描（omp.securityRepairRescan） → `rescanAfterAiRepair`
- L3022 `keyup` <el-input> 或输入项目路径…（omp.pluginRecommendManual） → `analyzeProject`
- L3029 `click` <MyButton> 分析（omp.pluginRecommendAnalyze） → `analyzeProject`
- L3049 `change` <el-checkbox> （无文案） → `toggleRecommendChecked(match.entry.id)`
- L3072 `click` <MyButton> 取消（common.cancel） → `recommendVisible = false`
- L3073 `click` <MyButton> 安装选中（{n}）（omp.pluginRecommendInstall） → `installRecommended`
- L3111 `click` <MyButton> 编辑（omp.catalogEdit） → `openEditEntry(row)`
- L3114 `click` <MyButton> 恢复（omp.catalogRestore） → `toggleCatalogHidden(row)`
- L3117 `click` <MyButton> 删除（omp.catalogDelete） → `removeCustomEntry(row)`
- L3124 `click` <MyButton> 关闭（common.close） → `catalogVisible = false`
- L3125 `click` <MyButton> 添加自定义条目（omp.catalogAdd） → `openEditEntry()`
- L3139 `click` <button> 收起（omp.securityScanCollapse） → `collapseScanProgress`
- L3192 `click` <MyButton> 取消（common.cancel） → `editVisible = false`
- L3193 `click` <MyButton> 确认（common.confirm） → `saveEditEntry`
- L2132 `v-model` <el-input> → `keyword`
- L2140 `v-model` <el-input> → `marketKeyword`
- L2371 `v-model` <MySelect> → `activeMarket`
- L2372 `v-model` <MySelect> → `marketCategory`
- L2445 `v-model` <MySelect> → `npmType`
- L2448 `v-model` <MySelect> → `npmSort`
- L2537 `v-model` <MyDialog> → `npmDetailVisible`
- L2735 `v-model` <el-input> → `sourceAuditPluginId`
- L2740 `v-model` <el-input> → `sourceAuditDir`
- L2780 `v-model` <MyDialog> → `installVisible`
- L2783 `v-model` <el-input> → `installTarget`
- L2790 `v-model` <MySelect> → `installScope`
- L2793 `v-model` <el-switch> → `installForce`
- L2827 `v-model` <MarketplaceSourcesDialog> → `sourcesVisible`
- L2839 `v-model` <PluginDetailDialog> → `detailPluginVisible`
- L2851 `v-model` <MyDialog> → `errorDetail.visible`
- L2885 `v-model` <MyDialog> → `marketAddVisible`
- L2888 `v-model` <el-input> → `marketSourceInput`
- L2916 `v-model` <MyDialog> → `doctorVisible`
- L2939 `v-model` <MyDialog> → `findingsVisible`
- L2968 `v-model` <MyDialog> → `repairVisible`
- L2978 `v-model` <MyDialog> → `aiRepairResult.visible`
- L3014 `v-model` <MyDialog> → `recommendVisible`
- L3016 `v-model` <MySelect> → `recommendProject`
- L3022 `v-model` <el-input> → `recommendManualPath`
- L3085 `v-model` <MyDialog> → `catalogVisible`
- L3087 `v-model` <MySelect> → `catalogCategory`
- L3088 `v-model` <el-input> → `catalogKeyword`
- L3166 `v-model` <MyDialog> → `editVisible`
- L3175 `v-model` <el-input> → `editDraft.installTarget`
- L3178 `v-model` <el-input> → `editDraft.skill`
- L3181 `v-model` <el-checkbox-group> → `editDraft.categories`
- L3188 `v-model` <el-input> → `editDraft.summary`
- 直接命令：`list_marketplace_plugins` `list_plugin_marketplaces` `list_plugins` `npm_descriptions_translate` `npm_translations_get` `open_url` `plugin_install` `plugin_marketplace_add` `plugin_marketplace_remove` `plugin_marketplace_update` `plugin_set_enabled` `plugin_source_audit` `plugin_source_verify` `plugin_uninstall` `plugin_upgrade` `project_stack_analyze` `skill_catalog_get_patch` `skill_catalog_set_patch` `skill_repair_rollback` `skill_repair_run` `skill_security_release` `skill_security_repair_prompt` `skill_security_scan_plugin` `skill_security_state`
- 可达命令数：41
- 引用文案键数：277

</details>

<details>
<summary><code>src/views/settings/components/ProjectsPanel.vue</code> · 10 个交互点 · 4 个 v-model · 10 个函数 · 主题 settings</summary>

- L226 `click` <MyButton> （无文案） → `createProject`
- L248 `click` <MyButton> 打开目录（omp.projectDirsOpen） → `openDir(row.path)`
- L252 `click` <MyButton> 编辑项目（omp.projectsEdit） → `openEditor(row.path)`
- L255 `click` <MyButton> 归档项目（omp.menuArchiveProject） → `archiveProject(row)`
- L260 `click` <MyButton> 恢复项目（omp.projectsRestore） → `restoreProject(row.path)`
- L263 `click` <MyButton> 彻底删除（omp.recycleDeleteForever） → `deleteForever(row)`
- L273 `confirm` <MyDialog> 编辑项目（omp.projectsEdit） → `saveEditor`
- L296 `keyup` <MyInput> 输入标签后回车（omp.projectsTagPlaceholder） → `addTag`
- L302 `click` <MyButton> 添加（omp.projectsTagAdd） → `addTag`
- L307 `close` <MyTag> （无文案） → `removeTag(tag)`
- L273 `v-model` <MyDialog> → `editor.open`
- L284 `v-model` <MyInput> → `editor.name`
- L290 `v-model` <MySelect> → `editor.type`
- L296 `v-model` <MyInput> → `editor.tagDraft`
- 直接命令：`open_in_app` `pick_directory`
- 可达命令数：13
- 引用文案键数：35

</details>

<details>
<summary><code>src/views/settings/components/PromptsPanel.vue</code> · 18 个交互点 · 9 个 v-model · 21 个函数 · 主题 settings</summary>

- L389 `click` <MyButton> （无文案） → `openTypeManage`
- L393 `click` <MyButton> （无文案） → `openSort`
- L397 `click` <MyButton> （无文案） → `openAdd`
- L413 `update:model-value` <MyToggle> 启用停用提示词 {name}（omp.promptToggleAria） → `(value: unknown) => onRowToggle(row, value)`
- L420 `click` <button> （无文案） → `toggleRow(row.key)`
- L435 `update:model-value` <MyInput> 提示词名称（omp.promptLabelPlaceholder） → `(value: unknown) => onRowLabel(row, value)`
- L442 `update:model-value` <MyTextArea> 提示词内容（点击后回填到输入框）（omp.promptTextPlaceholder） → `(value: unknown) => onRowPrompt(row, value)`
- L449 `click` <button> 删除（omp.promptDelete） → `store.removeEntry(row.scope, row.id)`
- L487 `click` <MyButton> 取消（common.cancel） → `addOpen = false`
- L488 `click` <MyButton> 保存（common.save） → `confirmAdd`
- L499 `click` <button> 删除业务类型（omp.promptTypeDelete） → `removeType(type)`
- L505 `keydown` <MyInput> 新业务类型名称（omp.promptTypeNamePlaceholder） → `addType`
- L506 `click` <MyButton> （无文案） → `addType`
- L512 `click` <MyButton> 取消（common.cancel） → `typeManageOpen = false`
- L513 `click` <MyButton> 保存（common.save） → `applyTypeNames`
- L520 `update:model-value` <MyDraggableList> （无文案） → `onSortReorder`
- L536 `click` <MyButton> 取消（common.cancel） → `sortOpen = false`
- L537 `click` <MyButton> 保存（common.save） → `saveSort`
- L387 `v-model` <MySelect> → `scope`
- L467 `v-model` <MyDialog> → `addOpen`
- L470 `v-model` <MySelect> → `addDraft.scope`
- L474 `v-model` <MyInput> → `addDraft.label`
- L478 `v-model` <MyTextArea> → `addDraft.prompt`
- L493 `v-model` <MyDialog> → `typeManageOpen`
- L497 `v-model` <MyInput> → `typeNameDrafts[type]`
- L505 `v-model` <MyInput> → `newTypeName`
- L518 `v-model` <MyDialog> → `sortOpen`
- 可达命令数：11
- 引用文案键数：37

</details>

<details>
<summary><code>src/views/settings/components/ProseThemePanel.vue</code> · 6 个交互点 · 2 个 v-model · 6 个函数 · 主题 settings</summary>

- L122 `click` <MyButton> （无文案） → `startCreate`
- L134 `click` <MyButton> 编辑（common.edit） → `startEdit(theme)`
- L137 `click` <MyButton> 删除（common.delete） → `remove(theme)`
- L153 `click` <button> （无文案） → `editing.mode = mode`
- L171 `click` <MyButton> 保存（common.save） → `save`
- L174 `click` <MyButton> 取消（common.cancel） → `cancelEdit`
- L148 `v-model` <input> → `editing.label`
- L167 `v-model` <MyTextArea> → `editing.css`
- 可达命令数：0
- 引用文案键数：24

</details>

<details>
<summary><code>src/views/settings/components/ProviderLoginDialog.vue</code> · 2 个交互点 · 0 个 v-model · 0 个函数 · 主题 settings</summary>

- L18 `update:model-value` <MyDialog> 订阅登录（omp.settingsLogin） → `open = $event`
- L26 `authenticated` <ProviderLoginPanel> （无文案） → `emit('authenticated', $event)`
- 可达命令数：14
- 引用文案键数：1

</details>

<details>
<summary><code>src/views/settings/components/ProviderLoginPanel.vue</code> · 5 个交互点 · 1 个 v-model · 8 个函数 · 主题 settings</summary>

- L194 `click` <MyButton> （无文案） → `load`
- L207 `click` <MyButton> 重试（omp.loginTempRetry） → `bootstrap`
- L236 `click` <MyButton> 登出（omp.logoutAction） → `openLogout(provider)`
- L246 `click` <MyButton> 登录（omp.loginAction） → `login(provider)`
- L266 `changed` <ProviderLogoutDialog> （无文案） → `onLogoutChanged`
- L266 `v-model` <ProviderLogoutDialog> → `logoutOpen`
- 可达命令数：14
- 引用文案键数：17

</details>

<details>
<summary><code>src/views/settings/components/ProviderLogoutDialog.vue</code> · 1 个交互点 · 1 个 v-model · 3 个函数 · 主题 settings</summary>

- L140 `click` <MyButton> （无文案） → `remove(account)`
- L116 `v-model` <MyDialog> → `open`
- 可达命令数：0
- 引用文案键数：15

</details>

<details>
<summary><code>src/views/settings/components/QuotaQueryDialog.vue</code> · 12 个交互点 · 14 个 v-model · 17 个函数 · 主题 settings</summary>

- L592 `update:model-value` <MyDialog> {name} · 配额管理（omp.quotaDialogTitle） → `emit('update:modelValue', $event)`
- L617 `click` <MyButton> （无文案） → `applyPreset(option.value)`
- L684 `click` <MyButton> 为各供应商配置登录页与 token 取回字段，登录后自动抓取账号凭据（保存在本机，供登录态接口使用）（omp.authCaptureHint） → `openLoginCaptureForProvider`
- L741 `click` <MyButton> 重新登录（omp.quotaAuthClear） → `clearAuthSession`
- L767 `reset` <QuotaSpecEditor> （无文案） → `resetExtractor`
- L767 `vars` <QuotaSpecEditor> （无文案） → `openVars`
- L781 `click` <button> 脚本收到的响应（omp.quotaTraceSection） → `showResponse = !showResponse`
- L786 `click` <MyButton> 复制完整响应（omp.quotaTraceCopyResponse） → `copyResponse`
- L796 `click` <button> 脚本日志（omp.quotaTraceLogs） → `showLogs = !showLogs`
- L829 `click` <MyButton> 试查询（omp.quotaTest） → `runTest`
- L830 `click` <MyButton> 保存（omp.quotaSave） → `save`
- L835 `refresh` <QuotaVarsDialog> （无文案） → `loadVars`
- L607 `v-model` <el-switch> → `draft.enabled`
- L634 `v-model` <el-checkbox> → `draft.international`
- L638 `v-model` <el-input> → `draft.baseUrl`
- L646 `v-model` <el-input> → `draft.baseUrl`
- L653 `v-model` <el-input> → `draft.baseUrl`
- L658 `v-model` <el-input> → `draft.extraVars.userId`
- L665 `v-model` <el-input> → `draft.baseUrl`
- L675 `v-model` <el-radio-group> → `draft.credential`
- L703 `v-model` <el-input> → `draft.customCredential`
- L725 `v-model` <el-input> → `draft.accountUsername`
- L729 `v-model` <el-input> → `draft.accountPassword`
- L758 `v-model` <el-input-number> → `draft.request.timeoutSec`
- L767 `v-model` <QuotaSpecEditor> → `draft.extractor`
- L835 `v-model` <QuotaVarsDialog> → `varsOpen`
- 直接命令：`account_token_status` `open_login_capture` `quota_auth_session_clear` `quota_auth_session_status` `quota_default_script` `quota_login_profile` `quota_script_vars`
- 可达命令数：22
- 引用文案键数：57

</details>

<details>
<summary><code>src/views/settings/components/QuotaSpecEditor.vue</code> · 8 个交互点 · 0 个 v-model · 7 个函数 · 主题 settings</summary>

- L247 `click` <MyButton> （无文案） → `emit('vars')`
- L251 `click` <MyButton> （无文案） → `resetScript`
- L276 `input` <textarea> 提取脚本（omp.quotaScriptTitle） → `emit('update:modelValue', ($event.target as HTMLTextAreaElement).value)`
- L276 `scroll` <textarea> 提取脚本（omp.quotaScriptTitle） → `onScroll`
- L276 `keydown` <textarea> 提取脚本（omp.quotaScriptTitle） → `onKeydown`
- L276 `click` <textarea> 提取脚本（omp.quotaScriptTitle） → `onCursorMove`
- L276 `keyup` <textarea> 提取脚本（omp.quotaScriptTitle） → `onCursorMove`
- L276 `select` <textarea> 提取脚本（omp.quotaScriptTitle） → `onCursorMove`
- 可达命令数：0
- 引用文案键数：5

</details>

<details>
<summary><code>src/views/settings/components/QuotaVarsDialog.vue</code> · 7 个交互点 · 0 个 v-model · 12 个函数 · 主题 settings</summary>

- L159 `update:model-value` <MyDialog> 可用的变量（omp.quotaVarsTitle） → `emit('update:modelValue', $event)`
- L193 `click` <button> 隐藏（omp.quotaVarsHide） → `toggleReveal(item.name)`
- L202 `click` <button> 复制（omp.quotaVarsCopy） → `copy(item.value, 'omp.quotaVarsCopied')`
- L239 `click` <MyButton> 复制为 curl（omp.quotaVarsCopyCurl） → `copy(toCurl(request), 'omp.quotaVarsCurlCopied')`
- L248 `click` <button> 隐藏（omp.quotaVarsHide） → `toggleHeader(request, name)`
- L269 `click` <MyButton> （无文案） → `emit('refresh')`
- L273 `click` <MyButton> 关闭（omp.quotaVarsClose） → `emit('update:modelValue', false)`
- 可达命令数：0
- 引用文案键数：27

</details>

<details>
<summary><code>src/views/settings/components/RemoteControlPanel.vue</code> · 30 个交互点 · 8 个 v-model · 28 个函数 · 主题 settings</summary>

- L570 `input` <el-input> （无文案） → `relayUrlDirty = true`
- L570 `blur` <el-input> （无文案） → `saveAndReset`
- L570 `keyup` <el-input> （无文案） → `saveAndReset`
- L591 `blur` <el-input> 与中转服务 DEVICE_SECRET 一致（omp.remoteSecretPlaceholder） → `saveAndReset`
- L591 `keyup` <el-input> 与中转服务 DEVICE_SECRET 一致（omp.remoteSecretPlaceholder） → `saveAndReset`
- L600 `click` <MyIconButton> 隐藏注册码（omp.remoteSecretHide） → `secretVisible = !secretVisible`
- L610 `blur` <el-input> （无文案） → `saveAndReset`
- L610 `keyup` <el-input> （无文案） → `saveAndReset`
- L631 `click` <MyButton> （无文案） → `confirmReenroll`
- L647 `update:model-value` <el-radio-group> （无文案） → `(value: unknown) => switchCodeMode(value as RemoteCodeMode)`
- L655 `blur` <el-input> （无文案） → `saveCustomCode`
- L655 `keyup` <el-input> （无文案） → `saveCustomCode`
- L680 `change` <el-select> （无文案） → `(value: unknown) => saveTtl(Number(value))`
- L694 `update:model-value` <MyToggle> （无文案） → `(value) => saveViewOnly(value === true)`
- L700 `update:model-value` <MyToggle> （无文案） → `(value) => run(() => toggle(value === true))`
- L723 `update:model-value` <MyToggle> （无文案） → `(value) => toggleModelsSync(value === true)`
- L742 `blur` <el-input> 已设置（留空表示不变）（omp.remoteModelsSyncKeySet） → `saveSyncKey`
- L742 `keyup` <el-input> 已设置（留空表示不变）（omp.remoteModelsSyncKeySet） → `saveSyncKey`
- L753 `click` <MyIconButton> 隐藏注册码（omp.remoteSecretHide） → `syncKeyVisible = !syncKeyVisible`
- L772 `click` <MyButton> （无文案） → `confirmPull`
- L776 `click` <MyButton> （无文案） → `confirmPush`
- L799 `update:model-value` <MyToggle> （无文案） → `(value) => toggleSessionSync(value === true)`
- L817 `blur` <el-input> 已设置（留空保持不变）（omp.sessionSyncKeySet） → `saveSessionKey`
- L817 `keyup` <el-input> 已设置（留空保持不变）（omp.sessionSyncKeySet） → `saveSessionKey`
- L828 `click` <MyIconButton> 隐藏注册码（omp.remoteSecretHide） → `sessionKeyVisible = !sessionKeyVisible`
- L850 `update:model-value` <MyToggle> （无文案） → `toggleSessionAuto`
- L855 `blur` <el-input> （无文案） → `saveAutoInterval`
- L870 `click` <MyButton> （无文案） → `openSyncDialog`
- L912 `click` <MyButton> （无文案） → `copyLink`
- L916 `click` <MyButton> （无文案） → `run(remoteRefresh)`
- L570 `v-model` <el-input> → `relayUrl`
- L591 `v-model` <el-input> → `secretDraft`
- L610 `v-model` <el-input> → `enrollIdDraft`
- L655 `v-model` <el-input> → `customCode`
- L742 `v-model` <el-input> → `syncKeyDraft`
- L817 `v-model` <el-input> → `sessionKeyDraft`
- L855 `v-model.number` <el-input> → `autoIntervalDraft`
- L932 `v-model` <SessionSyncDialog> → `syncDialogOpen`
- 直接命令：`remote_set_code` `remote_set_enabled` `remote_set_models_sync_enabled` `remote_set_models_sync_key` `remote_set_session_sync_enabled` `remote_set_session_sync_key` `remote_snapshot` `remote_update_config`
- 可达命令数：28
- 引用文案键数：93

</details>

<details>
<summary><code>src/views/settings/components/RemoteHostsPanel.vue</code> · 12 个交互点 · 7 个 v-model · 9 个函数 · 主题 settings</summary>

- L197 `click` <MyButton> 添加主机（omp.remoteDev.add） → `edit()`
- L206 `click` <MyButton> 编辑（common.edit） → `edit(host)`
- L207 `click` <MyButton> 删除（common.delete） → `remove(host)`
- L219 `click` <MyButton> 断开 gateway（omp.remoteDev.disconnect） → `connectHermes`
- L226 `update:model-value` <MyDialog> 编辑远程主机（omp.remoteDev.editTitle） → `editing = $event`
- L231 `update:model-value` <MySelect> 从 SSH 配置导入（omp.remoteDev.importSsh） → `(value: unknown) => chooseSsh(String(value ?? ''))`
- L244 `click` <MyButton> 查看服务器指纹（omp.remoteDev.fingerprintAction） → `openFingerprint`
- L249 `click` <MyButton> 取消（common.cancel） → `editing = false`
- L250 `click` <MyButton> 检测连接（omp.remoteDev.probe） → `probeHost`
- L251 `click` <MyButton> 保存（common.save） → `save`
- L265 `click` <MyButton> 取消（common.cancel） → `fingerprintOpen = false`
- L266 `click` <MyButton> 信任并保存（omp.remoteDev.fingerprintTrust） → `trustFingerprints`
- L216 `v-model` <MySelect> → `selectedHermesHostId`
- L233 `v-model` <MyInput> → `form.name`
- L234 `v-model` <MyInput> → `form.host`
- L235 `v-model.number` <MyInput> → `form.port`
- L236 `v-model` <MyInput> → `form.user`
- L237 `v-model` <MyInput> → `form.identityFile`
- L255 `v-model` <MyDialog> → `fingerprintOpen`
- 可达命令数：30
- 引用文案键数：37

</details>

<details>
<summary><code>src/views/settings/components/ResourceListPanel.vue</code> · 5 个交互点 · 2 个 v-model · 1 个函数 · 主题 settings</summary>

- L70 `click` <MyButton> 刷新（omp.capRefresh） → `emit('refresh')`
- L73 `click` <MyButton> （无文案） → `emit('create')`
- L83 `click` <MyButton> （无文案） → `emit('create')`
- L110 `change` <el-switch> （无文案） → `(value: string | number | boolean) => emit('toggle', entry, Boolean(value))`
- L117 `click` <MyButton> 移除（omp.remove） → `emit('remove', entry)`
- L62 `v-model` <el-input> → `keyword`
- L69 `v-model` <MySelect> → `source`
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/settings/components/ShortcutsPanel.vue</code> · 3 个交互点 · 0 个 v-model · 1 个函数 · 主题 settings</summary>

- L38 `click` <MyButton> 修改（omp.shortcutEdit） → `startRecording(row.id)`
- L41 `click` <MyButton> 恢复默认（omp.shortcutReset） → `resetBinding(row.id)`
- L47 `click` <button> 全部恢复默认（omp.shortcutResetAll） → `resetAll`
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/settings/components/SkillMarketPanel.vue</code> · 10 个交互点 · 7 个 v-model · 8 个函数 · 主题 settings</summary>

- L209 `click` <MyButton> 刷新（omp.capRefresh） → `runSearch(1)`
- L212 `click` <MyButton> 来源管理（omp.marketSourcesButton） → `sourcesVisible = true`
- L238 `click` <MyButton> 安装（omp.marketInstall） → `openPreview(entry)`
- L244 `click` <MyButton> 加载更多（omp.marketLoadMore） → `loadMore`
- L287 `click` <MyButton> 打开源仓库（omp.marketOpenHomepage） → `openHomepage(preview.homepage)`
- L314 `click` <MyButton> 查看报告（omp.marketReportOpen） → `openHomepage(report.url)`
- L364 `click` <MyButton> 取消（common.cancel） → `previewVisible = false`
- L365 `click` <MyButton> 重新深度审查（omp.marketDeepScanAgain） → `runDeepScan`
- L373 `click` <MyButton> 安装（omp.marketConfirmInstall） → `install`
- L379 `changed` <MarketSourcesDialog> （无文案） → `loadSources`
- L201 `v-model` <MySegmented> → `source`
- L202 `v-model` <MyInput> → `keyword`
- L256 `v-model` <MyDialog> → `previewVisible`
- L352 `v-model` <MySegmented> → `dialogScope`
- L354 `v-model` <MyCheckbox> → `forceOverwrite`
- L358 `v-model` <MyCheckbox> → `acceptRisky`
- L379 `v-model` <MarketSourcesDialog> → `sourcesVisible`
- 直接命令：`market_skill_deep_scan` `market_skill_install` `market_skill_preview` `market_skill_search` `market_sources_get` `open_url`
- 可达命令数：7
- 引用文案键数：44

</details>

<details>
<summary><code>src/views/settings/components/SkillsPanel.vue</code> · 8 个交互点 · 6 个 v-model · 12 个函数 · 主题 settings</summary>

- L223 `click` <MyButton> 刷新（omp.capRefresh） → `refresh`
- L224 `click` <MyButton> 新建技能（omp.skillNew） → `openCreate`
- L228 `installed` <SkillMarketPanel> （无文案） → `refresh`
- L240 `click` <MyButton> 新建技能（omp.skillNew） → `openCreate`
- L274 `change` <el-switch> （无文案） → `(value: string | number | boolean) => toggle(entry, Boolean(value))`
- L282 `click` <el-button> 移除（omp.remove） → `remove(entry)`
- L323 `click` <MyButton> 取消（common.cancel） → `dialogVisible = false`
- L324 `click` <MyButton> 确认（common.confirm） → `confirmSave`
- L210 `v-model` <MySegmented> → `view`
- L215 `v-model` <el-input> → `keyword`
- L296 `v-model` <MyDialog> → `dialogVisible`
- L299 `v-model` <el-input> → `draft.name`
- L306 `v-model` <el-input> → `draft.description`
- L313 `v-model` <el-input> → `draft.content`
- 直接命令：`delete_skill` `list_capabilities` `save_skill` `set_skill_enabled` `skill_security_state`
- 可达命令数：16
- 引用文案键数：38

</details>

<details>
<summary><code>src/views/settings/components/SubagentsPanel.vue</code> · 12 个交互点 · 13 个 v-model · 16 个函数 · 主题 settings</summary>

- L332 `click` <MyButton> 刷新（omp.capRefresh） → `refresh`
- L333 `click` <MyButton> 新建子智能体（omp.subagentNew） → `openCreate`
- L334 `click` <MyButton> （无文案） → `libraryOpen = true`
- L381 `click` <button> （无文案） → `sourceFilter = option.value`
- L397 `click` <MyButton> 新建子智能体（omp.subagentNew） → `openCreate`
- L417 `update:model-value` <el-select> （无文案） → `(val: string) => onEntryModelChange(entry, val)`
- L446 `change` <el-switch> （无文案） → `(value: string | number | boolean) => toggle(entry, Boolean(value))`
- L448 `click` <el-button> 编辑（omp.capEdit） → `openEdit(entry)`
- L449 `click` <el-button> 移除（omp.remove） → `remove(entry)`
- L502 `click` <MyButton> 取消（common.cancel） → `dialogVisible = false`
- L503 `click` <MyButton> 确认（common.confirm） → `confirmSave`
- L508 `imported` <ExpertLibraryDialog> （无文案） → `refresh`
- L329 `v-model` <el-input> → `keyword`
- L345 `v-model` <MySegmented> → `modelPolicy`
- L346 `v-model` <el-select> → `fixedModel`
- L376 `v-model` <MyToggle> → `settings.expertLibraryEnabled`
- L455 `v-model` <MyDialog> → `dialogVisible`
- L458 `v-model` <el-input> → `draft.name`
- L461 `v-model` <el-input> → `draft.description`
- L464 `v-model` <el-input> → `draft.tools`
- L467 `v-model` <el-select> → `draft.model`
- L492 `v-model` <el-input> → `draft.mcp`
- L495 `v-model` <el-input> → `draft.skills`
- L498 `v-model` <el-input> → `draft.systemPrompt`
- L508 `v-model` <ExpertLibraryDialog> → `libraryOpen`
- 直接命令：`delete_subagent` `list_capabilities` `list_omp_models` `save_subagent` `set_subagent_enabled` `set_subagent_model_override`
- 可达命令数：18
- 引用文案键数：56

</details>

<details>
<summary><code>src/views/settings/components/TelemetrySettings.vue</code> · 1 个交互点 · 0 个 v-model · 1 个函数 · 主题 settings</summary>

- L32 `update:model-value` <MyToggle> 匿名使用统计（omp.telemetryTitle） → `telemetry.set`
- 可达命令数：6
- 引用文案键数：13

</details>

<details>
<summary><code>src/views/settings/components/TerminalPanel.vue</code> · 1 个交互点 · 10 个 v-model · 0 个函数 · 主题 settings</summary>

- L96 `click` <button> （无文案） → `settings.terminalTheme = card.id`
- L118 `v-model` <MyToggle> → `settings.terminalFontAuto`
- L131 `v-model` <MySelect> → `settings.terminalFontFamily`
- L140 `v-model` <MySlider> → `settings.terminalFontSize`
- L157 `v-model` <MySegmented> → `settings.terminalCursorStyle`
- L165 `v-model` <MyToggle> → `settings.terminalCursorBlink`
- L175 `v-model` <MySlider> → `lineHeightPercent`
- L179 `v-model` <MySlider> → `settings.terminalLetterSpacing`
- L183 `v-model` <MySlider> → `bgOpacityPercent`
- L193 `v-model` <MyNumberField> → `scrollbackModel`
- L203 `v-model` <MyInput> → `settings.terminalShell`
- 可达命令数：4
- 引用文案键数：25

</details>

<details>
<summary><code>src/views/settings/components/TerminalThemePreview.vue</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 settings</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/settings/components/ToolsPanel.vue</code> · 6 个交互点 · 5 个 v-model · 6 个函数 · 主题 settings</summary>

- L138 `create` <ResourceListPanel> 工具（omp.settingsTools） → `openCreate`
- L138 `refresh` <ResourceListPanel> 工具（omp.settingsTools） → `refresh`
- L138 `toggle` <ResourceListPanel> 工具（omp.settingsTools） → `toggle`
- L138 `remove` <ResourceListPanel> 工具（omp.settingsTools） → `remove`
- L171 `click` <MyButton> 取消（common.cancel） → `dialogVisible = false`
- L172 `click` <MyButton> 确认（common.confirm） → `confirmSave`
- L154 `v-model` <MyDialog> → `dialogVisible`
- L157 `v-model` <el-input> → `draft.name`
- L160 `v-model` <MySelect> → `draft.kind`
- L163 `v-model` <el-input> → `draft.description`
- L166 `v-model` <el-input> → `draft.content`
- 直接命令：`delete_resource` `list_capabilities` `save_tool` `set_resource_enabled`
- 可达命令数：8
- 引用文案键数：23

</details>

<details>
<summary><code>src/views/settings/components/UsageDonut.vue</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 settings</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/settings/components/UsageHeatmap.vue</code> · 1 个交互点 · 0 个 v-model · 2 个函数 · 主题 settings</summary>

- L152 `update:model-value` <MySelect> 年份（omp.usageHeatYear） → `(value: unknown) => (year = Number(value))`
- 可达命令数：0
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/settings/components/UsagePanel.vue</code> · 4 个交互点 · 0 个 v-model · 12 个函数 · 主题 settings</summary>

- L400 `click` <MyButton> 刷新（common.refresh） → `load`
- L410 `click` <MyButton> 刷新（common.refresh） → `load`
- L446 `update:model-value` <MySegmented> （无文案） → `onQuickChange`
- L450 `update:model-value` <MyDateRangeField> （无文案） → `onCustomChange`
- 直接命令：`get_usage_stats`
- 可达命令数：12
- 引用文案键数：57

</details>

<details>
<summary><code>src/views/settings/components/ZaiLoginDialog.vue</code> · 2 个交互点 · 0 个 v-model · 0 个函数 · 主题 settings</summary>

- L28 `update:model-value` <MyDialog> 登录 ZCode 账号（omp.zaiLoginTitle） → `open = $event`
- L35 `granted` <ZaiLoginPanel> （无文案） → `(apiKey, site) => emit('granted', apiKey, site)`
- 可达命令数：3
- 引用文案键数：1

</details>

<details>
<summary><code>src/views/settings/components/ZaiLoginPanel.vue</code> · 2 个交互点 · 0 个 v-model · 1 个函数 · 主题 settings</summary>

- L79 `click` <button> （无文案） → `site = option.value`
- L96 `click` <MyButton> （无文案） → `startLogin`
- 可达命令数：3
- 引用文案键数：9

</details>

<details>
<summary><code>src/views/settings/components/mcp-args.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 settings</summary>

- 导出/顶层函数：`formatArg` `formatMcpArgs` `parseMcpArgs`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/settings/components/models-order.ts</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 settings</summary>

- 导出/顶层函数：`providerIdOrder`
- 直接命令：—
- 可达命令数：4
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/settings/index.vue</code> · 30 个交互点 · 39 个 v-model · 27 个函数 · 主题 settings</summary>

- L959 `click` <MyButton> （无文案） → `backToWorkbench`
- L981 `click` <button> （无文案） → `selectSection(section.key as SectionKey)`
- L1003 `update:model-value` <MyInput> 搜索设置分区（omp.settingsSearchPlaceholder） → `sectionKeyword = String($event)`
- L1018 `click` <MyButton> 清除搜索（omp.settingsSearchClear） → `sectionKeyword = ''`
- L1028 `update:model-value` <MySelect> 语言（nav.language） → `changeLocale`
- L1090 `update:model-value` <MyToggle> 开机自启动（omp.autostartLabel） → `toggleAutostart`
- L1112 `click` <MyButton> 更换存储地址（omp.configDirRelocate） → `migrateConfigDirFromSettings`
- L1160 `update:model-value` <MyToggle> 启用代理（omp.proxyToggle） → `onProxyToggle`
- L1179 `update:model-value` <MySelect> 代理协议（omp.proxySchemeLabel） → `onProxyScheme`
- L1191 `update:model-value` <MyInput> 代理地址（omp.proxyHostLabel） → `onProxyHost`
- L1203 `update:model-value` <MyInput> 代理端口（omp.proxyPortLabel） → `onProxyPort`
- L1215 `update:model-value` <MyInput> 账号（omp.proxyUsernameLabel） → `onProxyUsername`
- L1229 `update:model-value` <el-input> 密码（omp.proxyPasswordLabel） → `onProxyPassword`
- L1242 `click` <MyButton> 测试连接（omp.proxyTest） → `testProxySettings`
- L1245 `click` <MyButton> 保存（common.save） → `saveProxySettings`
- L1305 `update:model-value` <MySelect> 保留时长（omp.logRetentionLabel） → `changeLogRetention(Number($event))`
- L1509 `update:model-value` <MySegmented> 主题模式（settings.labelThemeMode） → `onThemeModeChange`
- L1520 `click` <button> （无文案） → `globalStore.accentHue = preset.hue`
- L1550 `click` <button> 复位（settings.accentHueReset） → `globalStore.accentHue = ACCENT_HUE_DEFAULT`
- L1618 `wheel` <div> （无文案） → `stepFontSize`
- L1633 `click` <button> 恢复默认字号（settings.uiFontSizeReset） → `resetFontSize`
- L1684 `update:model-value` <MySegmented> 用量主题（omp.todayUsageTheme） → `onUsageWidgetTheme`
- L1752 `click` <MyButton> 本地图片（settings.pickLocalImage） → `pickLocalBackground`
- L1755 `click` <MyButton> 移除（omp.remove） → `clearBackgroundImage`
- L1784 `update:model-value` <MyToggle> 悬浮球（omp.floatBallLabel） → `toggleFloatBall`
- L1797 `update:model-value` <MySegmented> 配额展示口径（omp.quotaDisplayLabel） → `onQuotaDisplayMode`
- L1813 `update:model-value` <MyToggle> 桌宠（omp.desktopPetLabel） → `toggleDesktopPet`
- L1827 `click` <MyButton> 宠物（omp.desktopPetPickLabel） → `petBrowserOpen = true`
- L1865 `navigate` <EvolutionPanel> （无文案） → `(section) => (activeKey = section)`
- L1961 `click` <a> （无文案） → `openExternalUrl(project.url)`
- L964 `v-model` <MyInput> → `sectionKeyword`
- L1045 `v-model` <MySelect> → `defaultModeValue`
- L1055 `v-model` <MyToggle> → `settings.smartPlanEnabled`
- L1062 `v-model` <MySelect> → `outputLanguageValue`
- L1075 `v-model` <MyToggle> → `settings.fastModeFeatureEnabled`
- L1131 `v-model` <MyToggle> → `settings.doneNoticeEnabled`
- L1146 `v-model` <MyToggle> → `settings.startupSessionPickerEnabled`
- L1259 `v-model` <MyToggle> → `settings.memoryToolsDisabled`
- L1270 `v-model` <MyToggle> → `projectsStore.recycleBinEnabled`
- L1279 `v-model` <MySelect> → `projectsStore.recycleRetentionDays`
- L1322 `v-model` <MyToggle> → `projectsStore.autoArchiveEnabled`
- L1331 `v-model` <MySelect> → `projectsStore.autoArchiveDays`
- L1347 `v-model` <MyToggle> → `projectsStore.onlyDesktopSessions`
- L1361 `v-model` <MyToggle> → `settings.sessionIdleExitEnabled`
- L1371 `v-model` <MySlider> → `settings.sessionIdleExitMinutes`
- L1390 `v-model` <MyToggle> → `settings.askTimeoutEnabled`
- L1397 `v-model` <MySlider> → `settings.askTimeoutMinutes`
- L1415 `v-model` <MyToggle> → `settings.crossSessionEnabled`
- L1421 `v-model` <MySelect> → `settings.crossSessionDefaultMode`
- L1435 `v-model` <MySlider> → `settings.maxLiveSessions`
- L1452 `v-model` <MySlider> → `settings.liveSessionMemoryThresholdGb`
- L1481 `v-model` <MySlider> → `settings.promptHistoryLimit`
- L1541 `v-model` <MySlider> → `globalStore.accentHue`
- L1573 `v-model` <MySelect> → `proseThemeSelection`
- L1586 `v-model` <MySlider> → `uiOpacityPercent`
- L1600 `v-model` <MySlider> → `popupOpacityPercent`
- L1619 `v-model` <MySlider> → `uiFontSizePx`
- L1639 `v-model` <MyToggle> → `globalStore.motionEnabled`
- L1649 `v-model` <MySlider> → `sideWindowSplit`
- L1666 `v-model` <MyToggle> → `settings.sessionInfoBarExpanded`
- L1675 `v-model` <MyToggle> → `settings.usageWidgetOpen`
- L1701 `v-model` <MySelect> → `globalStore.windowMaterial`
- L1712 `v-model` <MySlider> → `windowFrostPercent`
- L1733 `v-model` <MySelect> → `globalStore.backgroundMode`
- L1745 `v-model` <MyInput> → `globalStore.backgroundImage`
- L1763 `v-model` <MySlider> → `backgroundOpacityPercent`
- L1784 `v-model` <MyToggle> → `settings.floatBallEnabled`
- L1813 `v-model` <MyToggle> → `settings.desktopPetEnabled`
- L1843 `v-model` <PetBrowser> → `petBrowserOpen`
- 直接命令：`app_log_dir` `app_log_settings` `app_restart` `autostart_enabled` `autostart_set` `get_omp_config_dir_status` `pick_directory` `proxy_settings_get` `proxy_settings_set` `proxy_test_connection` `set_log_retention`
- 可达命令数：205
- 引用文案键数：218

</details>

<details>
<summary><code>src/views/workbench/components/AbnormalSessionsDialog.vue</code> · 6 个交互点 · 0 个 v-model · 5 个函数 · 主题 home</summary>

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
<summary><code>src/views/workbench/components/AboutDialog.vue</code> · 4 个交互点 · 0 个 v-model · 4 个函数 · 主题 sidebar</summary>

- L89 `update:model-value` <MyDialog> 关于 OMP Desktop（omp.aboutTitle） → `emit('update:modelValue', $event)`
- L121 `click` <MyButton> 检查更新（omp.checkUpdate） → `updateSection?.checkAll()`
- L129 `click` <MyButton> 打开发布页（omp.aboutOpenReleases） → `openReleases`
- L132 `click` <MyButton> 关闭（omp.aboutClose） → `close`
- 直接命令：`open_url`
- 可达命令数：14
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/AboutUpdateSection.vue</code> · 9 个交互点 · 0 个 v-model · 7 个函数 · 主题 sidebar</summary>

- L181 `click` <MyButton> 更新（omp.updateNow） → `startUpdate`
- L184 `click` <MyButton> 立即安装并重启（omp.appUpdateInstall） → `update.install()`
- L187 `click` <MyButton> 重试（omp.appUpdateRetry） → `update.retry()`
- L268 `click` <MyButton> 更新（omp.updateNow） → `updateOmpCli`
- L281 `click` <MyButton> 一键安装（omp.installGuideInstall） → `openOmpGuide`
- L289 `click` <MyButton> 一键修复（omp.installGuideRepair） → `openOmpGuide`
- L302 `click` <MyButton> 去 {manager} 更新（omp.updateManagedOpen） → `openManagedBySite`
- L331 `update:model-value` <MyToggle> omp 自动更新（omp.ompAutoUpdate） → `toggleAutoUpdate`
- L364 `click` <MyButton> 检查更新（omp.checkUpdate） → `checkAll`
- 可达命令数：13
- 引用文案键数：28

</details>

<details>
<summary><code>src/views/workbench/components/AgentDetailPanel.vue</code> · 3 个交互点 · 0 个 v-model · 0 个函数 · 主题 session</summary>

- L128 `click` <button> （无文案） → `pullTranscript`
- L133 `click` <button> （无文案） → `emit('close')`
- L170 `click` <button> （无文案） → `promptExpanded = !promptExpanded`
- 可达命令数：12
- 引用文案键数：14

</details>

<details>
<summary><code>src/views/workbench/components/BrowserPreviewPanel.vue</code> · 4 个交互点 · 1 个 v-model · 3 个函数 · 主题 session</summary>

- L84 `submit` <form> （无文案） → `open`
- L101 `click` <MyButton> 刷新（common.refresh） → `loadScreenshot`
- L108 `click` <button> 放大截图（omp.browserPreviewEnlarge） → `enlarge`
- L122 `close` <AppImageViewer> （无文案） → `viewerOpen = false`
- L85 `v-model` <MyInput> → `draftUrl`
- 直接命令：`open_project_preview` `read_image_file`
- 可达命令数：5
- 引用文案键数：13

</details>

<details>
<summary><code>src/views/workbench/components/BtwPanel.vue</code> · 13 个交互点 · 2 个 v-model · 16 个函数 · 主题 session</summary>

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
- L397 `v-model` <MyTextArea> → `draft`
- L424 `v-model` <input> → `injectDraft`
- 直接命令：`clipboard_file_paths`
- 可达命令数：14
- 引用文案键数：25

</details>

<details>
<summary><code>src/views/workbench/components/CapabilityPanel.vue</code> · 2 个交互点 · 1 个 v-model · 6 个函数 · 主题 session</summary>

- L357 `click` <button> 查看（omp.capRuntimeRun） → `emit('run-command', cap.action!)`
- L418 `change` <el-switch> 本会话加载 {name}（omp.capMcpSessionToggle） → `(value: string | number | boolean) => emit('toggle-session-mcp', entry.name, Boolean(value), !ent…`
- L343 `v-model` <el-radio-group> → `scope`
- 直接命令：`list_capabilities`
- 可达命令数：4
- 引用文案键数：23

</details>

<details>
<summary><code>src/views/workbench/components/ComposerBar.vue</code> · 48 个交互点 · 8 个 v-model · 52 个函数 · 主题 new-session/session</summary>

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
- L2068 `v-model` <GoalChip> → `goalOpen`
- L2145 `v-model:open` <QueueEditDialog> → `queueEditOpen`
- L2223 `v-model` <ComposerTextarea> → `draft`
- L2437 `v-model` <ModelPicker> → `modelValue`
- L2449 `v-model` <ModelPicker> → `modelValue`
- L2476 `v-model` <MySelect> → `thinkingValue`
- L2491 `v-model` <MyToggle> → `fastValue`
- L2497 `v-model` <MyToggle> → `slowValue`
- 可达命令数：55
- 引用文案键数：79

</details>

<details>
<summary><code>src/views/workbench/components/ComposerMore.vue</code> · 3 个交互点 · 1 个 v-model · 1 个函数 · 主题 new-session/session</summary>

- L38 `click` <button> （无文案） → `act(item.key)`
- L52 `update:model-value` <MyToggle> （无文案） → `emit('toggle', item.key, $event as boolean)`
- L65 `click` <button> （无文案） → `emit('choose', item.key, option.value)`
- L31 `v-model` <MyPopover> → `open`
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/ComposerTextarea.vue</code> · 0 个交互点 · 1 个 v-model · 2 个函数 · 主题 new-session/session</summary>

- 模板无交互点（纯展示组件）
- L41 `v-model` <MyTextArea> → `model`
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/ContextPanel.vue</code> · 5 个交互点 · 0 个 v-model · 1 个函数 · 主题 session</summary>

- L300 `update:model-value` <MyToggle> 引擎自动压缩（omp.engineCompactToggle） → `toggleEngineCompaction`
- L313 `click` <MyButton> 交接摘要（omp.actionHandoff） → `emit('run-slash', '/handoff')`
- L320 `click` <MyButton> 清空上下文（omp.actionClearContext） → `emit('clear-context')`
- L325 `click` <MyButton> 压缩上下文（omp.actionCompact） → `emit('run-slash', '/compact')`
- L330 `click` <MyButton> 交接摘要（omp.actionHandoff） → `emit('run-slash', '/handoff')`
- 可达命令数：0
- 引用文案键数：24

</details>

<details>
<summary><code>src/views/workbench/components/DiffCommentDialog.vue</code> · 6 个交互点 · 1 个 v-model · 3 个函数 · 主题 session</summary>

- L92 `update:model-value` <MyDialog> 评论选中的改动（omp.diffCommentTitle） → `emit('close')`
- L103 `keydown` <MyTextArea> 描述这处改动的问题或建议…（omp.diffCommentPlaceholder） → `apply`
- L103 `keydown` <MyTextArea> 描述这处改动的问题或建议…（omp.diffCommentPlaceholder） → `apply`
- L114 `click` <MyButton> 删除评论（omp.reviewCommentDelete） → `remove`
- L115 `click` <MyButton> 取消（common.cancel） → `emit('close')`
- L116 `click` <MyButton> 填入输入框（omp.diffCommentApply） → `apply`
- L103 `v-model` <MyTextArea> → `comment`
- 可达命令数：0
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/ExpertTeamPicker.vue</code> · 2 个交互点 · 0 个 v-model · 3 个函数 · 主题 new-session/sidebar/session</summary>

- L94 `update:model-value` <MyCheckbox> （无文案） → `(value: boolean | Array<string | number | boolean>) => toggle(team, value === true)`
- L108 `click` <MyButton> 清空绑定（omp.expertTeamPickerClear） → `clear`
- 直接命令：`workflow_list_saved`
- 可达命令数：1
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/ExtensionWidgetCards.vue</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：1

</details>

<details>
<summary><code>src/views/workbench/components/FileMentionMenu.vue</code> · 2 个交互点 · 0 个 v-model · 6 个函数 · 主题 new-session/session</summary>

- L106 `mouseenter` <button> （无文案） → `emit('hover', index)`
- L106 `mousedown` <button> （无文案） → `emit('accept', index)`
- 可达命令数：26
- 引用文案键数：2

</details>

<details>
<summary><code>src/views/workbench/components/FileTreePanel.vue</code> · 9 个交互点 · 1 个 v-model · 26 个函数 · 主题 session</summary>

- L611 `pointerdown` <div> （无文案） → `focusTree`
- L611 `keydown` <div> （无文案） → `onTreeKeydown`
- L614 `command` <MyDropdown> （无文案） → `onBranchCommand`
- L614 `visible-change` <MyDropdown> （无文案） → `onBranchMenuToggle`
- L636 `click` <button> 刷新（omp.gitRefresh） → `refreshGitStatus`
- L656 `node-click` <MyTree> （无文案） → `onNodeClick`
- L680 `pointerdown` <span> （无文案） → `drag.start($event, { path: data.path })`
- L680 `dblclick` <span> （无文案） → `onNodeDblClick(data)`
- L717 `click` <button> （无文案） → `onSearchHit(hit)`
- L647 `v-model` <input> → `filter`
- 直接命令：`git_branches` `git_create_branch` `git_switch_branch`
- 可达命令数：30
- 引用文案键数：16

</details>

<details>
<summary><code>src/views/workbench/components/FileViewPane.vue</code> · 17 个交互点 · 1 个 v-model · 22 个函数 · 主题 session</summary>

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
- L1046 `v-model` <textarea> → `draft`
- 直接命令：`git_diff` `git_discard` `git_stage` `git_status` `read_image_file`
- 可达命令数：33
- 引用文案键数：49

</details>

<details>
<summary><code>src/views/workbench/components/FlowComposeDialog.vue</code> · 2 个交互点 · 2 个 v-model · 2 个函数 · 主题 session</summary>

- L164 `click` <MyButton> 取消（common.cancel） → `cancel`
- L165 `click` <MyButton> 生成待审核流程（omp.flowComposeGenerate） → `generate`
- L126 `v-model` <MyDialog> → `visible`
- L147 `v-model` <el-input> → `instruction`
- 可达命令数：5
- 引用文案键数：16

</details>

<details>
<summary><code>src/views/workbench/components/FlowEditorDialog.vue</code> · 5 个交互点 · 8 个 v-model · 6 个函数 · 主题 session</summary>

- L273 `click` <MyButton> 添加文件（omp.flowAddAttachment） → `addAttachments`
- L298 `click` <MyButton> 回滚（omp.flowRestore） → `restore(backup)`
- L314 `click` <MyButton> 移出流程库（omp.flowRemove） → `emit('dismiss')`
- L317 `click` <MyButton> 取消（common.cancel） → `visible = false`
- L318 `click` <MyButton> 保存（omp.flowSave） → `save`
- L211 `v-model` <MyDialog> → `visible`
- L222 `v-model` <el-input> → `form.name`
- L231 `v-model` <el-input> → `form.title`
- L237 `v-model` <el-input> → `form.description`
- L243 `v-model` <el-input> → `form.content`
- L255 `v-model` <el-select> → `form.scope`
- L263 `v-model` <el-input> → `form.tags`
- L267 `v-model` <el-checkbox> → `form.hidden`
- 直接命令：`read_capability_file` `save_skill` `skill_list_files` `skill_restore_backup` `skill_write_file`
- 可达命令数：5
- 引用文案键数：33

</details>

<details>
<summary><code>src/views/workbench/components/FlowLibraryDialog.vue</code> · 11 个交互点 · 4 个 v-model · 13 个函数 · 主题 sidebar</summary>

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
- L327 `v-model` <MyDialog> → `visible`
- L340 `v-model` <el-input> → `query`
- L347 `v-model` <MySegmented> → `typeFilter`
- L446 `v-model` <FlowEditorDialog> → `editorOpen`
- 直接命令：`delete_resource` `delete_skill`
- 可达命令数：12
- 引用文案键数：40

</details>

<details>
<summary><code>src/views/workbench/components/GitBranchPicker.vue</code> · 5 个交互点 · 2 个 v-model · 9 个函数 · 主题 session</summary>

- L277 `click` <MyButton> 初始化 Git 仓库（omp.gitInitRepo） → `initialize`
- L299 `click` <button> 该分支已在其他 worktree 中检出，不能重复检出；可先到 worktree 列表移除或换一个分支（omp.gitBranchOccupied） → `pick(branch)`
- L325 `click` <button> （无文案） → `createBranch`
- L329 `click` <button> AI 生成分支名（omp.gitBranchAiCreate） → `aiGenerateBranch`
- L342 `click` <button> （无文案） → `manage`
- L246 `v-model` <MyPopover> → `open`
- L289 `v-model` <MyInput> → `keyword`
- 直接命令：`git_branches` `git_init` `git_status` `git_worktree_list`
- 可达命令数：20
- 引用文案键数：30

</details>

<details>
<summary><code>src/views/workbench/components/GitCommitGraph.vue</code> · 1 个交互点 · 0 个 v-model · 9 个函数 · 主题 session</summary>

- L121 `click` <button> （无文案） → `toggle(node)`
- 直接命令：`git_commit_files`
- 可达命令数：1
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/GitDiffView.vue</code> · 12 个交互点 · 0 个 v-model · 10 个函数 · 主题 session</summary>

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
<summary><code>src/views/workbench/components/GitPanel.vue</code> · 27 个交互点 · 5 个 v-model · 50 个函数 · 主题 session</summary>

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
- L1244 `v-model` <MyTextArea> → `commitMessage`
- L1272 `v-model` <MyCheckbox> → `includeUnstaged`
- L1275 `v-model` <MyCheckbox> → `pushAfterCommit`
- L1289 `v-model` <MyInput> → `branchFilter`
- L1435 `v-model` <MyInput> → `branchName`
- 直接命令：`git_branch_changes` `git_branch_delete` `git_branches` `git_checkout_remote_branch` `git_commit` `git_create_branch` `git_diff` `git_discard` `git_fetch` `git_init` `git_log` `git_operation` `git_pull` `git_push` `git_stage` `git_status` `git_switch_branch` `install_portable_git` `omp_commit_generate`
- 可达命令数：23
- 引用文案键数：95

</details>

<details>
<summary><code>src/views/workbench/components/GoalChip.vue</code> · 7 个交互点 · 5 个 v-model · 10 个函数 · 主题 new-session/session</summary>

- L199 `click` <button> 目标（omp.goalTitle） → `open = true`
- L289 `click` <MyButton> 丢弃目标（omp.goalDrop） → `dropGoal`
- L290 `click` <MyButton> 恢复（omp.goalResume） → `togglePause`
- L294 `click` <MyButton> 保存目标（omp.goalSave） → `createGoal`
- L299 `click` <MyButton> 清除目标（omp.goalDraftClear） → `clearDraftGoal`
- L302 `click` <MyButton> 取消（common.cancel） → `open = false`
- L303 `click` <MyButton> 设为目标（omp.goalCreate） → `createGoal`
- L216 `v-model` <MyDialog> → `open`
- L254 `v-model` <MyTextArea> → `draftObjective`
- L258 `v-model` <MyInput> → `draftBudget`
- L272 `v-model` <MyTextArea> → `draftObjective`
- L276 `v-model` <MyInput> → `draftBudget`
- 可达命令数：0
- 引用文案键数：29

</details>

<details>
<summary><code>src/views/workbench/components/LiveSessionsPanel.vue</code> · 3 个交互点 · 1 个 v-model · 4 个函数 · 主题 home/session</summary>

- L137 `open-auto-focus` <MyPopover> （无文案） → `keepFocusOnTrigger`
- L177 `click` <button> （无文案） → `openRow(row)`
- L199 `click` <button> 结束会话进程（释放内存，记录保留）（omp.killSession） → `closeRow(row)`
- L137 `v-model` <MyPopover> → `panelOpen`
- 可达命令数：11
- 引用文案键数：5

</details>

<details>
<summary><code>src/views/workbench/components/MarkdownCodeBlock.vue</code> · 3 个交互点 · 0 个 v-model · 2 个函数 · 主题 session</summary>

- L73 `click` <button> 展开代码块（omp.codeBlockExpand） → `toggleCollapsed`
- L88 `click` <button> 自动换行（omp.codeBlockWrap） → `wrap = !wrap`
- L99 `click` <button> 复制（omp.copyRawOutput） → `copyCode`
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/workbench/components/MessageMarkdown.vue</code> · 5 个交互点 · 0 个 v-model · 13 个函数 · 主题 session</summary>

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
<summary><code>src/views/workbench/components/MessageRow.vue</code> · 19 个交互点 · 0 个 v-model · 10 个函数 · 主题 session</summary>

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
<summary><code>src/views/workbench/components/ModelBreakdownList.vue</code> · 0 个交互点 · 0 个 v-model · 1 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：2

</details>

<details>
<summary><code>src/views/workbench/components/ModelPicker.vue</code> · 8 个交互点 · 1 个 v-model · 15 个函数 · 主题 new-session/session</summary>

- L464 `open-auto-focus` <MyPopover> 模型选择（omp.modelPickerLabel） → `（空）`
- L464 `update:model-value` <MyPopover> 模型选择（omp.modelPickerLabel） → `onVisibleChange`
- L476 `keydown` <button> 默认模型（留空用 omp 配置）（omp.modelPlaceholder） → `onTriggerKeydown`
- L509 `click` <button> （无文案） → `pick(model.selector)`
- L536 `click` <button> （无文案） → `pick(model.selector)`
- L566 `click` <MyCascadeMenu> 默认模型（留空用 omp 配置）（omp.modelPlaceholder） → `onCascadeClick`
- L566 `select` <MyCascadeMenu> 默认模型（留空用 omp 配置）（omp.modelPlaceholder） → `onCascadeSelect`
- L601 `click` <button> （无文案） → `manage`
- L493 `v-model` <MyInput> → `keyword`
- 可达命令数：4
- 引用文案键数：12

</details>

<details>
<summary><code>src/views/workbench/components/PersonaChip.vue</code> · 3 个交互点 · 2 个 v-model · 3 个函数 · 主题 new-session/session</summary>

- L83 `click` <button> （无文案） → `pick(item)`
- L100 `click` <button> 取消选中（omp.personaClear） → `clear`
- L101 `click` <MyButton> 管理人格库（omp.personaManage） → `manage`
- L61 `v-model` <MyPopover> → `open`
- L74 `v-model` <MyInput> → `keyword`
- 可达命令数：11
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/ProjectMenu.vue</code> · 6 个交互点 · 1 个 v-model · 2 个函数 · 主题 home/new-session</summary>

- L59 `update:model-value` <MyPopover> （无文案） → `onOpenChange`
- L68 `keydown` <div> （无文案） → `onOpenChange(false)`
- L83 `click` <button> （无文案） → `emit('create'); onOpenChange(false)`
- L87 `click` <button> （无文案） → `emit('createRemote'); onOpenChange(false)`
- L100 `click` <button> （无文案） → `choose(project)`
- L117 `click` <button> （无文案） → `choose(project)`
- L71 `v-model` <input> → `keyword`
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/workbench/components/ProjectTypeBadge.vue</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 home/new-session/sidebar</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/QuestionHistoryPanel.vue</code> · 5 个交互点 · 0 个 v-model · 11 个函数 · 主题 session</summary>

- L341 `click` <button> 关闭（common.close） → `emit('update:modelValue', false)`
- L391 `click` <button> 跳转（omp.jumpToQuestion） → `row.messageId ? jump(row) : jumpToUnloaded(row)`
- L420 `click` <button> 从这里创建分支（omp.sessionTreeBranchAction） → `branchFrom(row)`
- L436 `click` <button> 另存为新会话（omp.sessionTreeForkAction） → `forkFrom(row)`
- L448 `click` <button> 复制问题（omp.copyQuestion） → `copyQuestion(row.text)`
- 可达命令数：17
- 引用文案键数：29

</details>

<details>
<summary><code>src/views/workbench/components/QueueConsolidationDialog.vue</code> · 6 个交互点 · 0 个 v-model · 4 个函数 · 主题 session</summary>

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
<summary><code>src/views/workbench/components/QueueEditDialog.vue</code> · 6 个交互点 · 1 个 v-model · 5 个函数 · 主题 session</summary>

- L130 `update:model-value` <MyDialog> 编辑待提交内容（omp.queueEditTitle） → `emit('update:open', $event)`
- L150 `click` <MyButton> （无文案） → `addAttachments`
- L162 `click` <button> 删除（common.delete） → `removeImage(index)`
- L182 `click` <button> 删除（common.delete） → `removeAttachment(index)`
- L197 `click` <MyButton> 取消（common.cancel） → `emit('update:open', false)`
- L200 `click` <MyButton> 保存（common.save） → `save`
- L138 `v-model` <textarea> → `draftText`
- 直接命令：`read_image_file`
- 可达命令数：19
- 引用文案键数：10

</details>

<details>
<summary><code>src/views/workbench/components/QuickPromptBar.vue</code> · 7 个交互点 · 4 个 v-model · 10 个函数 · 主题 home/new-session/session</summary>

- L276 `click` <button> （无文案） → `emit('select', item.prompt)`
- L279 `click` <button> 删除临时提示词（omp.tempPromptRemove） → `removeTemp(item)`
- L290 `click` <button> 新增临时提示词（omp.tempPromptAdd） → `openAdd`
- L295 `click` <button> 提示词管理：维护长期提示词（全局 / 业务类型 / 项目）（omp.tempPromptManageTip） → `emit('manage')`
- L306 `click` <button> （无文案） → `emit('select', item.prompt)`
- L332 `click` <button> （无文案） → `onSelectHidden(item.id, item.prompt)`
- L374 `confirm` <MyDialog> 新增临时提示词（omp.tempPromptAddTitle） → `confirmAdd`
- L318 `v-model` <MyPopover> → `moreOpen`
- L374 `v-model` <MyDialog> → `addOpen`
- L384 `v-model` <MyInput> → `addDraft.label`
- L385 `v-model` <MyTextArea> → `addDraft.prompt`
- 可达命令数：14
- 引用文案键数：13

</details>

<details>
<summary><code>src/views/workbench/components/RecycleBinDialog.vue</code> · 5 个交互点 · 3 个 v-model · 10 个函数 · 主题 sidebar</summary>

- L270 `click` <MyButton> 恢复（omp.recycleRestore） → `restoreProject(row.key)`
- L273 `click` <MyButton> 彻底删除（omp.recycleDeleteForever） → `deleteProjectForever(row.key, row.name)`
- L301 `click` <MyButton> 恢复（omp.recycleRestore） → `restoreSession(row.id)`
- L304 `click` <MyButton> 彻底删除（omp.recycleDeleteForever） → `deleteSessionForever(row.id, row.name)`
- L318 `click` <MyButton> 彻底删除（omp.recycleDeleteForever） → `deleteDuplicatesForever`
- L226 `v-model` <MyDialog> → `visible`
- L233 `v-model` <MyInput> → `keyword`
- L242 `v-model` <MySelect> → `kind`
- 直接命令：`delete_sessions` `list_session_duplicates`
- 可达命令数：12
- 引用文案键数：22

</details>

<details>
<summary><code>src/views/workbench/components/RemoteDirPicker.vue</code> · 9 个交互点 · 2 个 v-model · 3 个函数 · 主题 home</summary>

- L68 `update:model-value` <MyDialog> 选择远端目录（omp.remoteDev.chooseDirTitle） → `emit('update:modelValue', $event)`
- L76 `click` <MyButton> （无文案） → `go(parentPath)`
- L79 `keyup` <MyInput> （无文案） → `go(path)`
- L80 `click` <MyButton> 跳转（omp.remoteDev.go） → `go(path)`
- L83 `update:model-value` <MyToggle> （无文案） → `load`
- L88 `dblclick` <button> （无文案） → `go(entry.path)`
- L88 `click` <button> （无文案） → `path = entry.path`
- L105 `click` <MyButton> 取消（common.cancel） → `emit('update:modelValue', false)`
- L106 `click` <MyButton> 选择此目录（omp.remoteDev.chooseHere） → `choose`
- L79 `v-model` <MyInput> → `path`
- L83 `v-model` <MyToggle> → `showHidden`
- 可达命令数：22
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/RemoteGitPanel.vue</code> · 2 个交互点 · 0 个 v-model · 3 个函数 · 主题 session</summary>

- L86 `click` <MyButton> （无文案） → `refresh`
- L96 `click` <button> （无文案） → `openDiff(change.path)`
- 可达命令数：22
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/RemoteProjectDialog.vue</code> · 7 个交互点 · 4 个 v-model · 2 个函数 · 主题 home/new-session</summary>

- L101 `update:model-value` <MyDialog> 新建远程项目（omp.remoteDev.newProject） → `emit('update:modelValue', $event)`
- L105 `click` <MyButton> 去添加主机（omp.remoteDev.goAddHost） → `emit('manageHosts')`
- L121 `click` <MyButton> 浏览…（omp.remoteDev.browse） → `dirPickerOpen = true`
- L126 `update:model-value` <MyRadioGroup> 应用类型（omp.remoteDev.backendLabel） → `(value) => (backend = value === 'hermes' ? 'hermes' : 'omp')`
- L145 `click` <MyButton> 取消（common.cancel） → `close`
- L146 `click` <MyButton> 添加（omp.remoteDev.addAction） → `save`
- L151 `select` <RemoteDirPicker> （无文案） → `path = $event`
- L110 `v-model` <MySelect> → `hostId`
- L120 `v-model` <MyInput> → `path`
- L140 `v-model` <MyInput> → `name`
- L151 `v-model` <RemoteDirPicker> → `dirPickerOpen`
- 可达命令数：30
- 引用文案键数：17

</details>

<details>
<summary><code>src/views/workbench/components/ScheduleManagerDialog.vue</code> · 17 个交互点 · 13 个 v-model · 20 个函数 · 主题 sidebar</summary>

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
- L405 `v-model` <MyDialog> → `visible`
- L476 `v-model` <el-input> → `editing.name`
- L482 `v-model` <el-select> → `editing.cwd`
- L496 `v-model` <el-select> → `cronPreset`
- L502 `v-model` <el-time-picker> → `cronTime`
- L506 `v-model` <el-select> → `cronWeekday`
- L512 `v-model` <el-input-number> → `cronMonthDay`
- L516 `v-model` <el-input-number> → `cronEveryN`
- L520 `v-model` <el-input> → `cronCustom`
- L535 `v-model` <el-input> → `editing.prompt`
- L547 `v-model` <ModelPicker> → `editing.model`
- L560 `v-model` <el-select> → `editing.thinking`
- L569 `v-model` <el-select> → `editing.mode`
- 直接命令：`list_omp_models` `pick_directory`
- 可达命令数：19
- 引用文案键数：55

</details>

<details>
<summary><code>src/views/workbench/components/SessionChangesPanel.vue</code> · 10 个交互点 · 3 个 v-model · 14 个函数 · 主题 session</summary>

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
- L314 `v-model` <MyDialog> → `rewindOpen`
- L326 `v-model` <MySelect> → `rewindTarget`
- L364 `v-model` <MyDialog> → `rewindHistoryOpen`
- 可达命令数：39
- 引用文案键数：42

</details>

<details>
<summary><code>src/views/workbench/components/SessionChangesPill.vue</code> · 2 个交互点 · 1 个 v-model · 3 个函数 · 主题 session</summary>

- L82 `click` <button> 查看全部变更（omp.sessionChangesAll） → `openAll`
- L88 `click` <button> （无文案） → `openFile(item.root, item.path)`
- L64 `v-model` <MyPopover> → `open`
- 可达命令数：29
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/SessionMemoriesPanel.vue</code> · 17 个交互点 · 4 个 v-model · 11 个函数 · 主题 session</summary>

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
- L275 `v-model` <MyInput> → `draftName`
- L276 `v-model` <MyTextArea> → `draftBody`
- L335 `v-model` <MyInput> → `draftName`
- L336 `v-model` <MyTextArea> → `draftAllow`
- 可达命令数：0
- 引用文案键数：43

</details>

<details>
<summary><code>src/views/workbench/components/SessionNameBar.vue</code> · 2 个交互点 · 0 个 v-model · 0 个函数 · 主题 session</summary>

- L35 `click` <button> 单击展开/收起会话信息栏，双击打开会话详情（omp.sessionNameBarTip） → `emit('toggle')`
- L35 `dblclick` <button> 单击展开/收起会话信息栏，双击打开会话详情（omp.sessionNameBarTip） → `emit('open-details')`
- 可达命令数：0
- 引用文案键数：1

</details>

<details>
<summary><code>src/views/workbench/components/SessionStatsDialog.vue</code> · 2 个交互点 · 0 个 v-model · 3 个函数 · 主题 sidebar/session</summary>

- L128 `update:model-value` <MyDialog> 项目会话统计（omp.sessionStatsTitle） → `emit('update:modelValue', $event)`
- L154 `click` <MyButton> 关闭（omp.aboutClose） → `close`
- 直接命令：`get_usage_stats`
- 可达命令数：1
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/SessionSyncDialog.vue</code> · 8 个交互点 · 1 个 v-model · 9 个函数 · 主题 sidebar</summary>

- L224 `update:model-value` <MyDialog> 会话同步（omp.sessionSyncTitle） → `emit('update:modelValue', $event)`
- L234 `click` <button> 推送到远程（omp.sessionSyncTabPush） → `tab = 'push'`
- L243 `click` <button> 从远程拉取（omp.sessionSyncTabPull） → `tab = 'pull'`
- L268 `change` <input> （无文案） → `toggleProjectAuto(($event.target as HTMLInputElement).checked)`
- L278 `click` <MyButton> （无文案） → `runPush`
- L295 `click` <button> （无文案） → `selectPull(item)`
- L315 `click` <MyButton> 选择本地文件夹（omp.sessionSyncPickDir） → `chooseTargetDir`
- L321 `click` <MyButton> （无文案） → `runPull`
- L258 `v-model` <select> → `selectedProject`
- 直接命令：`list_sessions` `pick_directory` `remote_session_list`
- 可达命令数：18
- 引用文案键数：24

</details>

<details>
<summary><code>src/views/workbench/components/SlashCommandMenu.vue</code> · 4 个交互点 · 0 个 v-model · 9 个函数 · 主题 new-session/session</summary>

- L151 `mouseenter` <button> （无文案） → `emit('hover', index)`
- L151 `mousedown` <button> （无文案） → `emit('accept', index)`
- L191 `mouseenter` <button> （无文案） → `emit('hover', index)`
- L191 `mousedown` <button> （无文案） → `emit('accept', index)`
- 可达命令数：0
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/workbench/components/SubagentPanel.vue</code> · 6 个交互点 · 1 个 v-model · 8 个函数 · 主题 session</summary>

- L203 `update:model-value` <MyDialog> 后台子智能体（omp.subagentConsoleTitle） → `emit('update:modelValue', $event)`
- L221 `click` <button> （无文案） → `selectSubagent(item.id)`
- L253 `click` <MyButton> 取消（omp.subagentCancel） → `cancelSubagent(selected.id)`
- L265 `click` <button> （无文案） → `pullTranscript`
- L294 `keydown` <MyInput> 给这个子智能体发一条指示…（omp.subagentSteerPlaceholder） → `onSteerKeydown`
- L301 `click` <MyButton> 发送（omp.subagentSteerSend） → `steerSubagent`
- L294 `v-model` <MyInput> → `steerText`
- 可达命令数：20
- 引用文案键数：21

</details>

<details>
<summary><code>src/views/workbench/components/SvgChartBlock.vue</code> · 2 个交互点 · 0 个 v-model · 13 个函数 · 主题 session</summary>

- L256 `command` <MyDropdown> （无文案） → `onCommand`
- L269 `error` <img> （无文案） → `renderFailed = true`
- 直接命令：`save_export_file`
- 可达命令数：4
- 引用文案键数：16

</details>

<details>
<summary><code>src/views/workbench/components/TaskHudPanel.vue</code> · 11 个交互点 · 0 个 v-model · 14 个函数 · 主题 session</summary>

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
<summary><code>src/views/workbench/components/TaskSidePanel.vue</code> · 19 个交互点 · 0 个 v-model · 15 个函数 · 主题 session</summary>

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
<summary><code>src/views/workbench/components/TerminalDock.vue</code> · 7 个交互点 · 0 个 v-model · 10 个函数 · 主题 session</summary>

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
<summary><code>src/views/workbench/components/TerminalRunPanel.vue</code> · 1 个交互点 · 0 个 v-model · 0 个函数 · 主题 session</summary>

- L87 `click` <button> 关闭详情（omp.agentClose） → `emit('close')`
- 可达命令数：0
- 引用文案键数：9

</details>

<details>
<summary><code>src/views/workbench/components/TerminalView.vue</code> · 0 个交互点 · 0 个 v-model · 8 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 直接命令：`pty_input` `pty_resize` `pty_start` `pty_stop`
- 可达命令数：8
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/TodayUsageWidget.vue</code> · 2 个交互点 · 0 个 v-model · 6 个函数 · 主题 sidebar</summary>

- L234 `update:model-value` <MySegmented> （无文案） → `onDimChange`
- L241 `click` <button> （无文案） → `onDimChange(option.value)`
- 直接命令：`get_usage_stats`
- 可达命令数：5
- 引用文案键数：10

</details>

<details>
<summary><code>src/views/workbench/components/ToolCard.vue</code> · 5 个交互点 · 0 个 v-model · 7 个函数 · 主题 session</summary>

- L472 `click` <button> （无文案） → `toggleExpanded`
- L504 `click` <button> 查看 {path} 的改动（omp.toolOpenFileTip） → `emit('open-file', filePath)`
- L514 `click` <button> 打开预览（omp.browserPreviewOpen） → `emit('open-preview', props.tool.browserDetails)`
- L558 `click` <button> 查看第 {n} 张图片（omp.toolImageOpen） → `openImagePreview(index, $event.currentTarget)`
- L569 `close` <AppImageViewer> （无文案） → `previewOpen = false`
- 可达命令数：6
- 引用文案键数：18

</details>

<details>
<summary><code>src/views/workbench/components/ToolGroupRow.vue</code> · 4 个交互点 · 0 个 v-model · 1 个函数 · 主题 session</summary>

- L122 `click` <button> （无文案） → `toggleExpanded`
- L138 `open-file` <ToolCard> （无文案） → `(path: string) => emit('open-file', path)`
- L138 `expanded-change` <ToolCard> （无文案） → `(expanded: boolean) => emit('tool-expanded-change', tool.id, expanded)`
- L138 `open-preview` <ToolCard> （无文案） → `(details: BrowserDetailsView) => emit('open-preview', details)`
- 可达命令数：6
- 引用文案键数：3

</details>

<details>
<summary><code>src/views/workbench/components/TranscriptPane.vue</code> · 39 个交互点 · 4 个 v-model · 48 个函数 · 主题 session</summary>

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
- L1929 `v-model` <MyPopover> → `panelVisible`
- L1972 `v-model` <MyPopover> → `capabilityPanelVisible`
- L2033 `v-model` <el-input> → `nameDraft`
- L2215 `v-model` <QuestionHistoryPanel> → `sessionUi.historyOpen`
- 直接命令：`open_html_export` `open_in_app` `session_usage`
- 可达命令数：32
- 引用文案键数：67

</details>

<details>
<summary><code>src/views/workbench/components/TranscriptRawOutput.vue</code> · 5 个交互点 · 0 个 v-model · 5 个函数 · 主题 session</summary>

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
<summary><code>src/views/workbench/components/UiRequestDialog.vue</code> · 36 个交互点 · 4 个 v-model · 71 个函数 · 主题 session</summary>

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
- L1930 `v-model` <MyInput> → `selectCustomText`
- L1943 `v-model` <MyInput> → `inputValue`
- L1953 `v-model` <MyTextArea> → `editorValue`
- L2063 `v-model` <MyInput> → `askDraft(askCurrent.id).custom`
- 直接命令：`open_url` `read_image_file`
- 可达命令数：6
- 引用文案键数：44

</details>

<details>
<summary><code>src/views/workbench/components/UsageBreakdownGrid.vue</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/workbench/components/UsageSummaryRows.vue</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：7

</details>

<details>
<summary><code>src/views/workbench/components/VsCodeIcon.vue</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 session</summary>

- 模板无交互点（纯展示组件）
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/WorkflowGraphEditor.vue</code> · 10 个交互点 · 10 个 v-model · 7 个函数 · 主题 session</summary>

- L157 `click` <MyButton> （无文案） → `addStep(kind)`
- L162 `connect` <VueFlow> （无文案） → `onConnect`
- L162 `node-click` <VueFlow> （无文案） → `onNodeClick`
- L162 `pane-click` <VueFlow> （无文案） → `selectedId = ''`
- L162 `edge-double-click` <VueFlow> （无文案） → `onEdgeDoubleClick`
- L193 `click` <MyButton> 删除步骤（omp.workflowStepDelete） → `removeSelected`
- L197 `update:model-value` <MyInput> （无文案） → `renameStep`
- L209 `update:model-value` <MyTextArea> （无文案） → `selectedStep.prompt = $event`
- L230 `update:model-value` <MyInput> （无文案） → `applyMaxRepairs`
- L239 `update:model-value` <MyTextArea> （无文案） → `selectedStep.content = $event`
- L162 `v-model:nodes` <VueFlow> → `nodes`
- L162 `v-model:edges` <VueFlow> → `edges`
- L201 `v-model` <MyInput> → `selectedStep.name`
- L205 `v-model` <MySelect> → `selectedStep.kind`
- L218 `v-model` <MyInput> → `selectedStep.agent`
- L222 `v-model` <MyInput> → `selectedStep.model`
- L226 `v-model` <MyInput> → `selectedStep.thinking`
- L234 `v-model` <MyTextArea> → `schemaText`
- L249 `v-model` <MyInput> → `selectedStep.artifactName`
- L253 `v-model` <MySelect> → `selectedStep.artifactType`
- 可达命令数：0
- 引用文案键数：19

</details>

<details>
<summary><code>src/views/workbench/components/WorkflowPanel.vue</code> · 20 个交互点 · 5 个 v-model · 26 个函数 · 主题 session</summary>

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
- L861 `v-model` <MyInput> → `editorDraft.name`
- L862 `v-model` <MyInput> → `editorDraft.description`
- L869 `v-model:steps` <WorkflowGraphEditor> → `editorSteps`
- L874 `v-model` <MyTextArea> → `editorJson`
- L899 `v-model` <MyInput> → `parameterValues[name]`
- 直接命令：`agent_send` `open_in_app` `workflow_capabilities` `workflow_delete_saved` `workflow_export_script_artifacts` `workflow_get_run` `workflow_list_runs` `workflow_list_saved` `workflow_list_script_runs` `workflow_resume` `workflow_save_saved` `workflow_stop` `workflow_write_pending_script`
- 可达命令数：25
- 引用文案键数：56

</details>

<details>
<summary><code>src/views/workbench/components/WorktreeListDialog.vue</code> · 4 个交互点 · 0 个 v-model · 5 个函数 · 主题 sidebar</summary>

- L137 `update:model-value` <MyDialog> Worktree 列表（omp.gitWorktreeListTitle） → `emit('update:modelValue', $event)`
- L165 `click` <MyButton> 打开（omp.gitWorktreeOpen） → `reveal(entry)`
- L168 `click` <MyButton> 移除（omp.gitWorktreeRemove） → `remove(entry)`
- L184 `click` <MyButton> 刷新（omp.gitRefresh） → `load()`
- 直接命令：`git_worktree_list` `git_worktree_remove` `open_in_app`
- 可达命令数：8
- 引用文案键数：19

</details>

<details>
<summary><code>src/views/workbench/components/composer-extras.ts</code> · 0 个交互点 · 0 个 v-model · 29 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`isImagePath` `baseName` `nextImageId` `stripDataUrl` `fileToImage` `composerStateKey` `saveComposerState` `takeComposerState` `discardComposerState` `clearSubmittedComposerState` `useComposerExtras` `attach` `removeAttachment` `addAttachmentPaths` `addImage` `removeImage` `addImageFiles` `addImagePath` `addDroppedPathsSplit` `handlePaste` `buildImages` `buildQueuedImages` `attachmentSummary` `attachmentPaths` `optimizeDraft` `restoreOriginal` `buildMessage` `resetAfterSend` `takeModeDirectiveCommit`
- 直接命令：`clipboard_file_paths` `read_image_file`
- 可达命令数：19
- 引用文案键数：9

</details>

<details>
<summary><code>src/views/workbench/components/composer-more.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/guard-injection.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 session</summary>

- 导出/顶层函数：`guardInjectionFor` `ruleCountFor`
- 直接命令：—
- 可达命令数：11
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/pending-jump.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 session</summary>

- 导出/顶层函数：`setPendingJumpForTask` `claimPendingJump` `pendingJumpOf` `takePendingJump`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/prompt-history.ts</code> · 0 个交互点 · 0 个 v-model · 9 个函数 · 主题 new-session</summary>

- 导出/顶层函数：`pushPromptHistory` `seedPromptHistory` `stripInjectedPrompt` `stepPromptHistory` `discardPromptHistory` `exitPromptHistory` `promptHistoryOptions` `usePromptHistoryList` `resetPromptHistoryCursor`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/session-branch.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 session</summary>

- 导出/顶层函数：`choiceOf` `resolveNewSessionBranch` `sameBranchChoice`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/session-ui-state.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 session</summary>

- 导出/顶层函数：`defaults` `openSidePanel` `closeSidePanel` `entryFor` `useSessionUi` `discardSessionUi`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/stats-breakdown.ts</code> · 0 个交互点 · 0 个 v-model · 2 个函数 · 主题 session</summary>

- 导出/顶层函数：`toModelRows` `sumTokens`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/stats-summary.ts</code> · 0 个交互点 · 0 个 v-model · 3 个函数 · 主题 session</summary>

- 导出/顶层函数：`cacheHitRateOf` `totalOf` `emptySummary`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/task-hud.ts</code> · 0 个交互点 · 0 个 v-model · 22 个函数 · 主题 session</summary>

- 导出/顶层函数：`compact` `isBackgroundArgs` `terminalCommandFull` `runStateOf` `subagentStateOf` `liveSubagent` `liveStateOf` `parseArgsRecord` `subagentTypeOf` `batchTaskEntries` `agentLabel` `agentPrompt` `agentElapsedMs` `escapeRegExp` `translateTaskText` `applyGlossary` `currentTurnTools` `currentTurnHasTodo` `turnsOf` `subagentTiming` `summarizeTools` `formatClockTime`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/temp-prompts.ts</code> · 0 个交互点 · 0 个 v-model · 10 个函数 · 主题 session</summary>

- 导出/顶层函数：`storageKeyOf` `newId` `parse` `persist` `entryFor` `useTempPrompts` `addTempPrompt` `removeTempPrompt` `restoreTempPrompt` `discardTempPrompts`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-collapsible-row.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 session</summary>

- 导出/顶层函数：`naturalWidth` `useCollapsibleRow` `measure` `tryFlip` `scheduleMeasure`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-dictation.ts</code> · 0 个交互点 · 0 个 v-model · 11 个函数 · 主题 new-session</summary>

- 导出/顶层函数：`useDictation` `fail` `failStart` `detachCapture` `settle` `onDictationFrame` `prepareModel` `start` `enableAndStart` `stop` `toggle`
- 直接命令：`save_omp_config_entries`
- 可达命令数：7
- 引用文案键数：6

</details>

<details>
<summary><code>src/views/workbench/components/use-file-mentions.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`fileMentionListboxId` `fileMentionOptionId` `useFileMentions` `listRootEntries` `move` `accept` `handleKeydown`
- 直接命令：—
- 可达命令数：26
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-git-status.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 session</summary>

- 导出/顶层函数：`useWorkspaceGitStatus` `refresh` `syncTimer` `start` `stop` `onWorkspaceChanged`
- 直接命令：`git_status`
- 可达命令数：23
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-slash-commands.ts</code> · 0 个交互点 · 0 个 v-model · 10 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`slashCommandListboxId` `slashCommandOptionId` `sortBySource` `useSlashCommands` `activeCount` `fixLeadingDunhao` `move` `replaceSpan` `accept` `handleKeydown`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-subagent-transcript.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 session</summary>

- 导出/顶层函数：`trimSubagentMessages` `useSubagentTranscript` `stopPolling` `startPolling` `clear` `pull`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/workbench/components/use-text-drag.ts</code> · 0 个交互点 · 0 个 v-model · 23 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`buildDropText` `insertDraftText` `ensureGhost` `ghostText` `showGhost` `moveGhost` `hideGhost` `setTarget` `dropTargetAt` `finishDrag` `lineAttr` `lineOfNode` `onSelectionChange` `textOf` `onMove` `onUp` `onCancel` `onDragStart` `useTreeDrag` `start` `selectionPayload` `useSelectionDrag` `begin`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-welcome-dictation.ts</code> · 0 个交互点 · 0 个 v-model · 5 个函数 · 主题 new-session</summary>

- 导出/顶层函数：`useWelcomeDictation` `clearIdleTimer` `dispose` `ensureSession` `promise`
- 直接命令：—
- 可达命令数：18
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-composer.ts</code> · 0 个交互点 · 0 个 v-model · 15 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`useWorkbenchComposer` `changeWelcomeMaxCost` `openWelcomeImagePreview` `syncWelcomeCursor` `refreshWelcomeModels` `ensureWelcomeModelsFresh` `onWelcomeModeCommand` `selectorOf` `optimizeWelcomeDraft` `restoreWelcomeDraft` `onWelcomeMoreAction` `openUsage` `openModelSettings` `openPersonaSettings` `welcomeGoalScope`
- 直接命令：—
- 可达命令数：44
- 引用文案键数：18

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-drop.ts</code> · 0 个交互点 · 0 个 v-model · 4 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`useWorkbenchDrop` `addDroppedPaths` `onHtmlDragOver` `onHtmlDrop`
- 直接命令：—
- 可达命令数：3
- 引用文案键数：3

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-files.ts</code> · 0 个交互点 · 0 个 v-model · 13 个函数 · 主题 session</summary>

- 导出/顶层函数：`useWorkbenchFiles` `openGitAtFile` `openSessionChange` `openBrowserPreview` `confirmDiscardFileDraft` `onOpenFileTree` `onOpenFilePreview` `openGitPanelSurface` `onOpenGitPanel` `openRemoteFileTree` `cwd` `detail` `raw`
- 直接命令：—
- 可达命令数：7
- 引用文案键数：8

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-panels.ts</code> · 0 个交互点 · 0 个 v-model · 16 个函数 · 主题 home/session</summary>

- 导出/顶层函数：`useWorkbenchPanels` `toggleInfoBar` `openSessionInfo` `openAgentTab` `openRunTab` `stopAgentRun` `stopTerminalRuns` `openBtwTab` `clearTaskPanelNotifications` `gridColumns` `clampSplit` `startSideResize` `onSideResizerKeydown` `onMove` `sideRatio` `onUp`
- 直接命令：—
- 可达命令数：5
- 引用文案键数：11

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-plan.ts</code> · 0 个交互点 · 0 个 v-model · 9 个函数 · 主题 session</summary>

- 导出/顶层函数：`createWorkbenchPlanState` `clearWorkbenchPlanState` `useWorkbenchPlan` `planSavedFor` `restorePlanMode` `runPlanConfirm` `onPlanNotesChange` `runPlanAnnotate` `approvePlanByTyping`
- 直接命令：`set_plan_pending`
- 可达命令数：6
- 引用文案键数：5

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-projects.ts</code> · 0 个交互点 · 0 个 v-model · 18 个函数 · 主题 home</summary>

- 导出/顶层函数：`useWorkbenchProjects` `askProjectType` `closeTypeChoice` `confirmTypeChoice` `onTypeChoiceVisible` `openLiveSession` `toggleTerminal` `openMyTerminal` `openWith` `onOpenWithCommand` `onCreateProject` `createProject` `switchProject` `onCreateRemoteProject` `openRemoteHostSettings` `onRemoteProjectSaved` `push` `trimmed`
- 直接命令：`open_in_app` `pick_directory`
- 可达命令数：26
- 引用文案键数：13

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-remote.ts</code> · 0 个交互点 · 0 个 v-model · 7 个函数 · 主题 home/new-session</summary>

- 导出/顶层函数：`useWorkbenchRemote` `openHermesSessions` `openRemoteOmpSessions` `openRemoteSessions` `chooseRemoteOmpSession` `chooseHermesSession` `refreshRemoteHosts`
- 直接命令：—
- 可达命令数：23
- 引用文案键数：4

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-sessions.ts</code> · 0 个交互点 · 0 个 v-model · 38 个函数 · 主题 new-session/session</summary>

- 导出/顶层函数：`restartOptionsForTask` `buildWorkbenchSessions` `onSessionSwitched` `openHistoryTask` `sessionGuardPromptFor` `guardSpawnArg` `applyHeldConfig` `defaultSessionTitle` `titleFromText` `autoNameSession` `refreshPendingTasks` `stopTasksRefreshTimers` `refreshTasksSoon` `chooseWorkspace` `ensureWorkspace` `startFailedToast` `createSession` `continueInterruptedTurn` `adoptSessionFileId` `restartSession` `restartTaskSession` `recoverStalledSession` `applySessionMaxCost` `canLiveReloadMcp` `onToggleSessionMcp` `ensureMcpPendingTimer` `stopMcpPendingTimer` `drainPendingMcpApply` `applySessionMcpChange` `promptAbnormalSessions` `continueAbnormalSessions` `closeActiveTask` `releaseTaskResources` `closeTask` `useWorkbenchSessions` `willRetry` `restartSessionForMemories` `announce`
- 直接命令：`pick_directory` `set_mcp_session_override` `set_session_mcp_allowed`
- 可达命令数：56
- 引用文案键数：38

</details>

<details>
<summary><code>src/views/workbench/components/use-workbench-welcome.ts</code> · 0 个交互点 · 0 个 v-model · 17 个函数 · 主题 home</summary>

- 导出/顶层函数：`nextTemporaryTaskId` `isTemporaryTaskId` `useWorkbenchWelcome` `applyGoalDraft` `onWelcomeKeydown` `prepareSessionWorktree` `shouldOfferProjectInit` `sendWelcomeMessage` `onSessionBranched` `onComposerSent` `reconnectRemoteTask` `stopRemoteControl` `useQuickPrompt` `runSessionCommand` `runSlashCommand` `enterSession` `consumeWelcomeDraft`
- 直接命令：`git_worktree_create` `list_context_files` `remote_set_enabled`
- 可达命令数：28
- 引用文案键数：14

</details>

<details>
<summary><code>src/views/workbench/components/welcome-draft.ts</code> · 0 个交互点 · 0 个 v-model · 6 个函数 · 主题 new-session</summary>

- 导出/顶层函数：`draftKey` `loadWelcomeDraft` `saveWelcomeDraft` `goalKey` `loadWelcomeGoal` `saveWelcomeGoal`
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/components/workbench-types.ts</code> · 0 个交互点 · 0 个 v-model · 0 个函数 · 主题 session</summary>

- 导出/顶层函数：—
- 直接命令：—
- 可达命令数：0
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/composables/use-session-changes.ts</code> · 0 个交互点 · 0 个 v-model · 18 个函数 · 主题 session</summary>

- 导出/顶层函数：`gitChangeFor` `useSessionChanges` `loadSubagents` `runLoadSubagents` `loadGit` `checkpointName` `ensureBaseline` `runEnsureBaseline` `latestRef` `scheduleAfter` `previewRewind` `applyRewind` `reapplyRewind` `refresh` `syncTimer` `start` `stop` `normalize`
- 直接命令：`git_checkpoint_chain` `git_checkpoint_drop_rewind` `git_checkpoint_preview` `git_checkpoint_record_rewind` `git_checkpoint_rewind` `git_checkpoint_snapshot` `git_status`
- 可达命令数：29
- 引用文案键数：0

</details>

<details>
<summary><code>src/views/workbench/index.vue</code> · 96 个交互点 · 21 个 v-model · 4 个函数 · 主题 home/new-session/session</summary>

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
- L829 `v-model` <WorkflowPanel> → `workflowCenterOpen`
- L835 `v-model` <FlowComposeDialog> → `flowComposeOpen`
- L982 `v-model` <SubagentPanel> → `sessionUi.subagentsOpen`
- L988 `v-model` <MyDialog> → `sessionUi.btwOpen`
- L1006 `v-model` <SessionMemoriesPanel> → `sessionUi.memoriesOpen`
- L1025 `v-model` <MyDialog> → `remoteOmpSessionsOpen`
- L1034 `v-model` <MyDialog> → `hermesSessionsOpen`
- L1049 `v-model` <RemoteProjectDialog> → `remoteProjectDialogOpen`
- L1126 `v-model` <GitBranchPicker> → `newSessionBranch`
- L1140 `v-model` <MyToggle> → `newSessionWorktree`
- L1147 `v-model` <MyToggle> → `newSessionLean`
- L1211 `v-model` <GoalChip> → `welcomeGoalOpen`
- L1211 `v-model:draft-goal` <GoalChip> → `welcomeGoal`
- L1214 `v-model` <ComposerTextarea> → `welcomeDraft`
- L1388 `v-model` <ModelPicker> → `welcomeModelValue`
- L1406 `v-model` <MySelect> → `welcomeThinkingValue`
- L1443 `v-model` <SessionMemoriesPanel> → `sessionUi.memoriesOpen`
- L1502 `v-model` <SessionStatsDialog> → `statsOpen`
- L1505 `v-model` <AbnormalSessionsDialog> → `abnormalOpen`
- L1515 `v-model` <MySelect> → `typeChoice.type`
- L1517 `v-model` <ExpertTeamPicker> → `typeChoice.expertAgentNames`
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
- 主题分 8 块：主页 / 新建会话 / 左侧菜单 / 会话界面 / 设置中心 / 独立窗口 / 业务服务与配置 / 壳层与移动端；`services` 主题按目录前缀纳入 services/config/stores/composables。
- 非功能支撑文件（utils / types / api / styles / icons / languages / directives / routers 与 ECharts / MyUI / KLine / grid-utils 基础包装）列入 `SUPPORT_EXCLUDE`，不单独作为功能点验收；生产文件必须被主题或支撑排除覆盖，未归入主题的功能文件必须为 0，`--check` 会拦住。
- 模板 v-model 绑定单独统计（不计入事件数）；事件抽取口径仍为 `@xxx` / `v-on:xxx`。

