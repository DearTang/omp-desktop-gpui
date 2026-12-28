# 22 · 会话界面行为基线（GPUI 迁移验收依据）

> 状态：v1（2026-12-24）。范围：`?task=<id>` 会话态的布局、消息流、输入栏与队列、右侧栏面板、
> 顶栏 / HUD / 信息栏、审批 / 提问 / 计划 / 扩展 UI、数据来源与持久化、快捷键、验收清单。
> 字段与口径对齐 [18 号主页基线](./18-home-behavior-baseline.md) §1；元素构成 / 顺序 / 出现条件 / 动作 / 命令或 RPC / 结果与持久化键一致即可，不要求像素与动效一致。
> 来源：`src/views/workbench/index.vue`、`src/views/workbench/components/*`、`src/services/omp/rpc-client.ts`。行号为工作树 2026-12-24 版本。

## 1. 会话态布局与元素顺序

路由 `?task=` 驱动（`src/views/workbench/index.vue:5`）：`new` = 欢迎态（见 21 号基线），`<id>` = 打开/恢复任务（`:414` 监听 `[route.query.task, route.query.cwd]`）。

自上而下（`src/views/workbench/index.vue:665-1040`）：

| # | 块 | 出现条件 | 关键内容 / 事件 |
| --- | --- | --- | --- |
| 1 | 项目栏 `.project-bar` (`:665-740`) | 始终（欢迎/会话共用） | 项目选择器（会话中锁定只读，欢迎态可切换/新建）；分支 chip（worktree 时带 `gitWorktreeBadge`）；`lean` 徽标（`leanBadge`，`:719`）；`SessionNameBar`（仅会话）；`LiveSessionsPanel`；open-with 下拉；git 按钮；终端开关；会话统计按钮 |
| 2 | 连接告警条 (`:822-838`) | `activeTask.connectionLost`（`omp.remoteDev.disconnected` / `reconnect` / `endSession`） | 只读；`!currentProjectRemote` 时另显 `remoteControlled`（`omp.remoteDev.controlled` / `interruptRemote`） |
| 3 | 内容框 | 会话态 | `!currentProjectRemote` 时可被 `WorkflowPanel` / `FlowComposeDialog` 替代；否则 `.session-main` 网格列由 `sideGridStyle` 计算（`components/use-workbench-panels.ts:187`）：无侧栏单列，有侧栏 `minmax(0, 100-split fr) 5px minmax(320px, split fr)` |
| 4 | 会话主列 → 转录区 | 会话态 | `TranscriptPane`（`components/TranscriptPane.vue`）。单栏时内容 70% 居中且 `min-width: min(960px, 100%)`（`index.vue:1573-1593`） |
| 5 | `.session-hud-rail` → `TaskHudPanel` | `!currentProjectRemote` | 事件 `select-agent` / `select-run` / `stop-agent` / `stop-terminal` / `open-terminal` |
| 6 | `ComposerBar` | 会话态 | `#prompts` 插槽内嵌 `QuickPromptBar mode="session"`；见 §3 |
| 7 | 侧栏拖拽条 `role=separator` | `sessionUi.sideTabs.length > 0` | 拖动写 `settings.sideWindowSplit`；键盘 ←/→ ±2、Shift ±10、Home/End、双击重置 `SIDE_WINDOW_SPLIT_DEFAULT`；`aria-valuenow = sideWindowSplit` |
| 8 | `TaskSidePanel` | `sideTabs.length > 0` | 远程项目态只留 `files` / `git` / `preview`；见 §4 |
| 9 | `SubagentPanel` | `sessionUi.subagentsOpen` | 独立模态 |
| 10 | `BtwPanel` | `!currentProjectRemote && sessionUi.btwOpen` | 宽 `min(760px, 100vw-48px)`，无 footer |
| 11 | `SessionMemoriesPanel` | `!currentProjectRemote && sessionUi.memoriesOpen` | `@restart` → `restartSessionForMemories` |
| 12 | `TerminalDock` | `terminalStore.open && !currentProjectRemote && myTerminalTotal>0` | `v-show` 保持挂载；owner-key = taskId（欢迎态 `welcome:<path>`） |
| 13 | 拖入遮罩 `.drop-overlay` | `dragOver` | 提示 `omp.dropToAttach` |
| 14 | 对话框 | 按需 | `SessionStatsDialog`（`!currentProjectRemote`）、`AbnormalSessionsDialog`、类型选择 `MyDialog` |

## 2. 消息流渲染

`src/views/workbench/components/TranscriptPane.vue`、`MessageRow.vue`、`ToolCard.vue`、`ToolGroupRow.vue`、`MarkdownCodeBlock.vue`、`MessageMarkdown.vue`：

