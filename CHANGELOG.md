# Changelog
## 2.24.0 - 2027-01-01

### Added

- certs/isrg-root-x1.crt
- 通知中心：事件分级 + Windows 系统 Toast（desktop-gpui/src/notification_center.rs）
- 可配置全局快捷键：解析设置里的 "Ctrl+K" 形式文本并映射到动作（desktop-gpui/src/shortcut_keys.rs）
- 运行中状态行的随机状态语：只在等待空白期显示（desktop-gpui/src/status_quips.rs）
- docs/30-perf-budget.md
- docs/README.md
- docs/perf-baseline.json
- 开机自启动：Windows 自管 `HKCU\...\Run` 项（omp-core/src/autostart.rs）
- omp-core/src/build_env.rs
- 按轮检查点：每轮提示发送前快照工作区里的脏文件（omp-core/src/checkpoint_store.rs）
- 应用控制接口的 MCP（Model Context Protocol）stdio 适配层（omp-core/src/control_mcp.rs）
- 本地模型一键接入：探测 Ollama / LM Studio（omp-core/src/local_models.rs）
- omp-core/update_pubkey.txt
- 文档与仓库事实一致性门禁：版本号、设置字段/页面数、应用控制能力数、真机 QA 统计、功能台账统计（scripts/check-doc-consistency.mjs）
- scripts/check-doc-consistency.test.mjs
- Rust 编译警告预算门禁：统计 workspace 自身 crate 的唯一编译警告数（scripts/check-rust-warnings.mjs）
- scripts/check-rust-warnings.test.mjs
- GPUI 性能基线：测量 release exe / 测试包体积与 CLI 冷启动耗时（scripts/gpui-perf-baseline.mjs）
- scripts/gpui-perf-baseline.test.mjs
- scripts/gpui-perf-budget.json
- scripts/rust-warning-budget.json
- 发版文档同步：把文档里的「当前版本」引用同步到目标版本（scripts/sync-release-docs.mjs）
- 验证发版文档同步脚本（scripts/sync-release-docs.mjs）：（scripts/sync-release-docs.test.mjs）

### Changed

