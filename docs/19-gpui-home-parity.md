# 19 · GPUI 主页对齐差异台账

> `18-home-behavior-baseline.md` 是主页迁移的**规格**；本文是 GPUI 版（原 `gpui-new` 分支，现 `main`）对照该规格的
> **差异台账**：逐条记录「差异是什么、代码在哪、怎么修的、怎么验的」。
>
> 建立时间：2026-12-23。核实方式：逐文件读源码 + 构建、启动真实窗口走查。
> 行号以修复前的源码为准（`desktop-gpui/src/` 下文件，省略前缀）。
>
> 状态取值：`待修复` / `已修复` / `降级`（GPUI 无等价平台能力，按台账写明的方式降级）。

## 0. 核实基线

| 项 | 修复前 |
| --- | --- |
| `cargo test -p desktop-gpui --lib` | 198 通过，0 失败 |
| 编译警告 | `sidebar_view.rs:1545` 不可达模式（两个 `"restore"` 分支） |
| 工作树 | 约 40 个已跟踪文件有未提交修改、30 多个未跟踪文件（本轮之前的既有状态） |

## 1. 侧栏（对照 docs/18 第 2 章）

| # | 区域 | Tauri 现状 | GPUI 修复前 | 修复前位置 | 状态 |
| --- | --- | --- | --- | --- | --- |
| 1 | 搜索 | 动作行「搜索 Ctrl+K」，打开全局命令面板 | 侧栏内联过滤输入框；Ctrl+K 打开「历史会话」弹窗 | `sidebar_view.rs:2349-2363`、`workbench.rs:3083-3098`、`app.rs:695` | 已修复（见 5.4） |
| 2 | 流程库徽标 | 动作行右侧有待审草稿数徽标 | 无徽标（`sidebar_action` 没有徽标槽位） | `sidebar_view.rs:2365-2373`、`2182-2216` | 待修复（原因：待审草稿数徽标尚未实现或核对） |
| 3 | 顶排「使用统计」 | 刷新用量后跳设置用量页 | 变成用量卡显隐开关，与页脚开关同一事件 | `sidebar_view.rs:2303-2310`、`1368-1372` | 已修复（见 5.4） |
| 4 | 顶排「快捷键」 | 气泡弹层列 8 条真实快捷键 | 居中「帮助」弹窗，列 5 条，其中 Ctrl+F、Ctrl+P 没有实现 | `sidebar_view.rs:3661-3685`、`3893-3898` | 已修复（见 5.4） |
| 5 | 视图切换右侧 | 3 枚：定位当前会话、刷新（刷新中转圈禁用）、全部收起或展开 | 只有刷新，且没有刷新中状态 | `sidebar_view.rs:2392-2443`、`2168-2180` | 已修复（见 5.4） |
| 6 | 时间视图 | 预览 6 条并保留全部运行中；行下第二行显示项目名 | 预览 30 条、不保留运行中、无项目名 | `sidebar_view.rs:2467-2503`、`2875` | 待修复（原因：预览条数、保留运行中与第二行项目名未核对） |
| 7 | 会话行元素 | 待确认琥珀态、保活空心环、失败原因提示、远程与精简与人格标记、置顶加粗、标注为底色加左侧色条；状态点呼吸 | 以上全部没有；标注只是 7px 彩点 | `sidebar_view.rs:2875-3044` | 已修复（见 5.4） |
| 8 | 会话行三点菜单 | 没有三点菜单，行操作全在右键菜单 | 多了三点下拉，与右键菜单重复 | `sidebar_view.rs:3046-3100` | 已修复（见 5.4） |
| 9 | 会话右键菜单 | 11 项固定顺序，含保活、取消异常标识 | 9 项，缺这两项，顺序不同；二级色板键名经 `replace('-', "_")` 后对不上处理分支 | `sidebar_actions.rs:17-83`、`sidebar_view.rs:1519-1607`、`3191` | 已修复（见 5.4） |
| 10 | 项目组头 | 有文件树钮；菜单只走右键 | 没有文件树钮；多了三点下拉 | `sidebar_view.rs:2604-2873`、`3203-3300` | 已修复（见 5.4） |
| 11 | 项目右键菜单 | 远程项目只有 3 项；批量归档在有会话时可用并进入勾选模式 | 所有项目同一套 10 项，本机项目也显示「移除登记（远程）」；批量归档直接弹确认框 | `sidebar_view.rs:3102-3201`、`1609-1715` | 已修复（见 5.4） |
| 12 | 批量模式 | 项目菜单「批量归档会话」进入勾选模式；组内批量条；点行即勾选；Esc 退出 | 组件齐全但 `ToggleBatch` 没有任何触发点；批量条挂在侧栏根而不是组内；批量态点行仍打开会话 | `sidebar_view.rs:1134`、`1272-1300`、`3302-3342`、`2946-2957` | 已修复（见 5.4） |
| 13 | 组内空态与折叠 | 空态两种文案；折叠时组内容整块不渲染；药丸行仅项目视图 | 没有组内空态；折叠后仍渲染药丸行；标签视图也渲染药丸行 | `sidebar_view.rs:2828-2872` | 已修复（见 5.4） |
| 14 | 标签视图拖拽 | 标签组与组内项目两级都可拖拽排序 | 只有组内项目可拖 | `sidebar_view.rs:2510-2553`、`2662-2682` | 待修复（原因：标签组拖拽排序未核对） |
| 15 | 今日用量卡 | 卡片内只有维度切换可点；明细 3 行超出可滚；带色点 | 多了一枚刷新按钮；明细先截 3 行再给滚动容器；没有色点 | `sidebar_view.rs:3344-3565` | 已修复（见 5.4） |
| 16 | 页脚 | 8 项：版本、更新小绿点、CPU 内存（悬停明细）、释放空闲、占位、用量开关、远程访问、反馈 | 缺更新绿点；读数没有悬停明细；远程访问落到空面板；反馈开成诊断；释放空闲没有确认 | `sidebar_view.rs:3567-3643`、`1303-1319`、`1440-1460` | 待修复（原因：更新绿点、悬停明细与释放空闲确认未核对；本轮新增关于/性能入口） |
| 17 | 收起、调宽、抽屉 | 收起真正折叠并持久化；键盘可调宽并带无障碍属性；窄窗抽屉有遮罩与焦点陷阱 | 桌面宽度下收起无效、无折叠持久化；拖拽条没有键盘与无障碍；抽屉 `modal(false)` | `app.rs:471-620`、`sidebar_view.rs:1321-1325` | 已修复（见 5.2） |
| 18 | 顶排拖动区 | 顶排整行可拖动窗口 | 没有拖动区 | `sidebar_view.rs:2248-2386` | 已修复（见 5.1） |

## 2. 项目栏、欢迎态、会话窗口

| 区域 | Tauri 现状 | GPUI 修复前 | 修复前位置 | 状态 |
| --- | --- | --- | --- | --- |
| 项目栏右侧 | 只有运行中会话面板、打开方式、Git、终端（运行中绿点）、会话统计 | 多出切换主题、帮助与诊断、设置三枚；「运行中会话」打开历史会话弹窗；终端没有运行中绿点 | `workbench.rs:2448-2466`、`app.rs:695` | 已修复（见 5.1） |
| 项目栏分支 chip | worktree 时高亮带徽标；有精简徽标 | 都没有 | `workbench.rs:2510-2526` | 已修复（见 5.1） |
| 项目栏会话名 | 单击开合信息栏，双击开会话详情 | 只有单击 | `workbench.rs:2528-2543` | 已修复（见 5.1） |
| 欢迎态下半部 | 快捷提示条、输入卡之后还有快捷动作 chips 和记忆面板 | 只有前三项 | `welcome_view.rs:98-139` | 已修复（见 5.7） |
| 欢迎态工具行 | 有语音听写；支持文件拖入遮罩和粘贴图片 | 没有语音；附件只能走文件选择器 | `welcome_view.rs:516-594`、`app.rs:1043-1057` | 已修复（见 5.7：文件拖入遮罩/附件计数/远程拦截与语音听写均已接入；图片粘贴沿用附件入口） |
| 精简开关文案 | 「精简」 | 写成「简洁」（3 处） | `welcome_view.rs:366`、`653-655`、`session_actor.rs:1525` | 待修复（原因：三处文案未核对） |
| 会话窗口对话流 | Markdown 渲染、代码高亮、工具卡片、思考块、虚拟滚动 | 纯文本卡片（标题行 + 一行原文），每帧克隆全部消息 | `workbench.rs:2747-2827` | 已修复（见 5.6） |
| 会话窗口功能区 | 任务 HUD、右侧会话侧栏（Git、文件树、文件预览、浏览器预览、智能体详情、终端、会话变更）、底部终端坞、侧问、子智能体控制台、会话记忆面板、历史问题面板 | 全部没有 | — | 已修复（见 5.1） |
| 终端与 Git 形态 | 终端是底部坞；Git 是右侧侧栏的一个标签 | 都是居中弹窗；`OpenSidePanel` 直接等同打开 Git 弹窗且没有任何发出点 | `app.rs:988-992`、`dialogs.rs:421`、`git_dialog.rs:524-526` | 待修复（原因：坞/侧栏形态已建，但打开入口与双形态未整体核对） |
| 会话态输入卡 | 顶部有快捷提示词条 | 没有（欢迎态有） | `welcome_view.rs:766-822` | 待修复（原因：快捷提示词条仍只在欢迎态渲染） |