- 空态 `omp.emptyTranscript`；加载中 `historyBusy` / `sessionStarting`。
- 顶部状态条（`:1830-2020`）：瞬时/平均速度、上下文容量入口（`ContextPanel`）、`CapabilityPanel`、会话信息 `infoOpen`、导出 HTML、`/compact`。
- 浮动工具条：渲染模式切换（虚拟化阈值 `VIRTUALIZE_AFTER`）、`QuestionHistoryPanel` 入口、btw、回到底部。
- Footer 工具：`/share`（`session.prompt('/share','followUp')` `:1683`）、`abort`（`:1714`）、`clearContext`（`:1735`）、重命名（`set_session_name`）、导出 HTML（`export_html`）、会话 id 复制（`omp` 文案）。
- 折叠状态由 `MessageRow` 经 `collapse-change` 写回 `patchMessageCollapse`。

`MessageRow` 条目类型（顺序即单条消息内渲染顺序）：

| 条目 | 结构 | 操作 |
| --- | --- | --- |
| workflow 提示（`customType` 为 `workflow-result` / `workflows`） | `Markdown` | — |
| `role === 'system'` | `.system-line` | — |
| `role === 'command'` | `.command-block` 命令标题 + `<pre>` | — |
| `role === 'user'` | `.user-block` 文本 + 图片缩略图 | 图片点击开 `AppImageViewer` |
| assistant 思考 | 折叠钮（`omp.thinkingBlock` / `thinkingDuration` / `thinkingLive`）+ `<pre>` | 点击展开/收起并持久化折叠态 |
| 正文 | `MessageMarkdown`（流式 debounce 120ms、`annotatable=planPending`、长文折叠、本地路径点击） | 链接/本路径打开文件（失败 `omp.openFailed`；远程态 `omp.remoteDev.openWithLocalOnly`）；长文折叠 `omp.longTextCollapse` |
| 中断 | `omp.replyInterrupted` | — |
| 工具调用 | 相邻 ≥2 个 read/search 且未失败 → `ToolGroupRow`，其余 `ToolCard`；失败工具不并组 | 见下 |
| 计划卡 | `omp.planBadge`；pending 时 `PlanRun`（`omp.planRun`）/ `PlanAdjust`（`omp.planAdjust`） | emit `plan-run` / `plan-adjust` |
| 计划批注 | 计数/标题、`omp.planAnnotateClear`、`omp.planAnnotateSend` | emit `plan-annotate-send` |
| 回合汇总 | `omp.turnTokens` / `omp.turnElapsed` / `omp.turnBackgroundJobs` | — |

工具卡与代码块：
- `ToolCard`：头按钮展开/收起；运行态脉冲点、耗时、`+N` 行、溢出提示；路径按钮 emit `open-file`（`omp.toolOpenFileTip`）；`browserDetails` 按钮 emit `open-preview`（`omp.browserPreviewOpen`）；展开体含 `askPairs`（`omp.askUnanswered`）、`ToolArgsBlock`（`omp.toolArgs`）、`ToolOutputBlock`（`omp.toolOutput`，内含 `TranscriptRawOutput`）、工具图片网格（`AppImageViewer`）；错误标签 `omp.toolError`。
- `ToolGroupRow`：统计头（`omp.toolGroupRead` / `toolGroupSearch` / 运行中）+ 子项 `ToolCard`；emit `open-file` / `expanded-change` / `tool-expanded-change`。
- `MarkdownCodeBlock`：折叠（`block.folded`）、复制（`navigator.clipboard.writeText`，`omp.copyRawOutput`）、换行开关（`omp.codeBlockWrap`）、展开/收起（`omp.codeBlockExpand/Collapse`）、行数（`omp.rawOutputLines`）。
- `TranscriptRawOutput`：复制（`omp.copyOk` / `copyFail`）、已保存输出文件卡（行数/字节）、复制路径（`omp.copyRawOutputPath`）、打开文件夹（`openInApp('explorer')`）；状态 `rawOutputPending` / `rawOutputSaving` / `rawOutputSaveFailed`。
- `SvgChartBlock`：SVG 图表渲染（`omp.svgChartTitle`）、超限 `omp.svgChartTooLarge`、失败 `omp.svgChartRenderFailed`、导出 PNG（`omp.svgChartSaved` / `svgChartSaveFailed`）。

