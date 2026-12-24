# 21 · 新建会话（欢迎态）行为基线（GPUI 迁移验收依据）

> 状态：v1（2026-12-24）。范围：`?task=new` 欢迎态的界面结构、输入卡逐项行为、弹层菜单、会话创建与首条消息闭环、数据来源与持久化、快捷键、验收清单。
> 字段与口径对齐 [18 号基线](./18-home-behavior-baseline.md) §1；元素构成 / 顺序 / 出现条件 / 动作 / 命令或 RPC / 结果与持久化键一致即可，不要求像素与动效一致。
> 来源：`src/views/workbench/index.vue`（模板 1029–1500）、`src/views/workbench/components/*`、`src/layouts/index.vue`。行号为工作树 2026-12-24 版本。

## 1. 界面结构与元素顺序

### 1.1 壳层与顶排

- 生产壳层 `src/layouts/index.vue`（`WorkbenchShell`）：左侧 `WorkbenchSidebar`（见 18 号基线 §2），右侧主区由路由组件接管；负责侧栏宽度/折叠/窄视口抽屉、`SearchPalette`、`Ctrl+K` / `Ctrl+N` 快捷键执行体（`registerShortcutHandler('search'|'newSession')`，`createSession()` push `/workbench?task=new&t=…`）。
- 顶排 `.project-bar`（`index.vue:675-800`）：欢迎态项目选择器可切换 / 新建本机与远程项目；右侧依次为打开方式下拉、Git 管理、底部终端开关、会话统计。`LiveSessionsPanel` 在欢迎态同样渲染；`SessionNameBar` 仅会话态。
- 路由：`?task=new` 欢迎态；`?task=<id>` 会话态；`?task=new&cwd=<项目>` 由 watch 把 `settings.activeWorkspace` 切过去（`index.vue:413-433`）。

### 1.2 欢迎态内容（`index.vue:1029-1475`，从外到内）

`div.welcome` 垂直居中：