## 3. 按钮打开的不是对应功能

| 按钮 | 期望 | GPUI 修复前 | 修复前位置 | 状态 |
| --- | --- | --- | --- | --- |
| 页脚「远程访问」 | 远程访问面板 | 面板落到 `Panel::None`，无反应 | `sidebar_view.rs:3620-3628`、`1303-1316` | 已修复（见 5.4） |
| 页脚「反馈」 | 反馈对话框 | 打开诊断弹窗（与版本钮同一事件） | `sidebar_view.rs:3629-3640`、`app.rs:698` | 已修复（见 5.4） |
| 工具行「会话记忆」「管理提示词」 | 各自打开记忆面板、提示词管理 | 两者都打开设置的提示词页 | `app.rs:972-976`、`1041-1044` | 待修复（原因：两个按钮的事件指向未核对） |
| 信息栏「详情」 | 会话详情 | 打开「修改项目」弹窗；且不经 `edit_project`，`name_input` 为空时命中 `.expect("name input")` | `app.rs:1023-1030`、`sidebar_view.rs:4811-4854` | 待修复（原因：点击路径与空输入保护未核对） |

## 4. 顺带发现的代码问题

| 问题 | 位置 | 状态 |
| --- | --- | --- |
| `session_action` 有两个 `"restore"` 分支，第二个（带运行中校验与提示）不可达 | `sidebar_view.rs:1533-1557` | 已修复（见 5.1） |
| 右键菜单二级色板选不中：`on_select` 把键名里的连字符替换成下划线，处理分支只认连字符 | `sidebar_view.rs:3191` | 已修复（见 5.4） |
| 「详情」按钮可能 panic（见第 3 章） | `sidebar_view.rs:4825` | 待修复（原因：修改项目入口与空输入保护未核对） |
| `workbench.rs` 的 `model_menu`、`composer_controls`、`composer_card` 没有调用者，与 `welcome_view.rs` 重复 | `workbench.rs:2829-3037` | 待修复（原因：死代码清理未核对） |
| `SidebarModel.show_count` 是死字段，预览上限在两处各自硬编码 | `sidebar_model.rs:56`、`sidebar_view.rs:2467`、`2640` | 待修复（原因：预览上限统一未核对） |

## 5. 修复记录

### 5.1 已完成（本轮）

核实方式：`cargo check -p desktop-gpui` 零错误、`cargo test -p desktop-gpui --lib` 234 项全过、`cargo test -p omp-core --lib` 340 项全过；真实窗口启动后用 `PrintWindow` 抓图确认渲染。

**会话窗口（差距最大的一块）**

| 项 | 落点 |
| --- | --- |
| 对话流：Markdown 渲染 + 代码复制、思考块折叠、工具卡片（参数 / 输出 / 耗时 / 编辑行数）、错误红框、复制按钮、定位脉冲 | `transcript_view.rs`（新，约 700 行）；虚拟滚动用 gpui 原生 `ListState`，只重测末尾一项 |
| 转录数据补字段：`tool_args` / `tool_result`（64 KiB 截断）/ `duration_ms` / `Transcript.tool_files` | `omp-core/src/session_transcript.rs`，新增 4 个测试 |
| 右侧会话侧栏：Git / 文件 / 文件预览 / 浏览器预览 / 智能体 / 会话变更，按主副窗口占比（20–60%，默认 30%）分栏，5px 分隔条支持拖拽/键盘/双击复位并持久化 `sideWindowSplit`；欢迎态只保留项目级面板 | `session_side_panel.rs`、`workbench.rs` |
| 文件树（懒加载、忽略构建目录、筛选转全项目搜索、@ 引用、新建文件/文件夹）与文件预览（1 MiB 上限、二进制识别、行号高亮） | `file_tree_panel.rs`，3 个测试 |
| 底部终端坞（按会话归属各一套标签、UTF-8 增量解码、200 KB 滚动缓冲、按键翻译、高度拖拽持久化） | `terminal_dock.rs`，2 个测试 |
| 右上任务 HUD（待办 / bash 统计 / 子智能体六态 + 取消） | `task_hud.rs`，4 个测试 |
| 侧问（`btw` / `btw_cancel` / `get_btw_history`，delta 追加、record 覆盖、inject 注入） | `btw_dialog.rs`，4 个测试 |
| 历史问题（`get_tree` 解析、跳转 / 复制 / 开分支、回落当前消息流） | `question_history.rs`，2 个测试 |
| 会话记忆面板（会话记忆 / 路径护栏两页签、增删改、写入会话绑定） | `memories_panel.rs` |
| 子智能体详情与控制台（`get_subagents`、`get_subagent_messages` 字节游标、取消、插话） | `agent_panels.rs` |
| 全局命令面板（Ctrl+K，全部 / 操作 / 任务 / 历史问题四档，自绘搜索行与分组列表） | `command_palette.rs`，3 个测试 |
| 会话信息栏（复制 ID、改名、打开目录、导出、分享、关闭会话） | `session_info_bar.rs` |
| 会话统计（按项目聚合今日 / 累计 / 模型分布） | `session_stats.rs`，2 个测试 |
| 运行中会话面板（三档计数 + 列表 + 结束进程） | `live_sessions.rs` |
| 反馈对话框（诊断摘要、复制诊断 / 日志、打开日志目录、新建 Issue） | `dialogs.rs` 新增 `DialogKind::Feedback` |
| 远程访问面板（如实说明未接通 + 读已有配置） | `remote_access.rs`，2 个测试 |
| 通用 RPC 桥（任意命令 + `tag` 认领 + 超时回错） | `session_actor.rs` 的 `Command::Rpc` / `Update::RpcResult` |
| 推送帧转发（`btw_delta` / `btw_record` / `subagent_lifecycle` / `subagent_progress`） | `session_actor.rs` 的 `Update::Frame` |

**项目栏**

| 项 | 落点 |
| --- | --- |
| 右侧只留运行中会话、打开方式、Git、终端、会话统计（删掉切换主题 / 帮助与诊断 / 设置三枚） | `workbench.rs` 的 `project_bar` |
| 分支 chip 在 worktree 时高亮带 `worktree` 徽标；新增精简徽标 | 同上 |
| 会话名单击开合信息栏、双击打开会话详情 | 同上（`Button::on_click` 读 `click_count`） |
| 顶排加窗口拖动区 | 同上（`window_control_area(Drag)`） |

**侧栏（部分）**

| 项 | 落点 |
| --- | --- |
| 收起侧栏在桌面宽度下真正折叠并持久化（`SettingsValues.sidebar_collapsed`）；窄窗抽屉改为 `modal(true)` 带遮罩与焦点陷阱 | `app.rs`、`sidebar_view.rs`、`settings/{store,state}.rs` |
| 删掉 `session_action` 里重复的 `"restore"` 分支（不可达警告消失） | `sidebar_view.rs` |
| 管理命令解构去掉恒假的 `else`（不可达警告消失） | `sidebar_view.rs` |
| 删掉 `Update::RpcResult` / `Update::Frame` 的重复匹配臂 | `workbench.rs` |

**共享后端**

| 项 | 落点 |
| --- | --- |
| 历史问题索引（扫描会话文件、增量缓存、2000 字上限） | `omp-core/src/prompt_index.rs`，3 个测试 |
| 应用更新检查（Gitee 列表页取 tag、语义版本比较、24 小时缓存） | `omp-core/src/app_update.rs`，3 个测试 |
| 进程分类明细（Ui / Engine / MCP / 项目工具、Top 8 进程、命令行读取） | `omp-core/src/perf.rs`，3 个测试 |
| 侧栏宽 / 主副窗口占比 / 终端坞高的持久化字段 | `settings/{store,state}.rs` |

### 5.2 仍未做（下一轮，后续轮次见 5.4/5.5/5.6/5.7）

第一轮遗留后，第二轮直接对照 Tauri 源码复刻，侧栏与收件区已按原版对齐（见 5.4）。

### 5.4 第二轮（直接读 Tauri 源码复刻）

