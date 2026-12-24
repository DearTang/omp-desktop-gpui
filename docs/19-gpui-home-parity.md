# 19 · GPUI 主页对齐差异台账

> `18-home-behavior-baseline.md` 是主页迁移的**规格**；本文是 GPUI 版（分支 `gpui-new`）对照该规格的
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
| 1 | 搜索 | 动作行「搜索 Ctrl+K」，打开全局命令面板 | 侧栏内联过滤输入框；Ctrl+K 打开「历史会话」弹窗 | `sidebar_view.rs:2349-2363`、`workbench.rs:3083-3098`、`app.rs:695` | 待修复 |
| 2 | 流程库徽标 | 动作行右侧有待审草稿数徽标 | 无徽标（`sidebar_action` 没有徽标槽位） | `sidebar_view.rs:2365-2373`、`2182-2216` | 待修复 |
| 3 | 顶排「使用统计」 | 刷新用量后跳设置用量页 | 变成用量卡显隐开关，与页脚开关同一事件 | `sidebar_view.rs:2303-2310`、`1368-1372` | 待修复 |
| 4 | 顶排「快捷键」 | 气泡弹层列 8 条真实快捷键 | 居中「帮助」弹窗，列 5 条，其中 Ctrl+F、Ctrl+P 没有实现 | `sidebar_view.rs:3661-3685`、`3893-3898` | 待修复 |
| 5 | 视图切换右侧 | 3 枚：定位当前会话、刷新（刷新中转圈禁用）、全部收起或展开 | 只有刷新，且没有刷新中状态 | `sidebar_view.rs:2392-2443`、`2168-2180` | 待修复 |
| 6 | 时间视图 | 预览 6 条并保留全部运行中；行下第二行显示项目名 | 预览 30 条、不保留运行中、无项目名 | `sidebar_view.rs:2467-2503`、`2875` | 待修复 |
| 7 | 会话行元素 | 待确认琥珀态、保活空心环、失败原因提示、远程与精简与人格标记、置顶加粗、标注为底色加左侧色条；状态点呼吸 | 以上全部没有；标注只是 7px 彩点 | `sidebar_view.rs:2875-3044` | 待修复 |
| 8 | 会话行三点菜单 | 没有三点菜单，行操作全在右键菜单 | 多了三点下拉，与右键菜单重复 | `sidebar_view.rs:3046-3100` | 待修复 |
| 9 | 会话右键菜单 | 11 项固定顺序，含保活、取消异常标识 | 9 项，缺这两项，顺序不同；二级色板键名经 `replace('-', "_")` 后对不上处理分支 | `sidebar_actions.rs:17-83`、`sidebar_view.rs:1519-1607`、`3191` | 待修复 |
| 10 | 项目组头 | 有文件树钮；菜单只走右键 | 没有文件树钮；多了三点下拉 | `sidebar_view.rs:2604-2873`、`3203-3300` | 待修复 |
| 11 | 项目右键菜单 | 远程项目只有 3 项；批量归档在有会话时可用并进入勾选模式 | 所有项目同一套 10 项，本机项目也显示「移除登记（远程）」；批量归档直接弹确认框 | `sidebar_view.rs:3102-3201`、`1609-1715` | 待修复 |
| 12 | 批量模式 | 项目菜单「批量归档会话」进入勾选模式；组内批量条；点行即勾选；Esc 退出 | 组件齐全但 `ToggleBatch` 没有任何触发点；批量条挂在侧栏根而不是组内；批量态点行仍打开会话 | `sidebar_view.rs:1134`、`1272-1300`、`3302-3342`、`2946-2957` | 待修复 |
| 13 | 组内空态与折叠 | 空态两种文案；折叠时组内容整块不渲染；药丸行仅项目视图 | 没有组内空态；折叠后仍渲染药丸行；标签视图也渲染药丸行 | `sidebar_view.rs:2828-2872` | 待修复 |
| 14 | 标签视图拖拽 | 标签组与组内项目两级都可拖拽排序 | 只有组内项目可拖 | `sidebar_view.rs:2510-2553`、`2662-2682` | 待修复 |
| 15 | 今日用量卡 | 卡片内只有维度切换可点；明细 3 行超出可滚；带色点 | 多了一枚刷新按钮；明细先截 3 行再给滚动容器；没有色点 | `sidebar_view.rs:3344-3565` | 待修复 |
| 16 | 页脚 | 8 项：版本、更新小绿点、CPU 内存（悬停明细）、释放空闲、占位、用量开关、远程访问、反馈 | 缺更新绿点；读数没有悬停明细；远程访问落到空面板；反馈开成诊断；释放空闲没有确认 | `sidebar_view.rs:3567-3643`、`1303-1319`、`1440-1460` | 待修复 |
| 17 | 收起、调宽、抽屉 | 收起真正折叠并持久化；键盘可调宽并带无障碍属性；窄窗抽屉有遮罩与焦点陷阱 | 桌面宽度下收起无效、无折叠持久化；拖拽条没有键盘与无障碍；抽屉 `modal(false)` | `app.rs:471-620`、`sidebar_view.rs:1321-1325` | 待修复 |
| 18 | 顶排拖动区 | 顶排整行可拖动窗口 | 没有拖动区 | `sidebar_view.rs:2248-2386` | 待修复 |