1. **问候语** `h1.welcome-greeting`（`:1055`）：按本地小时四段 i18n：`omp.greetingNight`（<6）、`omp.greetingMorning`（<12）、`omp.greetingAfternoon`（<18）、`omp.greetingEvening`（`use-workbench-composer.ts` 的 `greeting`）。
2. **快捷提示词条** `QuickPromptBar mode="welcome" :cwd="settings.activeWorkspace"`（`:1057-1064`）：`v-if="!selectedRemoteHostId"`（远程欢迎态不渲染）。`@select="useQuickPrompt"`、`@manage="openPersonaSettings"`（跳 `/settings?section=prompts`）。数据 = 项目业务类型提示词 + 全局提示词；临时提示词仅在会话态；溢出折叠进「更多」。
3. **输入卡** `div.welcome-composer`（`:1066`）：
   - `SlashCommandMenu`（`:1067`）：`v-if="slashVisible"`，props `commands=slashMatches`、`active-index=slashIndex`、`total=slashMatchCount`、`sub=slashSub`、`id`、`aria-label=t('omp.welcomePlaceholder')`。
   - `FileMentionMenu`（`:1080`）：`v-if="welcomeFileMentionActive"`（slash 优先时让位），`hits=welcomeFileMatches`、`active-index=welcomeFileIndex`。
   - **工作区 chip 行** `.welcome-project-row`（`:1090`）：
     a. `ProjectMenu placement="top-start"`（`:1094`）：默认插槽 `.workspace-chip`（远程品牌图标或 `FolderOpened` + `currentProjectName` + `ChevronDown`）；`@select=switchProject`、`@create=onCreateProject`、`@create-remote=onCreateRemoteProject`；`:can-create-remote=canCreateRemoteProject`（`isTauriRuntime() || previewMode`）。
     b. 远程历史会话 chip（`:1108`，`v-if="currentProjectRemote"`）：`omp.remoteDev.historySessions`，`@click="openRemoteSessions"`（按 `hermesMode` 走 Hermes 或远端 omp 会话列表弹窗）。
     c. `GitBranchPicker`（`:1126`，`v-if="!currentProjectRemote"`）：`v-model=newSessionBranch`、`:workspace=currentProjectPath`、`:prompt-text=welcomeDraft`、`@manage=openGitPanelSurface`。
     d. `.welcome-project-flex` 弹性占位。
     e. worktree 开关（`:1137`，`v-if="!currentProjectRemote"`）：`CopyDocument` + `omp.newSessionWorktreeLabel`，tooltip `omp.newSessionWorktreeHint`，点击切换 `newSessionWorktree`；**不持久化**（每次新建回到关闭，注释 `index.vue:1122-1124`）。
     f. 精简开关（`:1144`，`v-if="!currentProjectRemote"`）：`Lightning` + `omp.newSessionLeanLabel`，tooltip `omp.newSessionLeanHint`，绑 `newSessionLean`。
   - **附件列表** `.welcome-attachments`（`:1152`）：`v-if="extras.attachments.value.length"`；每项 `Document` + 文件名 + 删除 `Close`（`extras.removeAttachment(index)`，`aria-label=t('omp.attachmentRemove')`）。
   - **图片列表** `.welcome-attachments`（`:1173`）：`v-if="extras.images.value.length"`；缩略图按钮（点击开 `AppImageViewer`，`omp.messageImageZoom`）+ 删除 `Close`（`extras.removeImage(index)`，`omp.imageRemove`）。
   - `AppImageViewer`（`:1194`）：`v-if="welcomePreviewOpen && welcomePreviewUrls.length"`。
   - **目标 chip 容器** `.welcome-goal`（`:1210`，`v-if="!welcomeRemote"`）：`GoalChip v-model=welcomeGoalOpen :session="null" v-model:draft-goal=welcomeGoal`；无目标时 chip 自身不渲染（`GoalChip.vue` `v-if="goal || draftGoal"`）。
   - **输入框** `ComposerTextarea.welcome-input`（`:1217`）：`v-model=welcomeDraft`、`data-text-drop`、`role=combobox`、`aria-autocomplete=list`、`:aria-expanded="slashVisible || welcomeFileMentionActive"`、`:aria-controls` 按菜单切换、`:aria-activedescendant`、`aria-label`/`placeholder = omp.welcomePlaceholder`、`:autosize="{ minRows: 2, maxRows: 8 }"`（`ComposerTextarea` 默认 2–14，欢迎态显式 2–8）、`:disabled="extras.optimizing.value"`；事件 `@keydown=onWelcomeKeydown`、`@keyup/@input/@click/@select=syncWelcomeCursor`、`@paste=onWelcomePaste`。
   - **听写预览行** `.welcome-dictation-preview`（`:1236`，`v-if="welcomeDictation.active.value"`，`aria-live=polite`）：准备中显示 `preparingText` + 取消按钮（`welcomeDictation.stop()`）；否则 `state.preview || t('omp.dictationListening')`。
   - **底栏** `.welcome-composer-footer`（`:1256`，`:class="{ 'is-collapsed': welcomeCollapsed }"`），顺序：
     1. 附件按钮 `Plus`（`:1260`，`v-if="!welcomeRemote"`，tooltip `omp.attachFiles`，`:disabled=extras.optimizing`，`@click=extras.attach`）。
     2. 语音/听写按钮 `VoiceWave`（`:1265`，`v-if=welcomeDictationAvailable` = `!welcomeRemote && isTauriRuntime()`）：`@click=welcomeDictation.toggle`、`:aria-pressed=active`、准备中 `aria-disabled`、类 `.is-dictating/.is-preparing`、tooltip `dictationStop/dictationStart/preparingText`。
     3. 对话模式 `MyDropdown`（`:1290`，`v-if="!welcomeRemote"`）：触发钮 `.mode-btn` 显示色点（`CHAT_MODE_DOT_COLORS`）+ `CHAT_MODE_META[mode].labelKey` + `ChevronDown`；菜单 `welcomeModeMenuItems` = `CHAT_MODES`（`plan, confirm, edit, full`），`@command=onWelcomeModeCommand` 写 `settings.chatMode`。
     4. 人格 `PersonaChip`（`:1313`，`v-if="!welcomeRemote"`，tooltip `omp.personaSwitchTip`，`:on-manage=openPersonaSettings`）。
     5. 次要组 `span.welcome-secondary`（`:1318`，`v-if="!welcomeCollapsed && !welcomeRemote"`）：
        - 优化提示词 `MagicStick`（`:1331`）：`:disabled="!welcomeDraft.trim() || creating || extras.optimizing || welcomeDraft.trimStart().startsWith('/')"`，点击 `optimizeWelcomeDraft`。
        - 还原原文 `RefreshLeft`（`:1342`，`v-if=extras.originalPrompt`）：`restoreWelcomeDraft`。
        - 会话规则/记忆 `Collection`（`:1354`）：`aria-label=omp.sessionRulePanelTitle`，角标 `pendingRuleCount`，点击 `sessionUi.memoriesOpen = true`。
        - 目标 `Aim`（`:1368`）：`:class="{ accent: !!welcomeGoal }"`，点击 `welcomeGoalOpen = true`。
     6. 溢出时 `ComposerMore`（`:1377`，`v-else-if="!welcomeRemote"`）：`welcomeMoreItems`。
     7. `.welcome-flex` 弹性占位。
     8. 参数组 `.welcome-params`（`:1387`，`v-if="!welcomeRemote"`）：
        - `ModelPicker`（`:1388`）：`v-model=welcomeModelValue`、`:models=welcomeModelChoices`、`:label=welcomeModelLabel`、别名/排序 props、`:loading=settings.modelCatalogLoading`、`@manage=openModelSettings`（`/settings?section=model`）。
        - 思考等级 `MySelect`（`:1405`，`v-if="welcomeThinkingOptions.length"`）：`v-model=welcomeThinkingValue`、`:disabled=newSessionLean`、精简时 tooltip `omp.leanThinkingReadonlyHint`。
     9. **发送按钮** `.welcome-send-btn`（`:1421`）：`variant=primary`、`:disabled="!welcomeDraft.trim() || creating || extras.optimizing.value"`、`:loading=creating`、`:aria-label=omp.send`、文案 `omp.send` + `Promotion` 图标、`@click="sendWelcomeMessage()"`。
4. **快捷动作 chips** `.welcome-quick`（`:1435-1441`）：`quickActions`（`use-workbench-composer.ts:330-345`）：
   - 本机：`terminal`（Terminal，`omp.terminal`，`toggleTerminal`）；远程 welcome 时不出现。
   - 恒有：`agents`（Ai，`omp.agentAdmin` → `/settings?section=subagents`）、`usage`（DataLine，`omp.usageTitle` → `requestUsageRefresh()` 后 `/settings?section=usage`）、`search`（Search，`omp.historyTask` → `router.push({ query:{...route.query,palette:'1'} })`）。