对照 `src/layouts/WorkbenchSidebar.vue`、`SidebarSessionRow.vue`、`TodayUsageWidget.vue`、`views/workbench/index.vue`：

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| 搜索是内联输入框 | 改为动作行「搜索 Ctrl+K」，点击/快捷键打开命令面板弹窗（`SidebarEvent::OpenPalette` → `UiEvent::OpenCommandPalette`） | `sidebar_view.rs` |
| 顶排「用量统计」是切换用量卡 | 改为刷新用量后跳设置中心「使用统计」页（`Panel::Settings` + `data.usage`），用量卡显隐只留页脚开关 | `sidebar_view.rs` |
| 命令面板 / 欢迎页的用量入口开旧「今日/全部」弹窗，统计口径与 Tauri 差距大 | 删除旧用量弹窗，`UiEvent::OpenUsage`/`OpenStats` 统一走 `SidebarView::open_usage_page`；设置用量页按 Tauri `UsagePanel.vue` 重写（`usage_view.rs`） | `app.rs`、`dialogs.rs`、`settings/usage_view.rs` |
| 视图切换右侧只有刷新 | 补「定位当前会话」（Aim，展开分组 + 滚动到行 + 1.4s 高亮）、刷新、全部收起/展开（Chevron 切换，仅项目/标签视图有分组时显示） | `sidebar_view.rs`（`list_scroll` ScrollHandle + `render_list` 返回扁平分片） |
| 用量卡横向图渲染成多条 | 单条 6px 比例条（flex + gap 2px + 各段 `flex_grow`），明细行改为色点 + 模型名 + 渠道 + 用量（模型维度）/ 占比（类型维度），去掉卡内刷新按钮 | `sidebar_view.rs` |
| 会话行多出三点下拉 | 删除 `render_session_menu`，只保留右键菜单；行内补置顶加粗、标注底色 + 左侧 2px 色条、精简徽标、定位高亮 | `sidebar_view.rs` |
| 项目组头多出三点下拉、无文件树钮 | 删除 `render_project_menu`；组头补「打开项目文件树」（`SidebarEvent::OpenFileTree`）；三档状态计数改为小色点 + 数字；折叠时整块不渲染；补两种空态（新项目 / 全部归档） | `sidebar_view.rs` |
| 右键菜单项与顺序 | 会话 11 项：停止会话 / 保活 / 置顶 / 颜色标注(9 色二级) / 清除异常标识 / 重命名 / 复制 ID / 复制路径 / 复制会话 / 同步 / 归档；项目：本机 10 项（修改项目…归档项目），远程仅 3 项（置顶 / 标注 / 移除登记）；颜色二级菜单改用 `:` 分隔键，修掉 `replace('-','_')` 导致子菜单选中失效 | `sidebar_view.rs` |
| 批量归档直接弹确认 | 项目菜单「批量归档会话」进入勾选模式（`batch = true` + `batch_scope`） | `sidebar_view.rs` |
| 页脚远程访问 / 反馈落到错误面板 | 远程访问开 `Panel::Remote`（如实说明 + 读 Tauri 配置），反馈发 `UiEvent::OpenFeedback` 开 `DialogKind::Feedback` | `sidebar_view.rs`、`remote_access.rs` |
| 帮助弹窗 4 条含未实现键 | 改为 8 条真实快捷键（Enter / Shift+Enter / Ctrl+Enter / Ctrl+V / / / @ / Ctrl+K / Ctrl+N） | `sidebar_view.rs` |
| 欢迎态输入区多出「已选 0 字」、输入框带内描边 | 删除 selection chip；输入区改用 `Textarea::appearance(false).bordered(false)`（占位文本在 `ensure_composer` 设置），高度按 22 + 20×行数 autosize（欢迎 2–8 行、会话 3–14 行） | `welcome_view.rs`、`workbench.rs` |
| 输入区底栏顺序与 Tauri 不一致、宽屏也常驻「更多」 | 顺序改为 附件(+) → 语音 → 模式 → 人格 → 优化/还原/记忆/目标 → [窄屏「更多」] → 弹性 → 模型 → 思考 → 发送；「更多」仅宽度 < 560 时出现 | `welcome_view.rs` |
| 侧栏底色 / 顶排分隔线 / 列表内边距 | 侧栏底改 `glass_bg`，去掉顶排下边框，列表改 `px_2 py_3` | `sidebar_view.rs` |

验证：`cargo check -p desktop-gpui` 通过；`cargo test -p desktop-gpui --lib` **234 通过 0 失败**；启动真实窗口 + DPI-aware `PrintWindow` 截图确认（侧栏动作行/定位/收起/用量单条比例条、欢迎态输入卡与底栏、组头文件树钮均在位，无三点菜单）。

### 5.3 未核实项

- 未在真机上逐个点开新面板验证交互（只验证了渲染与编译）。侧栏 18 项修完后需要一次完整走查。
- 代码高亮：kit 的 `syntax` feature 只带 json 语法，其余语言是纯文本。要真高亮需在 `desktop-gpui/Cargo.toml` 加 `syntax-rust` / `syntax-javascript` 等 feature，本轮未改 Cargo.toml。
- 语音听写依赖系统中文语音包，未在无语音包环境验证置灰路径。

### 5.5 第三轮（全局命令面板搜索优化）

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| 只有 操作 / 任务 / 历史问题 三域，默认落在操作 | 新增 `Scope::All`（全部）为默认，四档顺序 全部 / 操作 / 任务 / 历史问题；打开时清空输入并回到全部域，后台强制刷新历史问题 | `command_palette.rs` |
| 面板 440px 且被外层 620px 圆角框包住，右侧未占满、顶部留白 | 自绘面板（不再用 kit `MyCommandPalette`），宽 620px 居中、`max_w_full`；顺序改为 搜索行 → 分隔线 → 筛选 pills → 滚动列表 | `command_palette.rs` |
| 无快捷键的行右侧有空 Kbd 框 | 仅 `shortcut` 非空时渲染 `Kbd`，其余不画 | `command_palette.rs` |
| 行标题 `text_sm`、无图标、无副标题 | 行高 16px 图标 + 15px 标题 + 12px 副标题（任务「项目 · 相对时间」；历史问题「会话标题 · 项目 · 相对时间」）+ 右侧快捷键 | `command_palette.rs` |
| `query` 字段从未同步、过滤全靠 kit 内部输入框；`poll`/`ensure_prompts` 写在 render 里 | 删除死字段与 mpsc 通道；`InputState` 值驱动过滤，`InputEvent::Change` 重置选中；历史问题改由 `cx.spawn` + `blocking_task` 事件驱动加载（打开与切域触发，60s 缓存，失败 toast 且下次重试） | `command_palette.rs` |
| ↑↓ 到边界不回绕、IME 组合期间 Enter/Esc 会误触 | 自建 `CommandPalette` key context（Esc / Enter / ↑ / ↓），循环回绕，`is_composing()` 守卫 Confirm 与 Cancel；关闭统一走 `close()` 并把焦点还给输入框；根快捷键在面板打开时只处理 Esc / Ctrl+K | `command_palette.rs`、`workbench.rs` |
| 历史问题 keywords 只有 session_id，搜会话标题/项目名无结果 | keywords 补 会话标题 + 项目名；label 截 120 字；按 `session_id` 一次构建会话索引，`ProjectsState` 每帧只读一次 | `command_palette.rs` |

验证：`cargo test --locked -p desktop-gpui --offline --lib command_palette::tests` 3 通过 0 失败（2 个纯函数测试 + 1 个窗口测试，覆盖打开、四档筛选、搜索、↑↓ 回绕、Esc 关闭还焦点、Enter 执行首行）；全量 `--lib` 244 通过，2 个失败为并发编辑中的无关用例（`sidebar_actions::tests::recycle_filters_by_kind_project_and_query`、`sidebar_view::tests::schedule_cards_are_equal_size_three_per_row`）；真实窗口隔离夹具 + `PrintWindow` 截图确认（Ctrl+K 打开、搜索「优化」跨任务与历史问题、点击「历史问题」筛选、↓ 移动高亮、Esc 关闭并还焦点到输入框）。

### 5.6 第四轮（会话窗口对话流与输入区重设计）

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| 对话流每帧克隆全部消息、纯文本卡片 | 新增行模型 `TranscriptStore`（Message / ToolGroup / TurnSummary / PlanCard / Waiting），按稳定 key 做增量 diff；`ListState` 虚拟化只渲染可视行，流式 token 更新不重建行模型 | `desktop-gpui/src/transcript_store.rs`、`desktop-gpui/src/transcript_view.rs` |
| 会话缺状态条与对话元信息 | 顶部状态条展示空闲/运行中/压缩/重试、模型、思考档、上下文占用（≥60% 警告、≥85% 危险）、本会话总耗时与总 token、排队数、消息数、展开/收起全部；错误红框独立展示 | `transcript_view.rs` |
| 消息只显示一行原文 | 用户/助手消息接 Markdown 与复制按钮；思考块按 key 折叠；工具调用按组折叠，展开显示格式化参数、限高滚动输出、耗时、编辑 `+n -m`、错误红框与运行中脉冲；回合结束展示耗时/token 汇总；补空态与等待行 | `transcript_view.rs`、`omp-core/src/turn_stats.rs` |
| 图片只显示路径，不能放大 | 消息与工具图片显示缩略图，点击开灯箱，支持 Esc、遮罩与关闭钮关闭 | `transcript_view.rs`、`workbench.rs` |
| 工具输出无限塞进内存与界面 | 超过阈值（含历史页载入）落盘到会话 `tool-outputs` 目录，卡片保留头尾摘要与完整路径；服务端仍存原始输出 | `omp-core/src/tool_output.rs`、`session_actor.rs` |
| 计划卡、确认执行与跨重启恢复缺失 | 检测计划消息生成计划卡（确认执行 / 调整建议）；待确认计划自动切「规划」并在确认后还原原模式；计划文本落盘，历史页恢复后若消息流已压缩掉则注入恢复提示 | `omp-core/src/plan_detect.rs`、`omp-core/src/session_plan.rs`、`session_actor.rs`、`workbench.rs` |
| 输入状态全局串会话、无本地队列 | 草稿按会话/欢迎项目隔离并持久化欢迎草稿；忙时发送进本地队列（保留精简档标记）并清空输入框；队列支持编辑、立即执行、插入当前回合、删除；回合结束后自动派发当前会话队首 | `workbench.rs`、`welcome_view.rs` |
| 停止会丢服务端排队消息或抢跑本地队列 | 停止先发 `abort_and_restore_queue`（失败回退 `abort`+`abort_bash`），收到应答后把 steering/followUp 按序回填本地队列最前，再转空闲触发排空；仅发送失败时本地直接清运行态 | `session_actor.rs`、`workbench.rs` |
| 事件帧与会话别名同步不完整 | 事件白名单放行消息/工具/状态/计划相关帧，转录结构变更发布修订号；服务端队列中止应答统一走 `Update::QueueRestored`；多标签页会话别名同步恢复队列、运行态与输入草稿 | `session_actor.rs`、`omp-core/src/session_transcript.rs`、`workbench.rs` |