- **GPUI 行为修正（transcript-ui）**：被打断的 assistant `message_end`（`stopReason` 为 aborted / interrupted / cancelled / error / failed 或 `interrupted: true`）会把仍处于 running 的工具收口为 error；正常 `message_end` 不改工具状态（勘误 `.tmp/dev-squad-brief/output.md:102` 旧表述）。
- **GPUI 行为修正（transcript-ui）**：回到底部按钮以 `ListState::is_following_tail` 作为 pinned 判据（`PIN_GAP=48` / `USER_SCROLL_TTL_MS=600`），点击后 `FollowMode::Tail` + `scroll_to_end` 贴底；渲染模式开关在行数 > 120 时出现在浮动工具条，可切换 `transcript-full-list` 完整渲染。
- **GPUI 行为修正（三处对齐 Tauri）**：浮动工具条只保留 `.float-tools` 图标栏（渲染模式 / 历史问题 / 侧问 / 回到底部），不再叠加 `transcript_view` 的文字按钮条；扩展状态卡 / 挂件卡只在能力 Popover 内渲染，不常驻输入卡上方；shell 运行输出面板改为右侧「终端」标签（按 HUD 选中项展示，未选中回退最近一次运行），不再常驻底部。
- **GPUI 行为修正（transcript-ui）**：历史加载中显示「正在加载历史 {loaded}/{total}」，失败显示「历史加载失败：{err}」并提供重试（`ReloadHistory{full:false}`），截断芯片「查看完整会话」触发 `ReloadHistory{full:true}`。

## 3. 输入栏与队列

`src/views/workbench/components/ComposerBar.vue`（会话态与欢迎态的差异见 21 号基线）：

- 禁用条件：`!session || status.exited || optimizing`。
- 队列区：本地队列 `MyDraggableList` 拖排序；每项「立即运行」`runQueuedNow` 与删除 `queue.remove`（`omp.queueRemove`）；`omp.queueOmpCount{n}`；omp 原生队列只读（`omp.queueNativeTitle`，行分 `steering` / `followUp`，live 标 `queueNativeLive`）。
- 输入区：图片 chips（点击 `openImagePreview`，`omp.messageImageZoom`；删除 `omp.imageRemove`）、附件 chips（`omp.attachmentRemove`）、`SlashCommandMenu`（`/`）、`FileMentionMenu`（`@`）、`ComposerTextarea`（3–14 行，`placeholder=omp.inputPlaceholder`）、听写预览（`omp.dictationListening` + 取消）。
- 控制条顺序：附件 `+`（`omp.attachFiles`，远程隐藏）→ 听写 → 模式下拉（四档，`omp.chatModeLabel`，`onModeCommand` 写 `settings.chatMode`/会话 chatMode）→ 次要簇（优化提示词 `omp.optimizePrompt` / `omp.optimizing` / `omp.optimizeRestoreHint`；存为流程 `omp.flowSaveCurrent`；会话规则 `omp.sessionRulePanelTitle`；目标 `omp.goalTitle`；还原原提示 `omp.restoreOriginal`）→ 窄宽收进 `ComposerMore`（`use-collapsible-row.ts` ResizeObserver + rAF，`:40,103,112`）→ 运行指示胶囊（`omp.turnRunning` + 秒）→ 子智能体/终端计数（`omp.hudAgentsTitle` / `hudTerminalTitle` / `hudMyTerminalTitle`）→ `ModelPicker`。
- 次要钮禁用条件：优化提示词在空文本 / 发送中 / 优化中 / 以 `/` 开头时禁用。

动作 → 处理函数 → RPC → 结果：