- docs/17-logging-telemetry.md
- .github/workflows/ci.yml
- .gitignore
- AGENTS.md
- README.md
- desktop-gpui/src/app.rs
- 文件树与文件预览两个标签（desktop-gpui/src/file_tree_panel.rs）
- 桌面悬浮球：独立 64×64 透明置顶小窗（对齐 Tauri `views/float-ball`）（desktop-gpui/src/float_ball.rs）
- desktop-gpui/src/lib.rs
- desktop-gpui/src/main.rs
- 浮层与滚动统一约定：限高计算 + 带常显细滚动条的滚动容器（desktop-gpui/src/overlay.rs）
- 历史问题面板：从 `get_tree` 里抽出用户提问（desktop-gpui/src/question_history.rs）
- 待提交队列面板（含 omp 原生队列只读行）与队列编辑 / 整合方案两个弹窗（desktop-gpui/src/queue_panel.rs）
- desktop-gpui/src/session_actor.rs
- 会话输入卡上方的文件变更胶囊：只累计本会话改过的文件（desktop-gpui/src/session_changes_pill.rs）
- 通用设置 8 页：语言、启动、运行时、网络代理、通知、快捷键、隐私、诊断（desktop-gpui/src/settings/general_view.rs）
- desktop-gpui/src/settings/labels.json
- 模型与对话：供应商、模型、登录/登录捕获与上下文阈值（desktop-gpui/src/settings/models_view.rs）
- desktop-gpui/src/settings/settings-fields.json
- desktop-gpui/src/settings/state.rs
- 使用统计页：概览、整年热力图、区间构成与趋势、分模型 / 供应商 / 项目明细（desktop-gpui/src/settings/usage_view.rs）
- desktop-gpui/src/settings/view.rs
- 工作区：项目、终端、远程开发、omp 配置浏览与远程访问配置（desktop-gpui/src/settings/workspace_view.rs）
- desktop-gpui/src/sidebar_view.rs
- 右上任务 HUD：任务 / 终端 / 我的终端 / 子智能体计数芯片（desktop-gpui/src/task_hud.rs）
- 底部终端坞：按归属（会话 id 或 `welcome:<cwd>`）各一套终端标签（desktop-gpui/src/terminal_dock.rs）
- 转录区顶部状态条：会话状态呼吸点、用时/速度/本会话用量读数、（desktop-gpui/src/transcript_status_bar.rs）
- 会话对话行模型：把消息流压成稳定 key 的行（desktop-gpui/src/transcript_store.rs）
- 会话对话视图：基于 [`TranscriptStore`] 的行模型增量渲染（desktop-gpui/src/transcript_view.rs）
- desktop-gpui/src/workbench.rs
- desktop-gpui/tests/status_window.rs
- docs/15-manual-qa.md
- docs/16-settings-redesign.md
- docs/18-home-behavior-baseline.md
- docs/19-gpui-home-parity.md
- docs/20-gpui-feature-inventory.md
- docs/23-gpui-migration-method.md
- docs/24-rpc-compat.md
- docs/25-app-control-contract.md
- docs/26-omp-feature-integration.md
- docs/28-gpui-optimization-plan.md
- docs/gpui-feature-status.json
- docs/gpui-session-handoff.md
- docs/manual-qa.json
- omp-core/build.rs
- 应用更新链路：抓 Gitee release 列表页解析最新发布（omp-core/src/app_update.rs）
- Shared ompDesktop runtime. Hosts provide paths（omp-core/src/lib.rs）
- ompDesktop 路径护栏（以 omp 扩展形式加载）（omp-core/src/ompdesktop_path_guard.js）
- 智能计划识别：从消息流里找出完整产出的计划卡片与待确认计划（omp-core/src/plan_detect.rs）
- 会话界面内存状态：按会话 id 隔离（omp-core/src/session_ui_state.rs）
- 遥测上报：封闭事件、同意状态、限流队列与 HTTPS 发送（omp-core/src/telemetry_client.rs）
- 使用统计：扫描全部会话 JSONL（omp-core/src/usage.rs）
- 为 OMP Desktop GPUI 创建 Gitee release 并上传发布产物（scripts/publish-gitee-release.mjs）
- scripts/publish-gitee-release.test.mjs

## 2.23.0 - 2027-01-01

### Added

- 计划批注：块级摘录、反馈正文拼装与草稿存储（omp-core/src/plan_annotations.rs）

### Changed

- desktop-gpui/src/app.rs
- 会话内 Git 面板：对齐 Tauri 版的变更 / 分支 / 历史三页与内联 Diff（desktop-gpui/src/git_panel.rs）
- desktop-gpui/src/goal_dialog.rs
- desktop-gpui/src/lib.rs
- desktop-gpui/src/main.rs
- desktop-gpui/src/model_picker.rs
- desktop-gpui/src/session_actor.rs
- 会话上下文/能力两类 Popover 的内容函数与数据：纯展示组件（desktop-gpui/src/session_panels.rs）
- 右侧会话侧栏：Git / 文件 / 文件预览 / 浏览器预览 / 子智能体 / 终端 / 会话变更（desktop-gpui/src/session_side_panel.rs）
- Local prompt（desktop-gpui/src/settings/prompts_view.rs）
- desktop-gpui/src/settings/store.rs
- desktop-gpui/src/sidebar_view.rs
- 转录区顶部状态条：会话状态呼吸点、用时/速度/本会话用量读数、（desktop-gpui/src/transcript_status_bar.rs）
- 会话对话行模型：把消息流压成稳定 key 的行（desktop-gpui/src/transcript_store.rs）
- 会话对话视图：基于 [`TranscriptStore`] 的行模型增量渲染（desktop-gpui/src/transcript_view.rs）
- 欢迎页草稿、斜杠命令与文件引用的纯逻辑（desktop-gpui/src/welcome_state.rs）
- desktop-gpui/src/welcome_view.rs
- desktop-gpui/src/workbench.rs
- docs/gpui-feature-status.json
- 会话目录：优先复用桌面端索引（omp-core/src/catalog.rs）
- 应用自有控制接口：能力目录、权限判定、审计、服务发现与模型提示（omp-core/src/control.rs）
- Tauri 与 GPUI 之间的本地数据桥（omp-core/src/desktop_transfer.rs）
- Shared ompDesktop runtime. Hosts provide paths（omp-core/src/lib.rs）
- omp-core/src/omp_bin.rs
- omp 安装状态检查与静默更新：定位可执行文件、解析版本号、推断安装渠道、后台执行更新（omp-core/src/omp_env.rs）
- 会话文字记录与帧合并（omp-core/src/session_transcript.rs）
- 会话界面内存状态：按会话 id 隔离（omp-core/src/session_ui_state.rs）
- 超长工具输出落盘：超过 24 行或 4000 字节的输出写文件（omp-core/src/tool_output.rs）
- 轮次（一问一答）统计：耗时与 token 消耗（omp-core/src/turn_stats.rs）