验证：`cargo check -p desktop-gpui` 通过（仅既有 warnings）；`cargo test -p omp-core --lib` **354 通过、6 忽略、0 失败**；`cargo test -p desktop-gpui --lib transcript_` 9 通过；`restored_queue_orders_steering_before_follow_up` 与 `abort_and_restore_queue_restores_before_going_idle` 均通过。TestWindow 渲染用例 `transcript_view::tests::renders_status_plan_tools_and_turn_summary` 覆盖状态条、计划卡、工具卡与回合汇总。真实窗口已用隔离夹具启动并经 `PrintWindow` 截图确认欢迎态渲染；会话页因夹具 UIA 点击无法切换到会话态，未取得真实会话窗口截图，仍需后续人工走查。

### 5.7 第五轮（主页/侧栏收口：全局弹窗、远程项目、专家团、提示词历史、拖放）

对照 `src/components/runtime/MainWindowRuntime.vue`、`AppUpdateNotice`、`OmpInstallNotice/OmpInstallGuideDialog`、`TelemetryConsentDialog`、`AppPerfPanel`、`AbnormalSessionsDialog`、`AboutDialog/AboutUpdateSection`、`QuickPromptBar`、`ExpertTeamPicker`、`RemoteProjectDialog/RemoteDirPicker`、`SessionSyncDialog`、`prompt-history.ts`、`use-workbench-remote/drop/text-drag.ts`：

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| 关于/性能/远程项目/异常会话/安装/遥测/更新检查无 UI 入口 | 新增 `HomeDialogs` 根弹窗宿主（关于含版本与更新检查、性能读数、注册远程项目、远程目录选择器、异常会话勾选与标记已读、安装引导与安装提示、遥测同意、更新提示卡片），在 `app.rs` 挂载并分发 `OpenAbout`/`OpenPerf`/`OpenRemoteProject`/`ReloadSidebarProjects` 四个 `UiEvent` | `desktop-gpui/src/home_dialogs.rs`、`app.rs`、`workbench.rs` |
| 侧栏缺关于/性能入口、专家团绑定、项目重载 | 页脚新增关于钮与性能钮；项目抽屉新增专家团多选（读写 `expertAgentNames`，清空时移除键）与清除；`SidebarEvent` 新增 `OpenAbout`/`OpenPerf`/`ToggleExpertTeam`/`ClearExpertTeams`；新增 `reload_projects` | `desktop-gpui/src/sidebar_view.rs`、`omp-core/src/expert_teams.rs`、`omp-core/src/sidebar_state.rs` |
| 无法注册/打开远程项目 | 项目下拉与项目菜单新增「新建远程项目」；登记走 `sidebar_state::add_remote_project` 并切项目/刷新侧栏；`session_actor::remote_target_for_project` 解析 `remote:<host>:<workspace>` 并校验主机、远端路径与后端（非 `omp` 后端报错），`Command::Open` 带 `remote_host_id`/`remote_workspace` 启动；远程项目跳过本地 `refresh_git`；附件与图片提交在远程项目下被拦截并 toast | `welcome_view.rs`、`workbench.rs`、`session_actor.rs`、`home_dialogs.rs` |
| 输入框无提示词历史召回 | 会话输入发送写入历史；根按键 ↑/↓ 以当前草稿为基准走历史游标，输入变化退出游标；`prompt_history::step` 修复首尾边界（`next = -1` 溢出返回 None） | `desktop-gpui/src/workbench.rs`、`omp-core/src/prompt_history.rs` |
| 文件树引用拖入与外部文件拖入缺处理 | 文件树非目录行可拖出 `FileTreeDrag`，欢迎态输入框接住后追加 `@ref `；外部路径拖入显示遮罩，统计图片/附件数并 toast，远程项目下拦截 | `desktop-gpui/src/file_tree_panel.rs`、`welcome_view.rs` |
| 欢迎态快捷动作与记忆面板未确认 | 已渲染 `welcome_actions_row` 与 `welcome-memories`；快捷提示条支持管理提示词与点击填入 | `desktop-gpui/src/welcome_view.rs` |

未做/降级：`use-text-drag.ts` 的划选取文本引用与 fenced 引用块未实现（只做文件 `@ref` 拖入）；`prompt_history.ts` 的搜索选择器未实现；`use-workbench-remote.ts` 的远程会话列表与 Hermes 后端未实现；`MainWindowRuntime.vue` 的桌宠/悬浮球事件按「桌面宠物已废弃」不迁移。以上均在 `docs/gpui-feature-status.json` 保留 `partial` 并写明原因。

验证：`cargo check -p desktop-gpui --lib` 通过；`cargo test -p omp-core --lib -- prompt_history expert_teams remote_host sidebar_state` 39 通过、6 忽略、0 失败；`cargo test -p desktop-gpui --lib -- welcome_view:: sidebar_ workbench:: home_dialogs::` 75 通过、0 失败；`remote_target_parses_remote_project_keys_and_rejects_hermes` 通过。未做影像级影子验收与真实窗口走查。

### 5.8 第六轮（会话窗口输入输出展示 / 会话统计 / 等待过程对齐 Tauri）

各切片子块按执行顺序追加。

#### 5.8.1 core-frames（omp-core 帧归并契约）

对照 `src/services/omp/transcript.ts`、`turn-stats.ts`、`TranscriptRawOutput.vue` 与 `docs/22`，只改 omp-core，为下游切片（ui-request-hud / session-stats / composer-queue / reliability-notice / transcript-ui）提供契约字段与 setter；本块不含界面文案与界面呈现。

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| 工具卡无开始 / 结束 / 最近活动时刻 | `TranscriptMessage` 新增 `started_at`（首个 start 帧写客户端时钟，重复 start 不覆盖）、`ended_at`（end 帧到达时刻；历史取 toolResult timestamp）、`last_activity_at`（start / update / end 刷新）；历史恢复条目前两者保持 `None` | `omp-core/src/session_transcript.rs` |
| 工具终态只有 success / error 两档，回合被打断时卡片永远转圈 | 终态对齐 `toolTerminalStatus`：success 布尔 > isError > status 文本（error / success）> unknown；被打断的 assistant `message_end`（stopReason aborted / interrupted / error 等，或 `interrupted: true`）把仍 running 的工具收口为 error，正常 `message_end` 不动工具状态（对齐 Tauri：assistant message_end 只收 streaming / completedAt，工具执行帧可晚于它到达）；update 帧不再把已终态工具翻回 running；`duration_ms` 优先帧 timestamp 差，回退 durationMs / 客户端时钟 | 同上 |
| 缺截断说明 / 浏览器信息 / 落盘结果 | `ToolTruncation` + `parse_tool_truncation`（对齐 parseToolTruncation：`meta.truncation` + `meta.limits.columnTruncated` + `meta.minimized`，判据「键在」）→ `truncation`；`browser_details` 原样保留 browserDetails（无则 browser / eval 工具取 `details.url` / `screenshots`）；`ToolFileOutput::{Saved, Failed}` → `file_output` | 同上 |
| 后台任务 / 原生队列 / 重试截止 / 顾问追赶 / 扩展错误无状态 | `background_job`（`details.async.state` running 置位，completed / failed / cancelled 清除；历史恢复标记在快照 `hasPendingAsyncWork=false` 时清除）、`Transcript.background_jobs`、`native_queue: Option<NativeQueue>`（queuedMessages 为对象才置 Some，键缺失保持 None，显式 null 清空）、`retry_deadline`（auto_retry_start 写入，agent_start / auto_retry_end 清空）、`advisor_catchup`、`last_extension_error`、`recovery_phase` / `retry_in_flight` / `history_loading` / `history_loaded` / `history_error` / `last_frame_kind` 与 setter（`set_recovery_phase` / `set_retry_in_flight` / `set_history_progress` / `set_history_error` / `push_system_line`，有变化才递增 revision） | 同上 |
| 八类新帧静默丢弃 | advisor_catchup_start / advisor_catchup_end / advisor_yielded / ttsr_triggered / config_warnings_changed / todo_auto_clear / extension_error / retry_fallback_applied / retry_fallback_succeeded 返回 true 并记 `last_frame_kind`（及对应结构化字段） | 同上 |
| 系统行无种类键 | `system_kind`：notice / ready 行写 `notice`，`push_system_line(kind, text)` 写入 kind 并对相邻同 kind 同文本去重 | 同上 |
| 工具文本 64KB 硬截断且无说明 | `clamp_tool_text`：头 192K + 尾 32K、上限 256K 字符，超限写 `truncation`（middle / chars / elided_bytes） | 同上 |
| 落盘阈值与失败处理与 Tauri 不一致、失败静默 | 阈值对齐 24 行 / 4000 字节，diff ≤64KB 不落盘；成功写 `fileOutput{path,lines,bytes}` 并把 output 换成摘要（保留 `result.details`）；失败写 `fileOutput.failed` 且保留原输出 | `omp-core/src/tool_output.rs` |
| 回合汇总无后台任务数 | `TurnSummary.background_jobs`：会话内全部后台任务数只挂最后一轮 | `omp-core/src/turn_stats.rs` |