| 动作 | 入口 | RPC / 调用 | 结果 |
| --- | --- | --- | --- |
| 发送 / 入队 | `submit()`（`:1752`）Enter | `session.prompt(message,'followUp',images)`（`rpc-client.ts:1377`）；先 `onBeforeSend`（计划模式打字批准） | 清空草稿；emit `sent`；写 prompt 历史；`clearSubmittedComposerState` |
| 运行中发送 = 排队 | `submit()` → `enqueueCurrent` | — | `streaming + queue 空 + !awaitingResponse` 时 `drainQueue()`（`:1229`）逐条 prompt |
| 立即执行（打断） | Ctrl/Cmd+Enter → `submitInterrupt()`（`:1796`）；队列项 `VideoPlay` → `runQueuedNow()`（`:1270`） | 运行中 `session.abortAndPrompt(text, images)`（`rpc-client.ts:1407`）；空闲 `prompt(...,'followUp')` | 队列项移除 |
| 队列编辑 / 合并 | `commitQueueEdit` → `QueueEditDialog`；`applyQueueMerge` → `QueueConsolidationDialog` | 纯本地；合并校验 `queue.revision`，过期 `omp.queueMergeStale`，依赖组禁移 `omp.queueMergeDependency` | 队列更新 |
| 停止当前回合 | `stopTurn()`（`:1207`） | `session.abortAndRestoreQueue()`（`rpc-client.ts:1500` 发 `abort_and_restore_queue` + `abort_bash`，失败退回 `abort`） | 还原 `steering`/`followUp` 到本地队列；toast `omp.stopRestoredQueue` / `stopFailed` |
| 仅停止 bash | footer | `abort_bash`（`rpc-client.ts:1535`） | — |
| 重试 / 重发 | footer | `prompt('/retry')`（`:1560`）、`abort_retry`（`:1740`） | — |
| 计划模式提交 | `approvePlanByTyping`（`use-workbench-plan.ts:198`） | 返回 true 不排队，`prompt(...,{planApproval})` | 写 `session.modeSignature` / `modeDirectiveSent` |
| 计划执行 / 调整 | `TranscriptPane` 的 `run-slash` / `plan-run` / `plan-adjust` | `session.prompt(confirmText|feedback,'followUp')`（`use-workbench-plan.ts:159,188`） | 清 `planNotes` |
| 计划批注 | `plan-annotate-send` | `buildPlanFeedback` → `session.prompt(feedback,'followUp')` | `writePlanNotes(..., null)` |
| 草稿持久化 | 切走 `saveComposerState(tabId, snapshot)`；切回 `takeComposerState`（`composer-extras.ts:153-176`） | 模块级 Map，LRU 淘汰 | **不写 localStorage / settings**；关闭会话 `discardComposerState` |

## 4. 右侧栏与各面板

`TaskSidePanel.vue`：tab 规范序 `SIDE_PANEL_ORDER`：`agents` → `terminal` → `files` → `changes` → `git` → `preview`（`session-ui-state.ts`），标签 `omp.sideTabAgents/Terminal/Files/Changes/Git/Preview`。

- 过滤：`preview` 在远程作用域隐藏；`changes` 仅当传入 `props.changes`；project-only（远程项目）只留 `files` / `git` / `preview`。
- 交互：`addMenu` 列出未打开 tab；tab Enter/Space 切换（`:278-279`）；关闭 tab 时 files/changes 有未保存（`fileDraftDirty`）二次确认（`omp.fileViewUnsavedTitle` / `Message` / `Discard`）；关闭窗口按钮 `omp.sideWindowClose`。
- 宽度持久化 `settings.sideWindowSplit`（`use-workbench-panels.ts:187,211,275`）；面板 `min-width: 320px`。
- `session-ui-state.ts`：`Map<tabId, reactive>`，`MAX_SESSION_UI = 20` LRU，**仅内存不持久化**。

各面板（细节以源码为准，标「待核实」的为本次未逐行核对）：