## 2.22.1 - 2027-01-01

### Fixed

- 应用内自动更新失败：更新脚本去掉 DETACHED_PROCESS，等主进程真正退出后再静默安装（omp-core/src/app_update.rs）

## 2.22.0 - 2027-01-01

### Added

- STAGE_WORK_LOG.md
- 原生文件对话框后端：把 Windows 的同步模态对话框放到独立线程执行（desktop-gpui/src/file_dialog_backend.rs）
- 设置面板统一滑块：轨道下方加 5 个刻度点（四等分）、当前值位置点和两端范围标注（desktop-gpui/src/settings/slider.rs）
- docs/28-gpui-optimization-plan.md
- docs/29-platform-policy.md
- plan.md

### Changed

- README.md
- desktop-gpui/build.rs
- desktop-gpui/src/app.rs
- 文件树与文件预览两个标签（desktop-gpui/src/file_tree_panel.rs）
- 桌面悬浮球：独立 64×64 透明置顶小窗（对齐 Tauri `views/float-ball`）（desktop-gpui/src/float_ball.rs）
- desktop-gpui/src/git_dialog.rs
- 会话内 Git 面板：对齐 Tauri 版的变更 / 分支 / 历史三页与内联 Diff（desktop-gpui/src/git_panel.rs）
- 主页/侧栏运行时弹层：关于与更新、omp 安装引导、遥测同意、异常会话启动恢复、（desktop-gpui/src/home_dialogs.rs）
- desktop-gpui/src/lib.rs
- 项目栏右侧的「运行中会话」面板：跨项目存活会话的计数与列表（desktop-gpui/src/live_sessions.rs）
- desktop-gpui/src/main.rs
- 资源占用明细面板：页脚悬停浮层与「进程性能」对话框共用（desktop-gpui/src/perf_panel.rs）
- desktop-gpui/src/project_ops.rs
- 历史问题面板：从 `get_tree` 里抽出用户提问（desktop-gpui/src/question_history.rs）
- 待提交队列面板（含 omp 原生队列只读行）与队列编辑 / 整合方案两个弹窗（desktop-gpui/src/queue_panel.rs）
- desktop-gpui/src/reliability.rs
- desktop-gpui/src/session_actor.rs
- 会话输入卡上方的文件变更胶囊：只累计本会话改过的文件（desktop-gpui/src/session_changes_pill.rs）
- 会话上下文/能力两类 Popover 的内容函数与数据：纯展示组件（desktop-gpui/src/session_panels.rs）
- 右侧会话侧栏：Git / 文件 / 文件预览 / 浏览器预览 / 子智能体 / 终端 / 会话变更（desktop-gpui/src/session_side_panel.rs）
- 外观设置 5 页：主题与配色、字体与密度、布局与信息、窗口与背景、悬浮球（desktop-gpui/src/settings/appearance_view.rs）
- 数据与系统：回收站、配置目录、应用控制、关于与配额（desktop-gpui/src/settings/data_view.rs）
- 通用设置 8 页：语言、启动、运行时、网络代理、通知、快捷键、隐私、诊断（desktop-gpui/src/settings/general_view.rs）
- desktop-gpui/src/settings/labels.json
- desktop-gpui/src/settings/mod.rs
- desktop-gpui/src/settings/model.rs
- 模型与对话：供应商、模型、登录/登录捕获与上下文阈值（desktop-gpui/src/settings/models_view.rs）
- desktop-gpui/src/settings/settings-fields.json
- desktop-gpui/src/settings/state.rs
- desktop-gpui/src/settings/store.rs
- desktop-gpui/src/settings/view.rs
- desktop-gpui/src/sidebar_view.rs
- 右上任务 HUD：任务 / 终端 / 我的终端 / 子智能体计数芯片（desktop-gpui/src/task_hud.rs）
- 底部终端坞：按归属（会话 id 或 `welcome:<cwd>`）各一套终端标签（desktop-gpui/src/terminal_dock.rs）
- 对话正文 Markdown 增强：链接点击（本地路径 / 外链）、代码块自定义渲染（desktop-gpui/src/transcript_markdown.rs）
- 转录区顶部状态条：会话状态呼吸点、用时/速度/本会话用量读数、（desktop-gpui/src/transcript_status_bar.rs）
- 会话对话行模型：把消息流压成稳定 key 的行（desktop-gpui/src/transcript_store.rs）
- 会话对话视图：基于 [`TranscriptStore`] 的行模型增量渲染（desktop-gpui/src/transcript_view.rs）
- 扩展 UI 请求（`extension_ui_request`）方法识别、应答字段映射与展示层汉化（desktop-gpui/src/ui_request.rs）
- 欢迎页草稿、斜杠命令与文件引用的纯逻辑（desktop-gpui/src/welcome_state.rs）
- desktop-gpui/src/welcome_view.rs
- desktop-gpui/src/workbench.rs
- desktop-gpui/tests/status_window.rs
- docs/26-omp-feature-integration.md
- docs/gpui-session-handoff.md
- 自动压缩 / 空闲退出 / 存活会话上限的纯判定层（对应 Tauri `useAutoCompact.ts` 与 `session-registry.ts`）（omp-core/src/auto_compact.rs）
- 会话目录：优先复用桌面端索引（omp-core/src/catalog.rs）
- Git 操作封装：状态、diff、暂存、提交、分支、历史与远程操作（omp-core/src/git_ops.rs）
- omp 安装状态检查与静默更新：定位可执行文件、解析版本号、推断安装渠道、后台执行更新（omp-core/src/omp_env.rs）
- 当前进程树的真实 CPU / 内存采样（omp-core/src/perf.rs）
- 会话文字记录与帧合并（omp-core/src/session_transcript.rs）
- 轮次（一问一答）统计：耗时与 token 消耗（omp-core/src/turn_stats.rs）
- omp-recommended.json