未做 / 范围外：本块不接线界面（工具时间、截断说明、后台任务、原生队列、重试倒计时等的呈现分别由 transcript-ui / session-stats / composer-queue / reliability-notice / ui-request-hud 承接）；`TranscriptRawOutput.vue` 的流式期间不落盘、折叠与另存交互未核对；`desktop-gpui/src/terminal_run.rs` 两处测试字面量补 `..Default::default()`（新增字段的编译必需改动，无行为变化）。未做影子比对与真机截图，manualQa pending。

验证：`CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo test -p omp-core --lib --offline --locked session_transcript` 38 通过、`turn_stats` 6 通过、`tool_output` 8 通过、`session_changes` 10 通过；`CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo test -p desktop-gpui --lib --offline --locked terminal_run` 通过。

#### 5.8.2 ui-request-hud（等待用户 / 扩展 / HUD / 提问历史）

对照 `UiRequestDialog.vue`、`TaskHudPanel.vue`、`ExtensionWidgetCards.vue`、`QuestionHistoryPanel.vue` 与 `services/omp/transcript.ts:1253-1375`。

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| `setStatus` / `notify` 扩展请求被静默确认 | `setStatus` 转发 `Update::ExtensionStatus{task_id, request}`（同时应答）；`notify` 转发 `Update::ExtensionNotice{task_id, text}` 并出 info 提示，不落 `failures` | `session_actor.rs` extension_ui_request 分支、`workbench.rs::drain_updates` |
| 扩展状态 / 挂件无清洗与上限 | `render_extension_cards`：剥 ANSI 与控制序列、单行 500 字符、50 行（超出计 `more` 提示）、键数 32 / 键长 200 字节、状态卡 66px 滚动、挂件卡 220px 滚动、容器 40vh 滚动、同键原位替换、空文本删键 | `extension_widgets.rs` |
| HUD 折叠 / 分区开合是全局状态 | 改为按会话读写 `session_ui`（首次访问初始化 Tauri 默认：进程开、终端与我终端收起），折叠按钮发 `UiEvent::ToggleTaskHud` 由 app 层写回 | `task_hud.rs`、`app.rs`、`workbench.rs` |
| 智能体行无「已运行 / 耗时」 | `AgentEntry{started_at, duration_ms}`：运行中计时，终态冻结耗时，空闲显示已中断 | `task_hud.rs` |
| 对话框键盘只有 Esc | 窗口级 ↑↓←→ 移动高亮、Enter 选中、space 仅多选时切换；Tab 圈闭与 Esc 由 MyDialog 负责；select 初始高亮取 `initialIndex` | `ui_request_dialog.rs::register_dialog_keys`、`Workbench::dialog_cursor` |
| 弹窗渲染全部堆在 workbench.rs | 六类弹窗渲染与提交逻辑迁出为 workbench 子模块 | `ui_request_dialog.rs`（`workbench.rs` 以 `#[path]` 登记） |
| select 多选无 Other 输入行、空格不切换、高亮与勾选混为一谈 | 多选 / 单选都渲染 Other 文本行（有内容即视为选中）；space 仅多选切换当前项并立即应答，Enter 直接提交当前项；`is-active` 高亮与 `is-checked` 勾选两套视觉；Other 文本带出后 `pending_custom_answer` / `pending_multi_finish` 自动收卷链（同题签名校验、3s 兜底，换题作废） | `ui_request_dialog.rs::render_select` / `submit_select_custom` / `confirm_multi_select_done`、`workbench.rs::drain_updates` |
| select 首帧高亮不看 `initialIndex`，多选每帧游标归零 | 首帧落在 `select_initial_cursor`；游标按题目签名（marker+message+选项）续存同题续帧、换题即清；`dialog_cursor` 只保留当前请求键与当前 select 题签，杜绝 HashMap 无限增长 | `ui_request_dialog.rs::select_initial_cursor` / `select_question_key` / `render_approval`、`Workbench::dialog_cursor` |
| form 必填未填无提示 | 缺项只提示不阻止提交（omp 19.2 起）：检测字段 / 多选缺填，`formIncomplete` 原文「还有必填项没填，也可以直接提交：omp 会把缺失项标出来。」；分页圆点标红缺填页并出「第 N 页有未填必填项」跳转钮；窗口测试验证提示出现且仍可提交 | `ui_request_dialog.rs::form_field_missing_required` / `form_choice_missing_required` / `form_missing_pages` / `render_form` |
| form 单页渲染后段字段挤走按钮、缺填页不可见 | 移植 `paginateFormSections` 纯逻辑（无分区表单 ≥4 字段按字段拆单元；units≤1 或 units≤3 且总行数≤9 单页；重题独占一页，轻题每页≤2 且同页行数≤6）；页条显示「第 x / y 页 · 共 n 题」、前后页 / 圆点跳页、缺填页跳转；Alt+←/→ 翻页（输入框聚焦时不劫持）；页脚上一页 / 下一页 / 确认，草稿控件状态按请求键控跨页保留 | `ui_request_dialog.rs::paginate_form_fields` / `register_form_keys` / `render_form`、`workbench.rs::ask_pages` |
| form 媒体字段不显示 | 解析 `<img src>` 与内联 `<svg>`：`svg` 转 data URL 并去 script / foreignObject / on* 事件；`data:` / `http(s):` 直用；`file:` / 相对路径 / 本地绝对路径按会话 cwd 解析后读图→`data:mime;base64`（复用 `welcome_view::is_image_path` / `read_image_base64`）；其他协议不加载、失败显示「图片未加载：{name}」；缩略图可点开 MyDialog 预览（同表单已加载图可前后翻看） | `ui_request_dialog.rs::parse_form_media` / `resolve_local_media_path` / `sanitize_svg` / `render_form_media` / `Workbench::render_form_media_preview` |
| HUD 计数非零门控与智能体进度 | 芯片仅计数 >0 显示；智能体行显示「已完成 / 总数」与运行中耗时；`todo_auto_clear` 按会话记录清理点，只隐藏清理点前的旧待办、新待办可恢复且不串会话 | `task_hud.rs`、`workbench.rs` HUD 状态、`omp-core/src/session_transcript.rs` |
| 扩展卡缺视觉强调 / 换行 | 左侧 2px 强调条 + 键名行 Box 图标，正文 pre-wrap + overflow-wrap anywhere | `extension_widgets.rs::render_extension_cards` |
| 弹窗带关闭 X / 点遮罩关闭 / 标题换行 | 对齐 Tauri `dismissable=false`：无关闭 X、点遮罩不关，Esc 是唯一放弃路径；标题按窗口宽度单行截断 | `ui_request_dialog.rs::render_approval` / `single_line_dialog_title` |

未做 / 范围外：editor 语言高亮（m13 判范围外，纯文本编辑）；MyDialog 焦点圈闭由 kit 负责未单测；未做影子比对与真机截图，manualQa pending。越界改动披露：`omp-core/src/session_ui_state.rs:22-23` 新增 `hud_agents_open` / `hud_my_terminal_open` 字段（HUD 分区开合按会话持久化所需，已在 `docs/23` §6 备注）。

验证：`CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo test -p desktop-gpui --lib --offline --locked -- approval ask_ form_ ui_request task_hud question_history extension_widgets select_`（第 3 轮终版命令与结果见下方验证记录）；`cargo check -p desktop-gpui --offline --locked --tests` 通过；`node scripts/gen-gpui-feature-inventory.mjs` 与 `--check` 通过。未影子验收。

#### 5.8.3 session-stats（会话统计口径与布局 / 上下文与能力面板）