| 面板 | 元素 / 操作 | 数据来源与刷新 | RPC / 命令 |
| --- | --- | --- | --- |
| Agents | 运行组 / detached 组（emit `open-subagents`）/ 已结束组；空态 `omp.sideAgentsEmpty`；聚焦显示 `AgentDetailPanel` | `session.state.subagents` 推送；`session.refreshSubagents()` | `cancelSubagent(id)`（`SubagentPanel.vue:110`） |
| AgentDetailPanel | 耗时、重载 transcript（`omp.subagentTranscriptReload`）、关闭、背景标记、起止时间、prompt | `use-subagent-transcript.ts` 轮询 | 具体方法待核实 |
| SubagentPanel 模态 | steer 输入（Enter 提交、Shift 换行）、取消确认 | 打开时刷新 | steer / cancel（方法待核实） |
| terminal / TerminalDock | 运行中/已结束 `TerminalRunPanel`；tab Enter/Space；空态 `omp.sideTerminalEmpty`；顶沿拖拽写 `settings.terminalDockHeight`；owner 维度 `terminalStore.tabsOfOwner/runningCountOfOwner/activeTabOfOwner` | Pinia `terminalStore`；`pendingCommand` 自动运行 | PTY 命令（`TerminalView.vue:195,249,271,282,301`，命令名待核实） |
| TerminalRunPanel | 命令名、关闭 `omp.agentClose`、背景、起止时间、输出 `<pre>`（`omp.runOutputEmpty`） | `task-hud.ts` 汇总 | — |
| files | `FileTreePanel`：懒加载目录、branch 标签、创建分支菜单 `omp.fileTreeNewBranch`、刷新、空/失败 `omp.fileTreeEmpty/LoadFailed`、无工作区 `omp.fileTreeNeedWorkspace`；Ctrl/Cmd+A、Esc、Enter、→/←（`FileTreePanel.vue:331-368`） | `gitStatus` 等 | `fileTree*` / `gitBranchCreate` 等（命令名待核实） |
| FileViewPane | 编辑缓冲、dirty、`Ctrl/Cmd+S` 保存（`:1056`）、Tab 缩进、还原/取消暂存/删除（`omp.fileViewRevert` / `Unstage` / `Delete`）、截断提示 `omp.fileViewTruncated` | 读写文件 API | 命令名待核实 |
| changes | `SessionChangesPanel`：检查点历史、回退（`gitCheckpointPreview/Rewind`）、redo（`gitCheckpointRecordRewind` / `DropRewind`） | `use-session-changes.ts`：`gitCheckpointChain` / `Snapshot` / `Status`；窗口事件 `GIT_WORKSPACE_CHANGED_EVENT` 刷新 | `gitCheckpoint*` |
| SessionChangesPill | 输入栏上方 pill（`ComposerBar.vue:2051`）：`omp.sessionChangesPillCount{n}`，点击 emit `open-all`；悬停列出前几条 | 由 `changes` 派生 | — |
| git（本地） | `GitPanel`：暂存/取消、提交（`omp.gitCommitSuccess` / `NothingStaged` / `IdentityMissing`）、丢弃确认、刷新定时器、`GitDiffView` | `gitStatus` / `gitDiff` / `gitCommit` 等 | `GitPanel.vue:182-211,329-384` |
| GitDiffView / DiffCommentDialog | 逐行/范围选中（Shift/Ctrl 扩展、方向键）、Enter 或 Space+mod 评论；评论对话框 Ctrl/Cmd+Enter 应用、可删除、stale 提示 `omp.reviewCommentStale` | props diff | 上层持久化待核实 |
| GitCommitGraph / GitBranchPicker | 提交图节点详情、空态 `omp.gitHistoryEmpty`；分支下拉、命名校验 `omp.gitBranch*`、无仓库 `omp.gitBranchNoRepoShort` | 打开时查询 | 命令名待核实 |
| RemoteGitPanel | 远程 git 状态只读 + 刷新 `omp.gitRefresh`；非仓库 `omp.gitNotRepository`、无变更 `omp.gitNoChanges` | 远程 shell 命令 | `use-workbench-remote` |
| preview | `BrowserPreviewPanel`：URL 输入 `omp.browserPreviewPlaceholder`、打开 `omp.browserPreviewOpen`、截图区 `omp.browserPreviewScreenshot`、加载 `omp.browserPreviewLoading` | `sessionUi.previewUrl` / `previewScreenshot` | 本地预览桥（命令待核实）；纯 GPUI 降级见 23 §6 |
| ContextPanel | 上下文分段（messages / SystemTools / McpTools / Skills / SystemPrompt / Other）、速度、压缩开关 emit `toggle-engine-compaction` | `get_session_stats` | `set_auto_compaction`（`rpc-client.ts:1730`） |
| CapabilityPanel | 使用过/全部切换、运行时能力、MCP 禁用原因、点击运行命令 emit `run-command` | 会话 capabilities / MCP 状态 | — |
| ExtensionWidgetCards | 扩展卡片聚合，超出显示 `omp.extWidgetMore{n}` | 扩展 widget | — |
| SessionMemoriesPanel | 会话记忆 / 护栏两个 tab；列出项目记忆与已挂载 id；可重启时 emit `restart` | 本地 store（`listMemoriesOf` / `listGuardrailsOf` / `memoryIdsOf` / `guardrailIdsOf`） | — |
| BtwPanel | 侧问输入（Enter 提交、Shift 换行）、附件、历史 `session.btwHistory()`、发送 `session.btw(...)`、失败 `omp.btwFailed`、宽度 `settings.btwPanelWidth`（拖拽 / ←→ ±24）、注入主会话 steering | `btwHistory` | `btw` |
| QuestionHistoryPanel | 提问历史；打开时 `session.getSessionTree()`；emit `jump` / `branched` / `session-switched` | tree + messages | `branch`（`branchAt`） |
| SessionStatsDialog | 当前项目统计、空态 `omp.statsEmpty`、裁剪失败 `omp.detectFail` | 统计 API（命令待核实） | — |
| LiveSessionsPanel | 顶部栏存活会话浮层（`omp.liveSessionsTitle` / `Empty`）、点击 emit `open`、kill（`omp.killSession`，toast `omp.sessionKilled`） | 会话注册表（来源待核实） | kill 待核实 |
| WorkflowPanel / FlowComposeDialog | 工作流列表、编辑 JSON 校验、保存 toast、导出产物、删除确认；流程摘要（`buildSessionDigest`）、错误 `omp.flowCompose*`、保存 toast | 项目/用户文件；`session.state.messages` | 无 RPC，走会话 prompt |
| QueueEditDialog / QueueConsolidationDialog | 队列文本编辑+附件；合并分组上移/下移/拆分/应用、stale 禁用 | 本地队列 | — |
| TerminalView | xterm 挂载、`shellPath: settings.terminalShell`、自动运行 `autoRun`、退出 `terminalStore.markExited` | store | PTY 命令 |