5. **会话记忆面板** `SessionMemoriesPanel`（`:1443`，`v-if="!welcomeRemote"`）：`v-model=sessionUi.memoriesOpen`、`:session-id=PENDING_SESSION_ID`、`:project-path=settings.activeWorkspace`、`:restartable=false`。
6. **预览横幅**（`:1451`，`v-if=previewMode`）：`omp.previewBanner`。
7. **欢迎态副窗**（`:1455-1478`）：`welcomeSideTab` 时渲染 `side-resizer` + `TaskSidePanel project-only :workspace=currentProjectPath :remote-scope=welcomeRemoteScope`（文件 / Git 两 tab）。
8. **拖入遮罩** `.drop-overlay`（`:1496`，`v-if="dragOver"`，`aria-hidden=true`）：`Plus` + `omp.dropToAttach`。
9. 其它全局弹层：`RemoteProjectDialog`、远程/Hermes 会话选择 `MyDialog`、`SessionStatsDialog`（`!currentProjectRemote`）、`AbnormalSessionsDialog`、业务类型选择弹窗（含 `ExpertTeamPicker` 仅 `reason==='new'`）、`TerminalDock v-show=terminalDockVisible`。

## 2. 输入卡逐项行为

| 交互点 | 触发 | 处理 | 命令 / RPC | 状态/路由结果 | 持久化键 |
| --- | --- | --- | --- | --- | --- |
| 项目选择器 | 点 `.workspace-chip` / `.project-picker` | `ProjectMenu @select=switchProject`（`use-workbench-projects.ts:300-320`） | 远程 `remote:host:dir` → `router.push('/workbench', {task:'new', remoteHostId, cwd, backend, t})`；本机 `settings.setActiveWorkspace(target)` 后 `router.push({task:'new', cwd:target, t})` | 清旧会话回欢迎态；草稿按新项目重读 | `settings.activeWorkspace`（`ompdesktop-settings`）；草稿 `omp.welcome-draft:<cwd>` / `omp.welcome-draft:remote:<host>:<backend>:<cwd>` |
| 新建项目 | `ProjectMenu @create` | `onCreateProject → createProject()`（`use-workbench-projects.ts:270-300`） | `pickFolder(t('omp.pickProjectFolder'))` | `projectsStore.ensureMeta`、归档则 `restoreProjectIfArchived` toast、无 `typeChosen` 弹业务类型（`askProjectType(picked,'new')`），再 `switchProject(picked)` | projects store；业务类型弹窗含专家团选择 |
| 新建远程项目 | `ProjectMenu @create-remote`（仅 `canCreateRemoteProject`） | `onCreateRemoteProject` → `RemoteProjectDialog` | `listRemoteHosts()`、`resolveRemotePath(hostId, path)`、`projectsStore.addRemoteProject(...)` | `@saved` → `onRemoteProjectSaved` 合并旧远程会话后 `switchProject(key)` | projects store（远程键 `remote:<host>:<dir>`） |
| 分支 | `GitBranchPicker v-model=newSessionBranch` | `session-branch.ts` / `use-workbench-files.ts` 新会话分支态 | 发送时 `prepareSessionWorktree`：显式分支或 worktree 走 `gitWorktreeCreate(workspace, options)`（`use-workbench-welcome.ts:145-174`） | `rememberWorktreeOwner`、toast `worktreeCreated`；显式分支失败中止并返回 null，非显式仅 warning 回落原位 | 不持久化 |
| worktree 开关 | 点击 `.worktree-switch` | `newSessionWorktree = !newSessionWorktree` | 同上 | 同上 | 不持久化 |
| 精简开关 | 点击 `.worktree-switch` | `newSessionLean = !newSessionLean` | 建会话 `createSession({lean:true})`（`use-workbench-sessions.ts:441-` `resolveLeanSessionArgs`） | `leanForNew` 仅本机有效；建完复位；离开 `/workbench` 复位（`use-workbench-welcome.ts:395-405`） | 不持久化；精简会话标记落 `useOmpSessionFlagsStore` |
| 附件 | `Plus` / 粘贴 / 拖入 | `extras.attach()` / `extras.handlePaste(event)` / `addDroppedPathsSplit` | `pickFiles(title)`、`clipboardFilePaths()`、`readImageFile(path)`；远程项目 toast `omp.remoteDev.attachmentsLocalOnly` | 非图进 `attachments`（路径去重），图进 `images`（长边 1600、JPEG q0.9、GIF 原样） | 内存（不随欢迎草稿持久化；发送后 `resetAfterSend`） |
| 粘贴图片 | textarea `@paste=onWelcomePaste` | `if welcomeRemote return; extras.handlePaste(event)`（`index.vue:149-153`） | 见上 | 剪贴板带 `text/plain` 不接管；图片/非图文件收下；toast `imageAttached` / `attachmentsAdded` | — |
| 拖入文件 | Tauri `onDragDropEvent` / 浏览器 `dragover/drop` | `useWorkbenchDrop`（`use-workbench-drop.ts:15-60`） | 同上；`composerRef` 有值走 ComposerBar，否则 `extras`；浏览器分支只收 image | 遮罩 `dropOverlay`；远程 toast `attachmentsLocalOnly` | — |
| 文件树/预览拖入 | `omp:insert-draft` 自定义事件 | `onWelcomeDraftInsert`（`index.vue:641-660`） | `buildDropText(payload)`、`insertDraftText`（`use-text-drag.ts`） | `rawText` 追加空行；路径/划选按光标插入 `@路径 ` 或行区间引用；回写光标并聚焦 | 走草稿持久化 |
| GoalChip | 点 chip / 底栏 `Aim` | `welcomeGoalOpen=true` → `GoalChip` 草稿模式提交 | 无 RPC（无会话）；写 `draftGoal` toast `omp.goalDraftSaved`；清除 toast `omp.goalDraftCleared` | 建会话后 `applyGoalDraft` 调 `session.goal('create', {objective, tokenBudget})`（`use-workbench-welcome.ts:125-134`），失败 toast `omp.goalCreateFailed` | `omp.welcome-goal:<cwd>`（JSON `{objective,tokenBudget?}`），远程加 `remote:<host>:<backend>:` |
| textarea 输入 | `@input/@keyup/@click/@select` | `syncWelcomeCursor` 记录 `selectionStart` | — | 驱动 slash / @ 补全锚点 | 草稿变更 watch 写 `saveWelcomeDraft`（`use-workbench-composer.ts:170-200`） |
| IME / 按键 | `keydown` | `onWelcomeKeydown`（`use-workbench-welcome.ts:136-143`） | — | `isImeKeyEvent` 直接返回；`handleSlashKeydown` → `handleWelcomeFileKeydown` → 仅裸 Enter（无 Shift/Ctrl/Meta/Alt）`preventDefault()` 并 `sendWelcomeMessage()` | — |
| 附件/语音/模式/人格 | 底栏按钮 | 见 §1.2 第 3 条 | 见上表 | 见上 | — |
| 优化提示词 | 点 `MagicStick` | `optimizeWelcomeDraft`（`use-workbench-composer.ts:315-320`） | `optimizePrompt`（`@/services/omp/prompt-optimizer`） | `extras.originalPrompt` 存原文，可 `RefreshLeft` 还原；`/` 开头禁用 | 内存 |
| 记忆角标 | 点 `Collection` | `sessionUi.memoriesOpen = true` | `SessionMemoriesPanel` 读写会话规则（`PENDING_SESSION_ID`） | 建会话时随首条消息绑到新会话 | 规则存储（具体键待核实） |
| 模型 | `ModelPicker` 选模型 | `welcomeModelValue` setter | 无 RPC；`update:modelValue` 写 `settings.defaultModel`，并 `setActiveSelector('')` | `watch(welcomeSelectedModel)` 非精简时写 `settings.defaultThinking`（模型档案优先，其次最高 effort，用户改过则不动） | `ompdesktop-settings` `defaultModel/defaultThinking/activeSelector/modelChoiceStats` |
| 思考等级 | `MySelect` | `welcomeThinkingValue` setter | — | 精简只读归一 medium，不写全局；非精简写 `settings.defaultThinking` | `ompdesktop-settings` |
| 发送 | 按钮点击 / 裸 Enter | `sendWelcomeMessage()` | `sendWelcomeMessage`（`use-workbench-welcome.ts:195-394`） | 见 §4 | 见 §4 |
| 语音 | 点 `VoiceWave` | `welcomeDictation.toggle()`（`use-welcome-dictation.ts:28-140`） | 懒起临时 `OmpSession('welcome-dict-…')`，`start({cwd, thinking:'minimal', cliFlags:['--no-session','--no-title']})`；听写走 `useDictation` | 识别文本 `insertDictationText` 插光标；空闲 60s 回收（`IDLE_DISPOSE_MS=60000`）；进入会话/切远程/卸载立即 `dispose()`（`index.vue:581-589`） | 不落盘 |