对照 `SessionStatsDialog.vue`、`UsageSummaryRows.vue`、`UsageBreakdownGrid.vue`、`ModelBreakdownList.vue`、`stats-breakdown.ts`、`ContextPanel.vue`、`CapabilityPanel.vue` 与 `services/omp/transcript.ts` 的 `get_session_stats` 调用点。

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| 命中率把 cacheWrite 也算进分母 | 口径改为 `cacheRead / (cacheRead + input)`，显示 `toFixed(1)%`；无 cache 时为 0% 而非「—」；费用两位小数 | `session_stats.rs::format_percent`、`UsageTokens::cache_hit_rate` |
| 统计弹窗只有累计与模型两段 | 按 Tauri 三段布局：用量汇总行（累计 Tokens + 5 格：命中率 / 回合 / 场次 / 费用 / 用时）、输入输出缓存写入四分类格、按模型分布前 8（过滤 0 值、以入选之和为分母，四舍五入取整）；`UsageSummary::view` 与上下文面板共用同一套行；`DialogSize::Sm` + 底部关闭钮；错误 `MyTone::Danger`、空态文案无句号、副标显示项目名而非全路径 | `session_stats.rs` |
| 只按项目聚合，没有单会话账本 | `usage_row` 抽取 + `SessionLedger` 按轮累计用量与用时并按模型分组；`parse_session_stats` 解析 `get_session_stats` 结果 | `omp-core/src/usage.rs`、`session_panels.rs` |
| 上下文面板只有总量一段 | 六段拆分（消息 / 系统工具 / MCP 工具 / 技能 / 系统提示 / 其他）+ 容量行 `used/window (x.x%)`（窗口未知只显示「—」）+ 速度「均 X tok/s ｜ 现 Y tok/s」+ 本会话 5 格汇总（与弹窗共用 `UsageSummary`，场次 0/1、费用「—」）+ 四分类格 + 模型分布；`has_breakdown` 按 Tauri 口径取 `used > 0`，有拆分才显示六段与估算提示，否则只提示「模型上下文窗口未知」 | `session_panels.rs::context_popover_content` |
| 面板是独立 Dialog，与顶栏按钮脱节 | 删除 `context-panel-dialog` / `capability-panel-dialog` 两个 `MyDialog`、`render_context_panel` / `render_capability_panel` 与 workbench 两处 `overlays.push`；改为内容函数 `context_popover_content` / `capability_popover_content`，由状态条 `MyPopover` 承载 | `session_panels.rs`、`workbench.rs` |
| 统计刷新无节流 | `get_session_stats` 结果 400ms 防抖（STATS_DEBOUNCE_MS）；回合结束 `TurnFinished` 与空闲转录帧都触发；上下文面板或统计弹窗打开期间定时刷新（有进行中回合 3s，否则 30s，回合开始即切快档；回合中的 message_end 由快档兜底，不逐帧拉取），都关着时不拉取 | `workbench.rs::turn_finished` / `sync_active_transcript` / `schedule_session_stats` / `ledger_interval_ms` / `restart_ledger_timer` |
| 自动压缩开关 / 清空上下文失败静默 | 开关乐观更新，RPC 失败回滚并出错误 toast（回执带请求号，旧请求的失败不回滚新请求；两条窗口测试读 `services::overlay_state(cx).toasts` 断言 `FeedbackKind::Error` 与「动作失败：」文案）；清空入口按 omp ≥ 19.4.1 门控（`clear_context_version_ok`，与 Tauri `supportsClearContext` 同阈值），低版本不显示；清空成功出提示、失败 toast；治理成功后补拉统计 | `workbench.rs::apply_stats_rpc_result` / `set_auto_compaction` / `clear_context_supported`、`session_panels.rs::clear_context_version_ok` |
| 统计弹窗只看当前项目；侧栏项目右键是独立的小统计 Dialog | 顶栏入口 `OpenSessionStats(None)` 跟随当前会话所在项目，侧栏项目右键 `Some(project)` 可看非当前项目；切换项目 / 会话、关闭弹窗时复位 `stats_project`；删除旧 `Panel::Stats` Dialog，右键直接打开统计弹窗 | `workbench.rs::open_stats_for` / `close_stats`、`app.rs`、`sidebar_view.rs::project_action` |
| `/compact` `/handoff` 无入口 | 识别为斜杠命令走 `run_slash_command` | `workbench.rs` |
| 清空上下文直接执行 | 先走父确认对话框 | `workbench.rs` |
| 只能看当前项目统计 | 侧栏项目右键「会话统计」，`stats_project` 优先于 `active_cwd`；`UiEvent::OpenSessionStats(Option<String>)` 携带项目，关闭 / 切换项目 / 切换会话均清 `stats_project` | `sidebar_view.rs::project_action`、`Workbench::open_stats_for` / `close_stats` |
| 治理区无 tooltip、远端会话仍可操作、稀释提示无出口 | 三个治理按钮补齐 Tauri 文案 tooltip（清空 / 压缩 / 交接）；治理区（开关 + 稀释提示 + 按钮）仅本机可写会话显示（`!is_remote_active()`）；人格稀释提示 notice 内嵌「交接摘要」按钮走 `/handoff` | `session_panels.rs::context_popover_content` |

未做 / 范围外：omp 不支持 `clear_context` / `set_auto_compaction` 时只有失败 toast + 回滚（窗口测试已断言），未实测真实引擎；顶栏 context / capability 按钮只置 `context_open` / `capability_open`，弹层承载归 transcript-ui 的状态条（内容函数开头 `workbench.read(cx)`，不能在 Workbench 自身 render 内调用）；图表 / 回合汇总项归 transcript-ui（见 `docs/23` §6）；回合进行中的 `message_end` 由 3s 账本定时器兜底（未逐帧拉取）；空闲转录帧仍会触发 400ms 防抖补拉（比 Tauri 四类帧略宽，方向保守）。

验证：`CARGO_TARGET_DIR=G:/tmp/gpui-check-target cargo test -p desktop-gpui --lib --offline --locked -- session_stats session_panels auto_compaction_toggle clear_context_goes sidebar_project_stats` 19 通过（含 4 个窗口测试：开关乐观更新与失败回滚、清空走父确认并报告失败、非当前项目右键打开统计、侧栏 `project_action("stats")` 直达）；`topbar_stats turn_finished` 2 通过（顶栏入口复位与回合结束 / 忙时换挡）；`cargo check -p desktop-gpui --offline --locked --tests` EXIT 0（仅既有警告）。未影子验收。

#### 5.8.4 composer-queue（队列面板 / AI 合并 / 输入栏补齐）

Tauri 真相源：`reference/tauri-4f710ca/src/views/workbench/components/ComposerBar.vue`、`ComposerMore.vue`、`GoalChip.vue`、`ModelPicker.vue`、`PersonaChip.vue`、`prompt-history.ts`、`use-file-mentions.ts`、`use-slash-commands.ts`、`use-text-drag.ts`、`use-workbench-plan.ts`。

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| 队列面板 / 编辑弹窗 / AI 合并弹窗渲染全堆在 `workbench.rs` | 面板与两类弹窗渲染迁入独立模块；`workbench.rs` 只留队列状态、动作与 `queue_panel::render` / `render_edit_dialog` / `render_merge_dialog` 调用 | `desktop-gpui/src/queue_panel.rs`、`workbench.rs` |
| AI 合并无规则解析与公告 | 新增 `queue_consolidation.rs`：instruction / marker / 解析 / `to_queue_groups` / Notice / `stop_restored_notice`（60_000 字上限、120_000ms 超时、BTW_POLL_MS 200）；btw 优先（marker 定位、`get_btw_history` 轮询、`btw_cancel` 取消、忙回退一次性只读会话），revision stale、解析失败不动队列，Done/Timeout/TooLarge/Stale/Failed toast；`oneshot::ask_cancellable_with` 显式旗标变体 | `desktop-gpui/src/queue_consolidation.rs`、`oneshot.rs`、`workbench.rs` |
| 队列编辑 / 合并校验散落 UI 层 | 抽到 `omp-core/src/queue_edit.rs`（`queue_edit_value` / `merge_preview` / `group_is_dependent` / `move_group` / `split_group` / `apply_merge`，5 测试） | `omp-core/src/queue_edit.rs` |
| 原生队列不可见 / 停止还原无提示 | `Transcript.native_queue` / `queued_count` 只读行（steering 截 120 字 + live、followUp）、停止还原 toast（`Update::QueueRestored`）；编辑弹窗支持增删图片 / 附件 | `queue_panel.rs`、`workbench.rs` |
| 输入框 disabled 态 | 无目标 / 优化中生成为 disabled | `welcome_state::composer_input_disabled`；`Textarea::disabled` 接线；exited 态暂按 false（遗留） | `workbench.rs`、`welcome_view.rs` |
| 发送键 sending loading | `!draft.trim() \|\| !session \|\| optimizing \|\| sending` 禁用，sending 时 loading | `send_button_state() -> (disabled, loading)`；发送中图标换 Loading 且禁用；投递 Prompt 后置 `sending=true`，会话更新到达后清除 | `workbench.rs`、`welcome_view.rs` |
| ↑/↓ 历史门控 | 首/末行、无选区、无修饰键才接管；Ctrl/Meta+↑ 开历史选择器 | `welcome_state::history_key_action`（平台修饰键、选区占用判断）+ `history_step`；`open_history_picker/move_history_picker/apply_history_pick/close_history_picker` | `welcome_state.rs`、`workbench.rs`、`app.rs` |
| 斜杠补全 | `MAX_ITEMS=120`、前缀子命令、模糊命令排序、dismiss 门控 | `completion_for_project` 限制 120；stale 请求用 generation 校验；`AcceptCompletion` 多 token 回填 | `welcome_state.rs`、`workbench.rs` |
| @ 文件补全 | `MAX_ITEMS=50`、`DEBOUNCE=150ms`、远程项目降级、目录项标记 | `FILE_MENTION_DEBOUNCE_MS=150`、后台扫描 `search_files_in(limit=50)`、远程项目只给根级/为空；补全项回填带 `@` 前缀与光标位置 | `welcome_state.rs`、`workbench.rs` |
| 补全底部计数 | 底部显示计数 | `welcome-completion-{slash,file}-footer` 显示「N 项」或「显示 N / total 项」 | `welcome_view.rs` |
| 运行胶囊 | `TURN_HOLD_MS=5000`，`liveTurn` 粘滞、`liveElapsedMs` | `TurnHold`（`TURN_HOLD_MS=5_000`）、`live_turn_active(now_ms)`、`live_turn_elapsed_ms(now_ms)`、每秒 tick 维持重绘 | `workbench.rs` |
| GoalChip 会话态 | 6 状态 + 墙钟耗时 + 预算百分比 + 40 字摘要 + 欢迎草稿「待创建」 | `Update::Goal` 保存原始状态 JSON；`goal_status_label/goal_elapsed_label/goal_chip_summary/goal_budget_percent`；芯片显示摘要、预算%、状态、耗时、paused 降透明 | `welcome_state.rs`、`workbench.rs`、`welcome_view.rs` |
| 低优先级模式（slow mode） | `set_slow_mode` 开关与 `slowModeSupported` 门控 | `UiEvent::SetSlowMode(bool)` → `Command::SetSlowMode`；workbench `slow_modes/slow_supported/slow_scopes` + `active_slow_mode()`；`session_actor` RPC 结果分支对称 set_fast_mode；`welcome_view` 模式菜单与窄屏「更多」子菜单加「低优先级模式（已开启/已关闭）」 | `welcome_view.rs`、`workbench.rs`、`session_actor.rs`、`app.rs` |
| 队列拖拽排序 | 纯 GPUI 未自研拖拽，保留 ↑ / ⤒ / ↓ / ⤓ 按钮重排（见 `docs/23` §6） | `queue_panel.rs` |