## 5. 顶栏 / HUD / 信息栏

- `SessionNameBar.vue`：仅会话态；单击 emit `toggle`（折叠/展开信息栏），双击 emit `open-details`（打开会话详情）。
- `TaskHudPanel.vue`（`!currentProjectRemote`）：可折叠；分组 我的终端（`omp.hudMyTerminalTitle` / `Running` / `Open`，点击 `open-terminal`）、进程（`omp.hudProcessTitle`）、agent 终端（`omp.hudTerminalTitle`，停止 `stop-terminal`）、子智能体（`omp.hudAgentsTitle`，停止 `stop-agent`，选中 `select-agent` / `select-run`）；待办折叠 `omp.hudTodoExpand/Collapse`；展开态存 `sessionUi.hud*Open` / `hudCollapsed`。
- `TranscriptPane` 信息栏：`infoBarExpanded = sessionUi.infoBarExpanded ?? settings.sessionInfoBarExpanded`（`:1408`）；`infoOpen` 打开信息面板。
- 项目栏：open-with 目标 `settings.openTarget`；切换项目 `settings.setActiveWorkspace`（`use-workbench-projects.ts:203-316`）。

## 6. 审批 / 提问 / 计划 / 扩展 UI

`src/views/workbench/components/UiRequestDialog.vue`、`src/services/omp/rpc-client.ts`：

- 来源：`extension_ui_request` 帧（`rpc-client.ts:1828`），按 `method` 映射 `select` / `confirm` / `input` / `editor` / `ask` / `form`；标题 `omp.approvalTitleGeneric` / `omp.askDialogTitle` / 请求自带 / `omp.uiRequestTitle`。
- 回传：`session.respondUi(id, fields)` → `notify('extension_ui_response', { id, ...fields })`（`rpc-client.ts:1807-1811`，单向无回帧；失败仅 `logWarn`）。
- 字段：`confirm` → `{ confirmed }`，取消 `{ cancelled: true }`；`select`/单问 → `{ value }`（其他项 `ASK_OTHER_LABEL`）；`ask` 批量 → `{ answers }`（分页 `askPager`、多选 `omp.askMultiHint`、翻页 `omp.askPreviousQuestion/NextQuestion`、自定义 `omp.askCustomPlaceholder`）；`form` → `{ data }`。
- 展示：MCP 工具标识 `omp.approvalMcpTool`；提示 `omp.approvalHintDeny` / `approvalHintOnce`。
- 键盘：↑↓←→ 移动、Enter 确认、Esc 取消（confirm `:476-492`、ask `:1086-1113`）；自定义项不参与 ↑↓；Tab 焦点圈闭；`askTimer` 计时。
- 队列：`rpc-client.ts` 维护请求队列，应答先出队，失败放回（`:52,1824`）；`rpc-client.ts:1259` 对某类请求自动确认（触发条件待核实）。
- 计划确认：打字批准 `approvePlanByTyping` + 计划卡按钮，均为 `session.prompt(...,'followUp')`；批注合并成反馈文本。
- 扩展 widget：`extension_widget` → `ExtensionWidgetCards`；`extension_error` 归入失败提示（`rpc-client.ts:1097-1109`）。

## 7. 数据来源与持久化