## 3. 弹层与菜单

- **ModelPicker**（`ModelPicker.vue`）：`MyPopover` + `MyCascadeMenu`；顶部搜索（id/名称/provider/展示名）；常用模型前 3（`settings.modelChoiceStats`，当前模型兜底）；按 provider 分组（`providerOrder`、`modelOrder`）；能力标签 `modelCaps`（image/video/audio/file，纯文本不挂）；底部「管理模型」→ `emit('manage')` → `openModelSettings`；空且 loading 显示「正在加载模型…」。
- **PersonaChip**（`PersonaChip.vue:60-120`）：`MyPopover` 宽 300；搜索 `omp.personaSearch`；列表 = `listPersonas()` 过滤 `enabled`，按名称/正文过滤；点选 `selectDraftPersona(item.id)`，`source==='market'` 徽标 `omp.personaSourceMarket`；空态 `personaEmptyHint/personaNoMatch`；底部「清除」（`personaClear`）与「管理」（→ `openPersonaSettings`）。状态写 `draftPersona`（不落盘；会话启动 `resolveSessionPersona` 消费并清空）。
- **GoalChip**（`GoalChip.vue:100-300`）：欢迎态 `draftMode = !session`；提交只写 `draftGoal`；清除 `clearDraftGoal`；会话态 `goal('create'|'pause'|'resume'|'drop')`。
- **ExpertTeamPicker**：`listSavedWorkflows(projectPath)` → `teamsFromWorkflows`，按团多选，emit 成员白名单 `string[] | undefined`；失败退回 `listSavedWorkflows()`；`orphanCount` 提示；仅新建项目业务类型弹窗出现（`index.vue:1515-1520`）。
- **SlashCommandMenu**（`SlashCommandMenu.vue:136-210`）：一级按来源分组（内置→技能→MCP 提示词→扩展→自定义→项目文件）；条目 `/name + hint`、description、有子命令徽标、aliases；二级面板显示父子命令简介 + 子命令与中文用法；底部「匹配 n 项」+ `slashKeys`；向上弹出，`max-height = min(320, max(120, 输入区上沿 − 天花板 − 4))`。
  - 欢迎态命令来源（`use-workbench-composer.ts:115-122`）：`welcomeRemote` 时为空；否则取任一 openTask 会话的 `state.commands`，否则 `fallbackSlashCommands()` = `BUILTIN_SLASH_COMMANDS` + `skillCommands`（`listCapabilities` 拉取，按 cwd 幂等）。
  - 内置命令清单（`src/config/ompCommands.ts:52-103`，按序）：`model(models)`、`switch`、`fast <on|off|status>`、`session <info|delete|pin>`、`usage`、`context`、`compact [...]`、`shake [...]`、`handoff [...]`、`fresh`、`retry`、`todo`、`tools`、`agents`、`memory <view|stats|clear>`、`mcp <subcommand>`、`plugins(plugin)`、`marketplace`、`reload(refresh) <keep|tree>`、`wrapped [year]`、`skillful`、`extended-context`、`advisor`、`prewalk`、`computer`、`browser`、`security`、`jobs`、`stats`、`trace`、`changelog`、`rename [title]`、`pin`、`move <dir>`、`wt(worktree)`、`dirs`、`add-dir <dir>`、`remove-dir <dir>`、`ssh`、`export`、`dump`、`share`、`force`、`purge`、`autoresearch`、`review [...]`、`annotate <file>`、`init`。
  - 接受后只回填 `/<name> ` 到草稿，不直接执行；随首条消息原样发往 omp（`buildMessage` 对 `/` 开头不加模式前缀）。