未做 / 范围外（保持 partial，已在 feature-status.json 如实登记）：`planAutoEnter/Exit`、`approvePlanByTyping`、保存为流程、会话规则角标；ModelPicker 常用前 3（`reliability.model_choice_stats`）与上限 12；PersonaChip 搜索 / market；极速·思考不支持 toast、优化态细节、窄宽收纳分包、草稿快照含附件图片 20 份、选中文字拖入 6px、拖入草稿；btw 工作台级测试；exited 态门控；历史存储上限 200 条裁剪。未做影子比对与真机截图，manualQa pending。

验证（主理人收口重跑）：`cargo check -p desktop-gpui --offline --locked --tests` EXIT 0；`cargo test -p omp-core --offline --locked` 540 passed / 0 failed / 6 ignored；`cargo test -p desktop-gpui --lib --offline --locked -- queue` 12 passed、`oneshot` 5 passed、`omp-core queue_edit` 5 passed；`node scripts/gen-gpui-feature-inventory.mjs` 与 `--check` 通过。

#### 5.8.5 reliability-notice（等待过程的状态发布）

对照 `auto-retry.ts`、`session-recovery.ts`、`session-exit-reason.ts`、`empty-turn.ts`、`mcp-pending.ts`、`context-guard.ts`、`session-events.ts`、`transcript.ts`（引擎重试 / 压缩 / 未处理帧）、`use-workbench-sessions.ts`（MCP 待应用、远程退出、会话选择弹窗）与 `views/workbench/index.vue`（连接告警条）。

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| `set_event_filter` 缺 `extension_error`，扩展错误帧永远到不了 | 事件清单抽为 `EVENT_FILTER` 并补入 `extension_error`，`mark_ready` 直接发送该常量；新增白名单测试断言九类帧齐全 | `desktop-gpui/src/session_actor.rs::EVENT_FILTER` / `mark_ready` / 测试 `事件白名单包含等待过程与扩展错误九个帧类型` |
| 引擎重试退避 / 恢复没有转录回执，桌面接管时引擎文案与状态位仍会露出 | `reliability.rs::frame_system_line` 按 Tauri 口径产出 `engineRetryWaiting` / `Resumed` / `Cancelled` / `GaveUp` / `GaveUpNoDetail` / `Ended`（`auto_retry_end` 三态、取消仅前缀锚定）；`retry_in_flight` 在发 `/retry` 时置 true、`agent_end` 终态复位；`auto_retry_start` 命中桌面接管（开关开 + 错误码在清单 + 非远程）时发 `abort_retry` 并静默引擎文案；`auto_retry_end` 后清接管位 | `desktop-gpui/src/reliability.rs`、`session_actor.rs::apply_event` / `apply_reliability_action` |
| 桌面接管重试、空回合、降级切换缺少 toast / 系统行文案 | 补 `auto_retry_scheduled` / `auto_retry_blocked` / `auto_retry_exhausted` / `auto_retry_failed` / `auto_retry_fallback_switched` / `auto_retry_fallback_failed` / `auto_retry_fallback_exhausted`、`empty_turn_resume` / `empty_turn_gave_up`（`EMPTY_TURN_RESUME_LIMIT=1`）、`auto_switched`、`retry_fallback_applied` / `succeeded` 文案；空回合达上限后提示停止；自动切模型成功提示 `自动切换「规则」→ 模型` | `desktop-gpui/src/reliability.rs`、`session_actor.rs::apply_reliability_action` / `tick_autoswitch` |
| 会话恢复阶段无持久状态、无超时常量 | 定义 `FIRST_RESPONSE_TIMEOUT_MS=180000` / `TURN_STALL_TIMEOUT_MS=900000` / `RECOVERY_ABORT_TIMEOUT_MS=10000` / `RECOVERY_CHECK_INTERVAL_MS=15000` / `MAX_RECOVERY_ATTEMPTS=2`；`auto_recovery_started` / `in_progress` 文案；`Transcript::set_recovery_phase` 写入阶段（omp-core core-frames 提供）。主动探测 / `abort_and_restore_queue` 自动恢复循环未在本次接通（遗留 partial） | `desktop-gpui/src/reliability.rs`、`omp-core/src/session_transcript.rs` |
| 压缩中无回执 | `auto_compaction_start`（含 idle 冷恢复文案）/ `end`（aborted → skipped（带说明）→ errorMessage 失败 → done）与 `manual_compaction_start`（带 mode）/ `end` 全部经 `push_system_line` 写入 Transcript 并随 `Update::Transcript` 发布 | `desktop-gpui/src/reliability.rs::frame_system_line`、`session_actor.rs::apply_event` |
| 进程退出原因只展示裸 stderr | 新增 `session_exit_reason.rs`：`classify_omp_exit` 六类（stdin 断连 / 运行时过旧 / 未安装 / 模型不存在 / 会话记录模型缺失 / 会话不存在）、`fallback_exit_detail(stderr, 200)` 跳过源码帧与 hook 信息行、`pick_session_fallback`（model-not-found → `model` 一次、session-not-found → `resume` 一次）、`ExitGuideState` 使安装 / 修复引导每进程生命周期只弹一次、`exit_text` 文案；actor 退出分支接入分类与引导提示 | `desktop-gpui/src/session_exit_reason.rs`、`session_actor.rs::apply_event` |
| MCP 待应用无队列 | 新增 `mcp_pending.rs`：`PendingMcpApply` 表（关闭 / 退出丢弃、忙留到下一拍、空闲先清表再返回）、`MCP_PENDING_POLL_MS=1000`、`live_mcp_reload_supported(current, min)`（min 缺席为 false）；workbench 翻转 MCP 时对当前会话登记待应用并提示 `已记录：本次回合结束后自动生效`，1s 轮询空闲后重启会话（`--resume`，历史保留）；因 `omp-recommended.json` 无 `liveMcpReloadMinVersion` 且 `omp-core` 未暴露该键，默认走重启路径；overlay (`set_session_mcp_allowed`) 热重载与 `enabledServers` 临时解禁未接通 | `desktop-gpui/src/mcp_pending.rs`、`workbench.rs::toggle_mcp_server` / `drain_pending_mcp` |
| 远程会话退出直接清掉条目 | 远程项目（`remote:` 前缀）进程退出时保留 tabs / 会话与历史，仅置连接丢失并发出 `Update::ConnectionLost` + 提示 `远端连接已断开，当前任务已中断。历史已保留，可手动重连。`；新增 `connection_banner.rs` 定义断开 / 受控提示文案、`banner_for`、`RemoteSessionState` 与重连 / 结束按钮文案。告警条 UI 渲染与重连 / 结束按钮回调未接入 workbench 视图（遗留 partial）；hermes / 其他 backend 未接通，按降级登记 | `desktop-gpui/src/connection_banner.rs`、`session_actor.rs::apply_event`、`workbench.rs` |
| 未处理帧静默丢弃 | `extension_error` → systemLine `扩展错误：…` + 刷新失败三件套；`ttsr_triggered` → `流规则命中并重发（…）`；`config_warnings_changed` → `配置警告：…`；`advisor_yielded` → `顾问模型审查完成（笔记见下方提示行）`；`advisor_catchup_start/end` 由 core 维护 `advisor_catchup` 状态；`todo_auto_clear` 经 `Update::Frame` 转发给 HUD 消费端 | `desktop-gpui/src/reliability.rs::frame_system_line`、`session_actor.rs::apply_event`（Frame 转发） |
| 启动弹窗只有异常会话条 | 复刻 Tauri「打开哪个会话？」：`RECENT_SESSION_PICK_LIMIT=5`、`recent_session_items`/`session_pick_items`（异常段置顶 + 普通最近会话补足，排除归档会话），异常判定走 `RunStateStore::is_abnormal`（24h TTL），默认全选异常否则选第一条；全选（含半选态）/全部取消/「已选 N 个」；取消不标已读，打开会话/清除异常标识才 `mark_seen`；确认后串行打开并激活第一条，异常项各补发「继续」；`startup_picker` 门控、遥测弹窗优先；侧栏红点与弹窗同源 | `desktop-gpui/src/home_dialogs.rs`、`workbench.rs`、`sidebar_view.rs` |