- **内存（不持久化）**：`session-ui-state.ts` Map（上限 20 LRU）：`sideTabs`、`sideTab`、`btwOpen`、`subagentsOpen`、`memoriesOpen`、`historyOpen`、`contextPanelOpen`、`capabilityPanelOpen`、`hud*`、`focused*`、`changeRequest`、`fileDraftDirty`、`selectedSubagentId`、`forceExpanded`、`infoBarExpanded`、`infoOpen`、`proseOnly`、`planNotes`；`composer-extras.ts` `composerSnapshots` Map；`pending-jump.ts`；`temp-prompts.ts` 写 `sessionStorage`（按 tabId，关会话清）。
- **localStorage**：`use-workbench-welcome.ts:180,191` 的「不再提示」键（具体键名待核实）。
- **settings（`omp-settings`）键**：`sideWindowSplit`、`sessionInfoBarExpanded`、`chatMode`、`promptHistoryLimit`、`btwPanelWidth`、`terminalDockHeight`、`terminalShell`、`modelCatalog*`、`modelChoiceStats`、`providers`、`disabledProviders`、`providerAliasMap`、`providerOrder`、`activeWorkspace`、`recentWorkspaces`、`resolvedModel`、`defaultThinking`、`openTarget`、`smartPlanEnabled`、`disabledTools`、`outputLanguage`、`usageWidgetTheme`。
- **会话状态**：`OmpSession`（`rpc-client.ts`）`state.status`（`streaming`、`awaitingResponse`、`exited`、`exitCode`、`queuedMessageCount`）、`state.messages`、`state.subagents`、`state.models`、`chatMode`、`goal`、`modeSignature` / `modeDirectiveSent`。
- **关键 RPC 方法**（`rpc-client.ts`）：`prompt`(1377)、`abort_and_prompt`(1407)、`steer`(1429)、`follow_up`(1446)、`abort`(1468)、`abort_and_restore_queue`(1500)、`abort_bash`(1535)、`abort_retry`(1740)、`set_todos`(1591)、`get_state`(1597)、`get_available_models`(1658)、`get_available_commands`(1670)、`get_session_stats`(1679)、`set_model`(1693)、`set_thinking_level`(1701)、`set_fast_mode`(1705)、`set_slow_mode`(1715)、`set_auto_compaction`(1730)、`set_steering_mode`(1745)、`set_follow_up_mode`(1749)、`set_interrupt_mode`(1754)、`compact`(1759)、`clear_context`(1765)、`set_session_name`(1770)、`export_html`(1779)、`dictation_start/stop`(1790/1795)、`handoff`(1804)、`extension_ui_response`(notify, 1810)、`branch`(2133)、`fork`(2146)，以及 `btw` / `btwHistory` / `refreshSubagents` / `cancelSubagent` 等（后几项待核实行号）。
- **轮询 / 定时**：`GitPanel` `setInterval`、`TranscriptPane` 用量计时（`:842`）、`UiRequestDialog` 计时（`:897`）、`use-git-status` 计时、`use-subagent-transcript` 轮询、`use-workbench-sessions` `mcpPendingTimer`。

## 8. 会话态快捷键

| 作用 | 键 | 位置 |
| --- | --- | --- |
| 发送 / 入队 | Enter | `ComposerBar.vue:1699` |
| 打断并发送 | Ctrl/Cmd+Enter | `ComposerBar.vue:1699` |
| 换行 | Shift+Enter | `ComposerBar.vue` |
| 历史草稿切换 | 首/末行 ArrowUp / ArrowDown | `ComposerBar.vue:1671-1674` |
| 打开历史选择器 | Ctrl/Cmd+ArrowUp | `ComposerBar.vue:1653` |
| 斜杠菜单 / 文件提及 | ↑↓ 选择、Tab/Enter 接受、Esc 关闭 | `use-slash-commands.ts:253-268`、`use-file-mentions.ts:144-159` |
| 审批 / 提问对话框 | ↑↓←→、Enter、Esc（多选空格） | `UiRequestDialog.vue:476-492,1086-1113` |
| 侧栏拖拽 | ←/→ ±2、Shift ±10、Home/End、双击重置 | `use-workbench-panels.ts:229-237,275` |
| 侧栏 tab 切换 | Enter / Space | `TaskSidePanel.vue:278-279` |
| Btw 发送 / 换行 / 调宽 | Enter / Shift+Enter；←/→ ±24 | `BtwPanel.vue:229,324-325,403` |
| 终端坞 tab | Enter / Space | `TerminalDock.vue:195-196` |
| 文件树 | Ctrl/Cmd+A、Esc、Enter、→ 展开、← 收起 | `FileTreePanel.vue:331-368` |
| 文件编辑 | Ctrl/Cmd+S 保存、Tab 缩进 | `FileViewPane.vue:1056-1058` |
| Git diff | ↑/↓ 选行、Enter 评论、Shift/Ctrl+Space 扩展 | `GitDiffView.vue:131-190` |
| 评论对话框 | Ctrl/Cmd+Enter 应用 | `DiffCommentDialog.vue:109-110` |

## 9. 验收清单（20 条）