- **FileMentionMenu**（`FileMentionMenu.vue:94-130`）：标题 `omp.fileMentionTitle`；条目 `hit.path` + 目录 `/`；底部 `omp.fileMentionFooter{n}`；`@` token 正则 `(^|\s)@[ \t]?([^\s@]*)$`；空查询列根层（`listProjectDir` / `listRemoteDirs`），非空 150ms 防抖 `searchProjectFiles(cwd, query, scopeAtStart)`，上限 50；接受回填 `@<path> `。
- **ComposerMore**（`ComposerMore.vue:30-80`）：`MyPopover` 宽 240，`placement=top-end`；条目类型 `action` / `switch` / `segment`。欢迎态 `welcomeMoreItems` 顺序：`optimize`（label 随 `originalPrompt` 变 restore/optimize，disabled 规则同上）、`max-cost`（`omp.maxCostTitle`，badge 无限/`$x`）、`memories`（`omp.sessionRulePanelTitle`，badge `pendingRuleCount`）、`goal`（`omp.goalTitle`，badge `1` 有预选时）。`onWelcomeMoreAction`：`max-cost` → `changeWelcomeMaxCost`（`promptDialog` 填值，仅本次停留有效，不持久化）。
- **ProjectMenu**（`ProjectMenu.vue:58-130`）：`MyPopover`；搜索框 `omp.remoteDev.projectSearchPlaceholder`（匹配名/路径/主机名/目录）；动作「新建项目」`omp.newProject`、「新建远程项目」`omp.remoteDev.newProject`（`v-if=canCreateRemote`）；分组「本机项目」`groupLocal` /「远程项目」`groupRemote`（有搜索词时隐藏分组头）；本机项 `ProjectTypeBadge + name + Check`，远程项品牌图标 + name + `hostName · detail` + Check；无命中 `projectSearchEmpty`；选择 emit `select(path)` 并关闭；`Esc` 关闭。数据 = `projectOptions`（当前项目→有会话项目→最近工作区→登记项目，去重/跳归档/跳 worktree；远程项路径为 `remote:` 键，`use-workbench-projects.ts:240-270`）。
- **RemoteProjectDialog**（`RemoteProjectDialog.vue:100-160`）：打开时重置并 `listRemoteHosts()`，仅 1 台主机自动选中；字段：主机（空且无主机时 warning `noHosts` + 「去添加主机」→ `manageHosts`）、路径（`MyInput` + 浏览 `RemoteDirPicker`）、应用类型 `omp|hermes`（`MyRadioGroup`，提示 `backendOmpHint/backendHermesHint`）、显示名；校验主机必选、路径 `isRemotePathLike`；保存 `resolveRemotePath` → `projectsStore.addRemoteProject` → toast `added/exists` → emit `saved(key)` 关闭。
- **QuickPromptBar**（`QuickPromptBar.vue:1-300`）：欢迎态只出项目/全局/业务类型提示词与行首「提示词管理」按钮，无临时提示词与 `+`；是否显示内置「真机测试」提示词取决于 `manualQaChecklistPresent(cwd)`；chip 悬停 title 为 prompt 或自动排队提示；点击 `emit('select', prompt)`；溢出折叠到行尾「更多」弹层（ResizeObserver）；「管理」→ `/settings?section=prompts`。
- **业务类型选择弹窗**（`index.vue:1509-1526`）：`typeChoice.open` 驱动；标题/提示 `promptTypeNewTitle/NewHint` 或 `promptTypeChooseTitle/ChooseHint`；`MySelect` 业务类型；新建时附 `ExpertTeamPicker`；确认写 `projectsStore.setProjectType`（新建同时 `setProjectExpertAgents`）；关闭/取消不落库（`use-workbench-projects.ts:100-116`）。
- **远程/Hermes 历史会话弹窗**：标题 `omp.remoteDev.ompSessions` / `hermesSessions`；行 title + cwd；点选 `chooseRemoteOmpSession` / `chooseHermesSession` 走 `createSession({resumeId,...})` 后跳 `/workbench?task=<id>&cwd=…`。

## 4. 会话创建与首条消息闭环

`sendWelcomeMessage(queueTexts = [])`（`use-workbench-welcome.ts:195-394`）：

