## 待发布条目

- 🛠️ desktop-gpui/src/app.rs
- 🛠️ 会话内 Git 面板：对齐 Tauri 版的变更 / 分支 / 历史三页与内联 Diff（desktop-gpui/src/git_panel.rs）
- 🛠️ desktop-gpui/src/goal_dialog.rs
- 🛠️ desktop-gpui/src/lib.rs
- 🛠️ desktop-gpui/src/main.rs
- 🛠️ desktop-gpui/src/model_picker.rs
- 🛠️ desktop-gpui/src/session_actor.rs
- 🛠️ 会话上下文/能力两类 Popover 的内容函数与数据：纯展示组件（desktop-gpui/src/session_panels.rs）
- 🛠️ 右侧会话侧栏：Git / 文件 / 文件预览 / 浏览器预览 / 子智能体 / 终端 / 会话变更（desktop-gpui/src/session_side_panel.rs）
- 🛠️ Local prompt（desktop-gpui/src/settings/prompts_view.rs）
- 🛠️ desktop-gpui/src/settings/store.rs
- 🛠️ desktop-gpui/src/sidebar_view.rs
- 🛠️ 转录区顶部状态条：会话状态呼吸点、用时/速度/本会话用量读数、（desktop-gpui/src/transcript_status_bar.rs）
- 🛠️ 会话对话行模型：把消息流压成稳定 key 的行（desktop-gpui/src/transcript_store.rs）
- 🛠️ 会话对话视图：基于 [`TranscriptStore`] 的行模型增量渲染（desktop-gpui/src/transcript_view.rs）
- 🛠️ 欢迎页草稿、斜杠命令与文件引用的纯逻辑（desktop-gpui/src/welcome_state.rs）
- 🛠️ desktop-gpui/src/welcome_view.rs
- 🛠️ desktop-gpui/src/workbench.rs
- 🛠️ docs/gpui-feature-status.json
- 🛠️ 会话目录：优先复用桌面端索引（omp-core/src/catalog.rs）
- 🛠️ 应用自有控制接口：能力目录、权限判定、审计、服务发现与模型提示（omp-core/src/control.rs）
- 🛠️ Tauri 与 GPUI 之间的本地数据桥（omp-core/src/desktop_transfer.rs）
- 🛠️ Shared ompDesktop runtime. Hosts provide paths（omp-core/src/lib.rs）
- 🛠️ omp-core/src/omp_bin.rs
- 🛠️ omp 安装状态检查与静默更新：定位可执行文件、解析版本号、推断安装渠道、后台执行更新（omp-core/src/omp_env.rs）
- 🛠️ 会话文字记录与帧合并（omp-core/src/session_transcript.rs）
- 🛠️ 会话界面内存状态：按会话 id 隔离（omp-core/src/session_ui_state.rs）
- 🛠️ 超长工具输出落盘：超过 24 行或 4000 字节的输出写文件（omp-core/src/tool_output.rs）
- 🛠️ 轮次（一问一答）统计：耗时与 token 消耗（omp-core/src/turn_stats.rs）
- ✨ 计划批注：块级摘录、反馈正文拼装与草稿存储（omp-core/src/plan_annotations.rs）

baseline: v2.22.1