1. 打开 `?task=<id>` → 项目栏（项目名锁定只读 + 分支 chip + lean 徽标可选 + 会话名）+ 连接告警条（如断开）+ 转录区 + HUD + 底部输入栏；无侧栏时单列居中，有侧栏时按 `sideWindowSplit` 分列。
2. 项目栏元素顺序：项目选择器/锁定按钮 → 分支 chip → lean 徽标 → `SessionNameBar` → `LiveSessionsPanel` → open-with → git → 终端 → 统计。
3. 空文本回车不发送；非空回车 → `session.prompt(...,'followUp')`，草稿清空，出现运行胶囊 `omp.turnRunning`。
4. 回合运行中回车 → 消息进入本地队列（`omp.queueOmpCount`）；回合结束 `drainQueue` 逐条 `followUp`。
5. 运行中 Ctrl/Cmd+Enter → `abort_and_prompt`；点击队列项 `VideoPlay` → 运行中 `abort_and_prompt`、空闲 `follow_up`，成功后移除该项。
6. 点击停止 → `abort_and_restore_queue`（+ `abort_bash`；失败退回 `abort`），`steering`/`followUp` 回填本地队列并 toast `omp.stopRestoredQueue`。
7. 队列拖排 / 删除 / 编辑为本地状态；合并 stale 时应用禁用并提示 `omp.queueMergeStale`。
8. `/` 弹命令菜单、`@` 弹文件提及，键盘 ↑↓/Tab/Enter/Esc 生效。
9. 输入栏过窄时次要钮（优化/存流程/规则/目标/还原）收进 `ComposerMore`，变宽后还原。
10. 相邻 ≥2 个 read/search 工具调用折叠为 `ToolGroupRow`；失败工具独立成 `ToolCard`；路径 emit `open-file`，浏览器详情 emit `open-preview`。
11. 代码块可复制、切换行、折叠/展开；长输出可复制/打开文件夹/复制路径；SVG 图表可导出 PNG。
12. 添加侧栏 tab：顺序严格 `agents → terminal → files → changes → git → preview`；远程作用域无 `preview`；files/changes 未保存时关闭弹确认；`sideWindowSplit` 拖拽/键盘/双击重置并持久化。
13. files tab：目录懒加载、点文件进 `FileViewPane`、`Ctrl/Cmd+S` 保存、dirty 关闭确认。
14. `extension_ui_request`（confirm / select / ask / form）→ 对话框；确认/取消/选项回传 `extension_ui_response`，id 回显；Esc 等同取消；请求先出队、失败回队。
15. 计划卡 pending 时「执行」emit `plan-run`、「调整」emit `plan-adjust`；批注发送 → `prompt(反馈,'followUp')` 且清 `planNotes`；计划模式打字批准见 §3。
16. Btw：发送 `session.btw(...)`，历史 `btwHistory()`，注入主会话走 steering；宽度写 `settings.btwPanelWidth`。
17. 终端坞在 `terminalStore.open && myTerminalTotal>0` 出现；顶沿拖拽写 `settings.terminalDockHeight`；tab Enter/Space 切换。
18. 断开连接显示 `MyAlert`（`omp.remoteDev.disconnected`），恢复后消失；`remoteControlled` 条仅在非远程项目显示。
19. `SessionNameBar` 单击开合信息栏、双击打开详情；HUD 各组可折叠且停止/选中事件生效。
20. 切走会话再切回，草稿由 `takeComposerState` 恢复（不写 localStorage）；超过 20 个会话后 LRU 淘汰。

## 10. 风险与待核实

- `session-ui-state.ts` 与 `composerSnapshots` 均为内存 LRU（20），复刻时若忽略淘汰语义会与 Tauri 不一致。
- `extension_ui_response` 为单向 notify：必须先出队、失败回队，顺序敏感。
- `abortAndRestoreQueue` 失败退回 `abort` 的两段式降级，且并行发 `abort_bash`。
- `clearSubmittedComposerState` 依赖「提交草稿仍等于当前草稿」判断，避免覆盖新输入。
- 计划模式 `modeSignature` / `modeDirectiveSent` 注入时机与 `planApproval` 剔除 `omp.modePlanDirective`。
- 计划批注 / 打字批准与普通发送共用 Enter，`onBeforeSend` 返回 true 时不得入队。
- 待核实项（本次未逐行读源码）：`LiveSessionsPanel` 数据源与 kill 命令、`SessionStatsDialog` 统计命令、Git 系列/PTY/预览桥/流程落盘的实际 `@/api/omp/commands` 函数名、`BtwPanel`/`SubagentPanel` 的 RPC 方法行号、`rpc-client.ts:1259` 自动确认触发条件、`DiffCommentDialog` 上层持久化、`session-branch.ts`/`task-hud.ts` 导出签名。
- 与 18 号基线的差异：18 号 §3.1 项目栏未列 `lean` 徽标 / open-with / 统计按钮；18 号「内容宽约 70% 最小 960px」仅指无侧栏单列（`index.vue:1573-1593`），有侧栏时列宽由 `sideGridStyle`（`use-workbench-panels.ts:187`）决定。以本文为准。