1. 前置：`text = welcomeDraft.trim()`；空 / `creating` / `optimizing` 直接返回；快照 `welcomeDraftAtSend`、`goalDraft`（Hermes 远程跳过）；`creating = true`。
2. `workspace = await ensureWorkspace()`；`pendingSequence = queueTexts`。
   - 远程（`selectedRemoteHostId`）：无 `remoteWorkspace` → toast `omp.remoteDev.chooseDirFirst` 返回；`workspace = remoteWorkspace`。
   - 本机：工作区已归档 → `projectsStore.restoreProjectIfArchived(workspace)` + toast `projectReactivated`；`prepareSessionWorktree(workspace, newSessionBranch, newSessionWorktree)`（显式分支/worktree 走 `gitWorktreeCreate`，忙→toast `worktreeCreateAborted` 直接 return；非显式失败仅 warning 回落）。`workspace = preparedSource.workspace`。
3. `shouldOfferProjectInit(workspace, text)`（`:176-193`）：非 `/` 开头、未在 `localStorage['omp.project-init-declined:<projectHome>'] === '1'`、`listContextFiles(workspace)` 无 `kind==='agents'&&scope==='project'&&exists` 时弹确认；确认后发送前先 `session.prompt('/init','followUp')`（`initBeforePrompt`），取消写 `omp.project-init-declined:<path>`。
4. `taskId = nextTemporaryTaskId()` = `new-<Date.now()>-<seq>`（模块级自增序号，`use-workbench-welcome.ts:32-36`）；`title = text.startsWith('/') ? defaultSessionTitle() : titleFromText(text) || defaultSessionTitle()`。
5. `createSession({taskId, title, workspace, remoteHostId?, lean?:true(本机精简), remoteWorkspace?, hermesGatewayUrl, hermesTunnelId, hermesMode, maxCost: welcomeMaxCost})`（`use-workbench-sessions.ts:441-640`）：`ownTabId = wb-<ts>-<rand>`；`new OmpSession(tabId)` 或 `HermesSession`；`session.chatMode = normalizeChatMode(settings.chatMode)`；`spawnModel` 由 `sessionSpawnModelArgs({defaultModel: settings.resolvedModel, defaultThinking, ...})`；精简用 `resolveLeanSessionArgs`；`openTasks` push 条目并 start。
6. 完成后若精简 `newSessionLean=false`。`enterSession(session, taskId, false)`：若路由仍为发送时 task 则 `router.push('/workbench', {task: tempTaskId, cwd: workspace})` 立刻切会话页；真实 id 由 `adoptSessionFileId` 迁移，兜底 `afterReady` 的 `router.replace({task: sessionId})`。
7. `applyGoalDraft(session, goalDraft)`：`session.goal('create', {objective, tokenBudget})` 不 await（RPC `goal`，`rpc-client.ts:2165`），失败 toast `omp.goalCreateFailed`。
8. 若 `initBeforePrompt`：`session.prompt('/init','followUp')`，失败 toast。
9. `message = extras.buildMessage(text, session)`：非远程且非 `/` 开头时前置模式指令（`modeDirectiveKeysFor(normalizeChatMode(settings.chatMode), settings.smartPlanEnabled && mode!=='plan')`，按签名只发变化首条；edit+关智能且曾发过补 `omp.modeEditDirective`）；附件追加 `attachLabel + - 路径` 列表；图片不进正文。`modeCommit = extras.takeModeDirectiveCommit()`。
10. `images = remoteHostId ? [] : extras.buildImages()`；`firstPrompt = session.prompt(message, 'followUp', images)`（`rpc-client.ts:1377`）。
11. `await sessionReady`（initialLoad：refreshState + loadHistory）→ 兜底 `enterSession(afterReady=true)`。
12. `await firstPrompt` 成功：`consumeWelcomeDraft(preparedSource?.sourceCwd || workspace)` —— 仅当草稿仍等于发送时快照才清空：`welcomeDraft=''`、`saveWelcomeDraft(cwd,'',scope)`、`extras.resetAfterSend()`；若 `welcomeGoal` 仍是发送时快照则置 null 并 `saveWelcomeGoal(cwd,null,scope)`；`modeCommit?.()`；`void autoNameSession(session, taskId, text)`。失败：toast `error.message || omp.sendFailed`，`composerRef?.fillDraft(text,{overwrite:false})`（欢迎态 `composerRef` 为 null，实际不生效，见 §8）。
13. 启动耗时 ≥3000ms 记 `logInfo('session','新会话启动耗时',{…})`；`refreshTasksSoon()`。
14. 外层 catch：若已提前切进会话页且路由仍是临时 task → `router.replace({task: taskAtRoute || 'new'})` 回欢迎态；远程租约过期 `isRemoteLeaseStale` → 确认「接管」`confirmDialog` → 以 `remoteForce:true` 重试 `createSession` + prompt 闭环，失败 `startFailedToast`；其他 `startFailedToast`（含 `omp.startFailedDetail` / 缺 `Host key verification failed` 附 `remoteDev.hostKeyFailedHint`）。finally 清 `pendingSequence=[]`、`creating=false`。