未处理 / 遗留（如实保留）：会话恢复自动探测、超时中止与恢复队列循环未接 actor；MCP 热重载 overlay、`enabledServers` 临时解禁、`/mcp reload` 未接；连接告警条 UI（重连 / 结束按钮）与 `remoteControlled` 受控提示未接视图；maxTokensRepaired 自动修复未接。均已登记 `docs/23` §6 与 `docs/gpui-feature-status.json` note。历史加载（loading 占位 / 失败文案 / 跳转守卫）已移交 transcript-ui，本子块不处理。

manualQa：pending（未取得真机截图，未做影子比对）。

验证（主理人收口重跑）：`cargo test -p desktop-gpui --lib --offline --locked -- reliability` 29 passed、`session_actor` 44 passed、`home_dialogs` 9 passed、`mcp_pending` 3 passed、`session_exit_reason` 6 passed、`connection_banner` 2 passed；`cargo test -p omp-core --lib --offline --locked -- session_transcript` 38 passed；`cargo check -p desktop-gpui --offline --locked --tests` EXIT 0。

#### 5.8.6 transcript-ui（消息流输出展示对齐 Tauri）

| 差异（Tauri → GPUI） | 修复 | 落点 |
| --- | --- | --- |
| 状态条逻辑挤在 `transcript_view.rs` 渲染函数内，且保留「排队 N」「N 条消息」旧入口；`force_expanded` 仅两态 | 迁入独立状态条模块：状态点 + 文案 + 模型、展开全部 / 折叠全部 / 自动三态（`SessionUiState.force_expanded: Option<bool>`，删除 `TranscriptStore.expand_all` / `toggle_expand_all`）、只看对话、快速模式标签、取消引擎重试（`Command::Rpc{command:"abort_retry", tag:"abort-retry"}`）、用量限制胶囊 + tooltip、历史芯片三态（加载中 / 截断「查看完整会话」→ `ReloadHistory{full:true}` / 错误「重试」→ `ReloadHistory{full:false}`）、导出 HTML、会话用时 tooltip + 1s ticker；删除「排队 N」「N 条消息」 | `desktop-gpui/src/transcript_status_bar.rs`、`transcript_view.rs`、`omp-core/src/session_ui_state.rs`、`app_ui_actions.rs` |
| 上下文容量 / 能力面板以对话框或右侧面板出现；触发按钮自行翻转开关 | 触发按钮保留 id（`transcript-context-panel` / `transcript-capability-panel`），分别包进受控 `MyPopover::new("context-panel-popover")` / `("capability-panel-popover")`（placement TopEnd、width 340、controlled、on_open_change 写回 `wb.context_open` / `capability_open`、按 open 懒构建 `session_panels::context_popover_content` / `capability_popover_content`）；触发按钮不再 emit `OpenContextPanel` / `OpenCapabilityPanel`，这两个事件仅供其他入口置 `open=true` 并展开状态条 | `transcript_status_bar.rs`、`app.rs`、`session_panels.rs` |
| 历史恢复仅显示错误，无加载进度与全量加载入口；`Command::ReloadHistory` 缺失 | `session_actor.rs` 历史恢复区：`request_history_page` 发起 `set_history_progress(true, loaded, total)`、分页到达累计 loaded、`finish_history` 置 `set_history_progress(false, loaded, total)`；`get_messages_page` 失败 / 超时写 `set_history_error(Some(中文原因))`；新增 `Command::ReloadHistory{task_id, full}`（同步 `Command` / `handle` 两处，结果仍走 `Update::Transcript`）：`full=true` 全量加载跳过 retained 截断，`full=false` 清空 `history_error` 后重试。容器接入空态、`sessionStarting`、`historyBusy`「正在加载历史 {loaded}/{total}」、恢复失败空态与错误「历史加载失败：{err}」 | `session_actor.rs`、`transcript_view.rs`、`omp-core/src/session_transcript.rs` |
| `waiting_row` 仅有单一「思考中」 | 增加重试倒计时秒数（`retry_deadline − now`）、`retry_in_flight`「正在重试…」、恢复中 / 恢复失败（`recovery_phase`）、顾问追赶（`advisor_catchup`） | `transcript_view.rs`（`waiting_data` / `waiting_row`） |
| 浮动工具条缺失 | `transcript_float_bar.rs` 保留阈值判定（`VIRTUALIZE_AFTER=120`、`PIN_GAP=48`、`USER_SCROLL_TTL_MS=600`），按钮统一渲染在 `workbench.rs` 的 `.float-tools` 图标栏：渲染模式（行数 > 120，虚拟列表 ↔ 完整渲染列）、历史问题（`UiEvent::OpenQuestionHistory`）、侧问（`UiEvent::OpenBtw`）、回到底部（¬pinned 时显示，由 `ListState::set_scroll_handler` 的 `is_following_tail` 驱动 pinned，点击 `scroll_to_end` + `FollowMode::Tail`）；已删除 `transcript_view.rs` 里重叠的文字按钮条 | `transcript_float_bar.rs`、`transcript_view.rs`、`workbench.rs`、`lib.rs` |
| 会话详情开合写全局 `wb.info_expanded`，并顺带打开变更侧栏 | 开合状态改走按会话的 `session_ui.info_open`；状态条折叠走 `session_ui.info_bar_expanded`；删除 `wb.info_expanded` 及其两个写者与 reader；`ToggleSessionDetails` 仅切换 `info_open`，不再强制打开 Changes 侧栏 | `app.rs`、`workbench.rs`、`session_info_bar.rs` |
| 消息行缺少思考 live 标签 / userToggled、计划批注、回合后台任务芯片 | 思考块在流式且正文为空时显示「正在思考」，切换写入 `MessageCollapse.thinking_open` 并标 `user_toggled`；计划卡读取 `SessionUiState.plan_notes`，支持「批注计划」写入引导、展示批注与清除；回合小结 `background_jobs > 0` 显示「{n} 个后台任务仍在运行」芯片（运行中 warning 色、完成态 success 色 + tooltip） | `transcript_view.rs`、`transcript_store.rs`、`omp-core/src/session_ui_state.rs` |
| Markdown / 代码块交互缺自定义实现 | `transcript_markdown.rs` 提供固定语言集合的 `code_block_renderer`（折叠 / 换行 / 复制 / 行号 ≤ 2000 / 行数 + 大小 meta），未注册语言回退 kit 默认块；本地路径 Ctrl/⌘+点击资源管理器定位（远程 toast）、单击打开文件预览面板；外链系统浏览器打开 + 失败 toast；正文图片点击 lightbox；本地图片 LRU 60；折叠 / 换行状态按内容哈希存入 `TranscriptStore` 折叠表 | `transcript_markdown.rs`、`transcript_store.rs`、`transcript_view.rs` |
| 工具卡/工具组/原始输出缺运行脉冲、按 `started_at` 计时、截断提示、落盘卡、复制与流式 pending | 运行态 6px 脉冲点；耗时按 `started_at`（缺失回退 `created_at` / `ended_at`）；`truncation` 解析为「已截断」徽标 + tooltip（替换固定 64KB 截断文案）；参数 / 输出复制、原始输出复制；流式无结果时显示「正在等待输出…」；`file_output` 落盘卡：Saved 展示路径 + 行数 + 字节 + 复制路径 + 打开文件夹，Failed 展示失败提示；工具组头运行中统计 | `transcript_view.rs` |
| 折叠状态按消息 id / 键名杂糅保存 | 对齐 Tauri `transcript-collapse.ts`：`CollapseState{expanded,user_toggled}`、`MessageCollapse{thinking_open,markdown,tools}`，按会话 `HashMap<会话, HashMap<消息 id, MessageCollapse>>`，`MAX_COLLAPSE_SESSIONS=20` FIFO，`discard_session`；替换旧 overrides | `transcript_store.rs` |
| 旧入口清理 | 删除状态条「排队 N」「N 条消息」与 `TranscriptStore.expand_all` / `toggle_expand_all`；`workbench::compact_context` / `handoff_context` 仍被 `/compact`、`/handoff` 斜杠命令调用，保留 | `transcript_view.rs`、`transcript_status_bar.rs`、`transcript_store.rs`、`workbench.rs` |

未处理项 / 遗留：
- `blob:` 用户图片为 Tauri WebView 专有（`URL.createObjectURL`），GPUI 桌面端不产生该协议，登记 `not-applicable`；`http(s)` 缩略图与多图切换已实现。
- 落盘 `file_output` 在 core-frames 同步完成，不设「保存中」中间态（已在 feature-status note 写明）。
- 会话详情面板逐项对齐 Tauri `TranscriptPane.vue:2015-2080`：现有复制 ID、改名 Enter 保存、打开目录、导出、分享、关闭任务均已保留；`infoOpen` 改为按会话持久化。
- 未取得真机截图：manualQa pending（未伪造 passed）。

验证（主理人收口重跑）：`cargo test -p desktop-gpui --lib --offline --locked -- transcript` 32 passed / 0 failed；`cargo test -p omp-core --lib --offline --locked -- session_ui_state` 3 passed；`cargo check -p desktop-gpui --offline --locked --tests` EXIT 0。