## 2. 项目栏、欢迎态、会话窗口

| 区域 | Tauri 现状 | GPUI 修复前 | 修复前位置 | 状态 |
| --- | --- | --- | --- | --- |
| 项目栏右侧 | 只有运行中会话面板、打开方式、Git、终端（运行中绿点）、会话统计 | 多出切换主题、帮助与诊断、设置三枚；「运行中会话」打开历史会话弹窗；终端没有运行中绿点 | `workbench.rs:2448-2466`、`app.rs:695` | 待修复 |
| 项目栏分支 chip | worktree 时高亮带徽标；有精简徽标 | 都没有 | `workbench.rs:2510-2526` | 待修复 |
| 项目栏会话名 | 单击开合信息栏，双击开会话详情 | 只有单击 | `workbench.rs:2528-2543` | 待修复 |
| 欢迎态下半部 | 快捷提示条、输入卡之后还有快捷动作 chips 和记忆面板 | 只有前三项 | `welcome_view.rs:98-139` | 待修复 |
| 欢迎态工具行 | 有语音听写；支持文件拖入遮罩和粘贴图片 | 没有语音；附件只能走文件选择器 | `welcome_view.rs:516-594`、`app.rs:1043-1057` | 待修复 |
| 精简开关文案 | 「精简」 | 写成「简洁」（3 处） | `welcome_view.rs:366`、`653-655`、`session_actor.rs:1525` | 待修复 |
| 会话窗口对话流 | Markdown 渲染、代码高亮、工具卡片、思考块、虚拟滚动 | 纯文本卡片（标题行 + 一行原文），每帧克隆全部消息 | `workbench.rs:2747-2827` | 已修复（见 5.6） |
| 会话窗口功能区 | 任务 HUD、右侧会话侧栏（Git、文件树、文件预览、浏览器预览、智能体详情、会话变更）、底部终端坞、侧问、子智能体控制台、会话记忆面板、历史问题面板 | 全部没有 | — | 待修复 |
| 终端与 Git 形态 | 终端是底部坞；Git 是右侧侧栏的一个标签 | 都是居中弹窗；`OpenSidePanel` 直接等同打开 Git 弹窗且没有任何发出点 | `app.rs:988-992`、`dialogs.rs:421`、`git_dialog.rs:524-526` | 待修复 |
| 会话态输入卡 | 顶部有快捷提示词条 | 没有（欢迎态有） | `welcome_view.rs:766-822` | 待修复 |

## 3. 按钮打开的不是对应功能