特殊模式/开关在首条消息上的落点：
- **plan/confirm/edit/full**：写 `settings.chatMode`；转发时模式指令拼进首条 `prompt` 正文（`composer-extras.buildMessage`）；omp 侧审批档位由 overlay/解析（`CHAT_MODE_APPROVAL_TIER`，`src/config/ompPrompts.ts`）。
- **智能计划**：`settings.smartPlanEnabled` 默认 `true`，非 plan 档附加 `omp.smartPlanDirective`。
- **精简**：本机 `createSession({lean:true})` + `resolveLeanSessionArgs`；建后复位开关。
- **人格**：`draftPersona` 由 `resolveSessionPersona(sessionId, isNewSession)` 在会话启动时消费并清空（`src/stores/modules/omp-personas.ts:255-265`），绑定 `sessionPersona(sessionId)`。
- **目标**：`applyGoalDraft` 在首条消息前 `goal('create')`。
- **专家团**：属于项目绑定（新建项目弹窗 `setProjectExpertAgents`），运行时按白名单反算 `task.disabledAgents`，不是欢迎态输入卡开关。
- **排队/多段**：`useQuickPrompt` 用 `parsePromptSequence(prompt)`：`autoSend` 时 `welcomeDraft=segments[0]` 并 `sendWelcomeMessage(segments.slice(1))` → `pendingSequence` 传给新会话 `ComposerBar` 入队；非 autoSend 只回填草稿并清 `originalPrompt`。
- **流程运行**（`use-workbench-welcome.ts:405-420`）：`?task=new&flow=1` 时 `flowLibraryStore.consumeRun()`，写 cwd/draft，`mode==='send'` 自动发送。

## 5. 数据来源与持久化

- **Pinia store**：`useOmpSettingsStore`（localStorage 键 `ompdesktop-settings`，`src/stores/modules/omp-settings.ts:606`；字段 `activeWorkspace`、`recentWorkspaces`≤8、`defaultModel`、`defaultThinking` 默认 `medium`、`chatMode` 默认 `edit`、`smartPlanEnabled`、`promptHistoryLimit` 默认 50、`modelChoiceStats`≤20、`modelCatalog/modelCatalogAt/modelCatalogWorkspace`、`providers/providerAliasMap/providerOrder/declaredModelOrder/disabledProviders`、`resolvedModel`、`activeSelector`）；`useOmpTasksStore`；`useOmpProjectsStore`；`useOmpPromptsStore`；`useOmpTerminalStore`；`useOmpFlowLibraryStore`；`useOmpSessionFlagsStore`；`useOmpAutoswitchStore`。
- **模块状态**：`draftPersona`（`omp-personas`）、`skillCommands`（按 cwd 幂等加载）、`composerSnapshots`（Map，最多 20）、`histories/cursors/stash`（仅 ComposerBar）、`temporaryTaskSeq`。
- **localStorage 键**（`components/welcome-draft.ts:15-25`）：`omp.welcome-draft:<cwd>` / `omp.welcome-draft:remote:<hostId>:<backend>:<cwd>`；`omp.welcome-goal:<cwd>`（同构，JSON）；`omp.project-init-declined:<projectHome>`；`ompdesktop-settings`。
- **事件监听**：`window` `omp:insert-draft`（`index.vue:661-662`）；Tauri `getCurrentWebview().onDragDropEvent`（`use-workbench-drop.ts:48-70`）；`ResizeObserver`（`QuickPromptBar`、`SlashCommandMenu`、`FileMentionMenu`、`useCollapsibleRow`）。
- **路由 query 驱动**：`task=new`、`cwd`（切 activeWorkspace，归档恢复）、`remoteHostId`/`backend`（远程欢迎态）、`flow`、`palette=1`、`t`（强制重开）。

## 6. 快捷键

| 组合 | 作用 | 条件 | 出处 |
| --- | --- | --- | --- |
| `Enter`（无 Shift/Ctrl/Meta/Alt） | 发送首条消息 | 欢迎态 textarea 聚焦、非 IME、slash/@ 菜单未消费 | `use-workbench-welcome.ts:136-143` |
| `Shift+Enter` | 换行（不发送） | 同上 | 同上（显式排除 shiftKey） |
| `Ctrl+Enter` / `Meta+Enter` / `Alt+Enter` | 欢迎态不发送（落在 textarea 默认行为，可能换行） | 同上 | 同上 |
| `↑` / `↓` | slash 或 @ 菜单移动；菜单不可见时无欢迎态历史召回 | 菜单 visible | `use-slash-commands.ts`、`use-file-mentions.ts` |
| `Tab` / `Enter` | 接受当前补全项；Enter 被菜单消费时不发送 | 菜单 visible | 同上 |
| `Esc` | 关闭补全菜单（记 `dismissedAt`，草稿再变重新唤起） | 菜单 visible | 同上 |
| `Ctrl+N`（可改键 `newSession`，`mod+n`，默认不允许输入框内） | 跳 `/workbench?task=new&t=…` 新会话 | 全局（壳层） | `src/config/shortcuts.ts:47-61`、`src/layouts/index.vue:260-270` |
| `Ctrl+K`（可改键 `search`） | 打开全局命令面板 `SearchPalette` | 全局 | 同上 |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | 字号放大/缩小/重置 | 全局 | `src/config/shortcuts.ts` |
| 侧栏 resizer `ArrowLeft/Right`、`Home/End` | 调侧栏宽度 | 欢迎态仍有效 | `src/layouts/index.vue:230-250` |
| 欢迎态副窗 resizer 同上 | 调主/副窗占比 | `welcomeSideTab` 存在 | `index.vue:1455-1465` |
| 中文输入法「、」行首 | 自动纠正为 `/` 唤起补全（不移动光标） | 非 composing，且是新增单字符 | `use-slash-commands.ts` |

## 7. 验收清单