## 2.21.1 - 2026-12-31

### Changed

- 新增 Gitee Release 发布脚本，打包流程自动创建 Release 并上传安装包、便携包与 SHA256SUMS
- 设置导航选中域内联展开子页，移除独立「当前分区页面」列表

### Fixed

- 修复「检查更新」检测不到新版本：缓存按发布源校验、手动检查强制刷新、空发布页统一报错

## 2.21.0 - 2026-12-31

### Added

- 应用控制接口：127.0.0.1 HTTP 服务与隐藏 control 子命令，支持能力目录、权限确认、审计、异步作业与回收站
- 配额查询：多供应商适配器、声明式提取与 JS 脚本引擎，设置中心配额页与后台轮询
- 本地日志与遥测：日志轮转、落盘脱敏、panic 兜底、诊断导出与遥测 v2 上报
- 模型发现与模型预设：供应商模型清单拉取、模型偏好与模型选择器
- 悬浮球、命令面板、流程库、技能市场、会话记忆、历史问题、后台任务与子智能体面板
- 会话统计、Git 面板、文件树、终端坞、会话侧栏与 SVG 图表渲染
- Windows NSIS 安装包脚本与应用图标，支持正式与测试双渠道安装包

### Changed

- 设置中心 6 域 35 子页重做：外观、模型与对话、扩展、通用、数据与系统、工作区
- 升级 my-gpui-kit 至 v0.13.0、gpui-kit 1.2.0，推荐 omp 版本升至 19.9.0

### Fixed

- 修复终端 PowerShell 生命周期、全局快捷键与命令面板关闭、设置搜索排序

### Security

- 日志与诊断导出统一脱敏，凭据不进日志