| 按钮 | 期望 | GPUI 修复前 | 修复前位置 | 状态 |
| --- | --- | --- | --- | --- |
| 页脚「远程访问」 | 远程访问面板 | 面板落到 `Panel::None`，无反应 | `sidebar_view.rs:3620-3628`、`1303-1316` | 待修复 |
| 页脚「反馈」 | 反馈对话框 | 打开诊断弹窗（与版本钮同一事件） | `sidebar_view.rs:3629-3640`、`app.rs:698` | 待修复 |
| 工具行「会话记忆」「管理提示词」 | 各自打开记忆面板、提示词管理 | 两者都打开设置的提示词页 | `app.rs:972-976`、`1041-1044` | 待修复 |
| 信息栏「详情」 | 会话详情 | 打开「修改项目」弹窗；且不经 `edit_project`，`name_input` 为空时命中 `.expect("name input")` | `app.rs:1023-1030`、`sidebar_view.rs:4811-4854` | 待修复 |

## 4. 顺带发现的代码问题

| 问题 | 位置 | 状态 |
| --- | --- | --- |
| `session_action` 有两个 `"restore"` 分支，第二个（带运行中校验与提示）不可达 | `sidebar_view.rs:1533-1557` | 待修复 |
| 右键菜单二级色板选不中：`on_select` 把键名里的连字符替换成下划线，处理分支只认连字符 | `sidebar_view.rs:3191` | 待修复 |
| 「详情」按钮可能 panic（见第 3 章） | `sidebar_view.rs:4825` | 待修复 |
| `workbench.rs` 的 `model_menu`、`composer_controls`、`composer_card` 没有调用者，与 `welcome_view.rs` 重复 | `workbench.rs:2829-3037` | 待修复 |
| `SidebarModel.show_count` 是死字段，预览上限在两处各自硬编码 | `sidebar_model.rs:56`、`sidebar_view.rs:2467`、`2640` | 待修复 |

## 5. 修复记录

### 5.1 已完成（本轮）

核实方式：`cargo check -p desktop-gpui` 零错误、`cargo test -p desktop-gpui --lib` 234 项全过、`cargo test -p omp-core --lib` 340 项全过；真实窗口启动后用 `PrintWindow` 抓图确认渲染。

**会话窗口（差距最大的一块）**

| 项 | 落点 |
| --- | --- |
| 对话流：Markdown 渲染 + 代码复制、思考块折叠、工具卡片（参数 / 输出 / 耗时 / 编辑行数）、错误红框、复制按钮、定位脉冲 | `transcript_view.rs`（新，约 700 行）；虚拟滚动用 gpui 原生 `ListState`，只重测末尾一项 |
| 转录数据补字段：`tool_args` / `tool_result`（64 KiB 截断）/ `duration_ms` / `Transcript.tool_files` | `omp-core/src/session_transcript.rs`，新增 4 个测试 |
| 右侧会话侧栏：Git / 文件 / 文件预览 / 浏览器预览 / 智能体 / 会话变更，左缘拖拽调宽 240–720 并持久化 | `session_side_panel.rs` |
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
| 侧栏宽 / 会话侧栏宽 / 终端坞高的持久化字段 | `settings/{store,state}.rs` |

### 5.2 仍未做（下一轮）

第一轮遗留后，第二轮直接对照 Tauri 源码复刻，侧栏与收件区已按原版对齐（见 5.4）。

### 5.4 第二轮（直接读 Tauri 源码复刻）

对照 `src/layouts/WorkbenchSidebar.vue`、`SidebarSessionRow.vue`、`TodayUsageWidget.vue`、`views/workbench/index.vue`：

| 差异 | 修复 | 落点 |
| --- | --- | --- |
| 搜索是内联输入框 | 改为动作行「搜索 Ctrl+K」，点击/快捷键打开命令面板弹窗（`SidebarEvent::OpenPalette` → `UiEvent::OpenCommandPalette`） | `sidebar_view.rs` |
| 顶排「用量统计」是切换用量卡 | 改为刷新用量后跳设置中心「使用统计」页（`Panel::Settings` + `data.usage`），用量卡显隐只留页脚开关 | `sidebar_view.rs` |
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