1. 侧栏点「新建会话」或 `Ctrl+N` → 路由 `/workbench?task=new&t=…`，呈现欢迎态（问候语 → 快捷提示词 → 输入卡 → 快捷 chips → 记忆面板）。
2. 问候语随本地时间四段切换（夜/早/午/晚，`omp.greeting*`）。
3. 本机欢迎态快捷提示条出现；选中远程项目后该条与附件/模式/人格/模型/参数/记忆/目标入口全部隐藏。
4. 项目菜单顶部固定「新建项目」「新建远程项目」（后者仅桌面/预览）；分组「本机项目/远程项目」；搜索与选中高亮正确；选择后 chip 与草稿切换。
5. 新建本机项目：选目录后无 `typeChosen` 时弹业务类型弹窗（含专家团多选），确认后写入类型并切到该项目。
6. 分支选择器、worktree、精简三个控件仅在非远程项目出现；worktree/精简点击即切换，不持久化。
7. 输入 `@` 弹文件菜单（空查询列根层、目录带 `/`），`Tab/Enter` 回填 `@path `；slash 打开时 @ 菜单让位。
8. 输入 `/` 弹斜杠菜单（内置 + 技能分组，底部计数）；`Esc` 关闭；`↑↓` 移动；`Tab/Enter` 补全 `/name `，不直接发送。
9. textarea 输入后直接 Enter → 按钮进入 loading，立即切到会话页（临时 `new-<ts>-<seq>` 路由），随后路由替换为真实会话 id。
10. `Shift+Enter` 只换行；IME 组合中 Enter 不发送。
11. 粘贴图片/文件：图片缩略图（可放大/删除），附件路径 chip；带文本的粘贴不接管；远程项目给 `attachmentsLocalOnly` toast。
12. 拖入本机图片/文件：遮罩出现，放下进入图片或附件通道并 toast 数量；文件树/预览拖入 textarea 插入 `@路径` 或引用块。
13. 底栏顺序：附件 → 语音（仅本机桌面）→ 模式 → 人格 → [优化/还原/记忆/目标 或 更多] → 弹性空白 → 模型+思考 → 发送；窄宽度时次要组整组收进「更多」。
14. 模式下拉四档（计划/变更前确认/自动编辑/完全访问）写 `settings.chatMode`；首条消息正文前置对应模式指令（edit+智能关不前置）。
15. 人格 chip 选人 → 会话创建后经 `resolveSessionPersona` 生效并清空预选；清除可见；「管理」跳设置 prompts 分区。
16. 目标：填 objective/预算提交 → chip 显示草稿待处理；首条消息后登记 `goal('create')` 并清空草稿键；预算非法即时报错。
17. 模型选择写 `settings.defaultModel`，思考等级写 `settings.defaultThinking`；精简开启时思考下拉禁用并显示固定提示。
18. 草稿持久化：输入后切项目再切回各自草稿独立；刷新后草稿仍在；发送成功后当前草稿键清空。
19. 归档项目里新建会话 → toast「项目已重新启用」，会话正常创建；工作区无 AGENTS.md 时首条消息前弹「初始化项目」确认，取消后再次不弹。
20. 远程项目未选目录发送 → toast `remoteDev.chooseDirFirst`；远程租约过期 → 弹「接管」确认，确认后强制重建并发送。
21. 首条消息失败：回欢迎态（临时路由残留时）、toast 错误、输入内容保留（见 §8 风险）。
22. 流程库 `?task=new&flow=1`：`send` 模式自动填草稿并发送；否则仅回填。

## 8. 风险与待核实

1. 首条消息失败时的草稿回填：catch 里 `composerRef.value?.fillDraft(text, {overwrite:false})` 在欢迎态为 null；`consumeWelcomeDraft` 只在成功后清空，因此草稿仍保留在 `welcomeDraft`。复刻时须保证失败后草稿可见且可再次发送。
2. 欢迎态人格消费点已核实为 `resolveSessionPersona`（`src/stores/modules/omp-personas.ts:255-265`）；`OmpSession.start` / `createSession` 下半段（`use-workbench-sessions.ts:644-1100`）启动参数与握手细节本次未逐行读完。
3. 会话规则/护栏（`PENDING_SESSION_ID`）的 localStorage 键与首个会话创建时的迁移时机待核实。
4. `ExpertTeamPicker` 只在新建项目业务类型弹窗；欢迎态无单独专家团选择入口。
5. `useQuickPrompt` 自动发送依赖 `parsePromptSequence`（`src/utils/prompt-sequence.ts`），分段规则本次未读细节。
6. `useWorkbenchComposer` 草稿持久化 watch 在「切项目 + 输入」同 tick 时存在竞态窗口，无自动化测试覆盖记录。

## 9. 与 18 号基线的差异与补充

- 18 号 §3.2 的欢迎态输入卡顺序与当前源码一致；本文补充各出现条件：GoalChip 容器仅非远程且无预选目标时芯片自身不渲染；远程历史 chip 仅 `currentProjectRemote`；分支/worktree/精简仅非远程；语音按钮条件为 `!welcomeRemote && isTauriRuntime()`；模型+思考外包 `.welcome-params` 且仅非远程；发送按钮禁用条件为「空草稿 / creating / optimizing」。
- 18 号 §3.1 的顶排未提及欢迎态可新建远程项目（仅桌面/预览）、欢迎态副窗 `TaskSidePanel project-only` 可用、`LiveSessionsPanel` 在欢迎态同样渲染。
- 18 号 §2.2 的 `Ctrl+N` 在输入框聚焦时不生效（`allowInEditable` 缺省 false）。
- 18 号 §5 欢迎态输入卡验收可按本文 §7 细化。
