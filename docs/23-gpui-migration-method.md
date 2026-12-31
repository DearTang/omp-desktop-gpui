# 23 · Tauri → GPUI 复刻工作法（冻结基线 · 功能台账 · 影子验收）

> 本文定义「完整复刻 Tauri 功能到 GPUI」的整理与验收流程，所有后续切片按此执行。
> 状态：v1（2026-12-24）。
> 相关：[18 主页/侧栏行为基线](./18-home-behavior-baseline.md)、[19 GPUI 对齐差异台账](./19-gpui-home-parity.md)、
> [20 功能台账](./20-gpui-feature-inventory.md)、[21 新建会话基线](./21-gpui-new-session-baseline.md)、
> [22 会话界面基线](./22-gpui-session-baseline.md)、[25 应用控制接口契约](./25-app-control-contract.md)。

## 1. 结论与根因

**能复刻。** 缺的不是源码或运行态，而是「穷尽、可机器校验、可逐条验收」的迁移基线。

之前反复复刻仍出现界面错误 / 功能缺失，根因有五条，各自对应本文的一件产物：

| # | 根因 | 表现 | 对应产物 |
| --- | --- | --- | --- |
| 1 | 基线只覆盖了主页 | 新建会话、侧栏大量交互、会话界面靠临场发挥 | 主题行为基线（18 / 21 / 22） |
| 2 | 只抄界面元素，没抄行为闭环 | 按钮画出来了，点击后不调命令、不落盘、不回填状态 | 基线里的「动作 → 命令/RPC → 结果/持久化」列 |
| 3 | 两套 UI 栈能力不等价 | MyUI / WebView 的组件与事件在 GPUI 没有对等物 | 降级登记清单（§6）+ 组件替换表 |
| 4 | 后端没整体搬 | Tauri 333 条注册命令，GPUI / omp-core 只覆盖一部分 | 台账 §4 命令对照 + `--check` |
| 5 | 验证只证明「画出来」 | 单测 + 截图通过，没人比对操作后的命令序列与磁盘状态 | 影子验收（`scripts/gpui-shadow-verify.mjs`） |
| 6 | 没有冻结基线与同步校验 | Tauri 仍在改动，GPUI 复刻的是旧行为 | `--check` 门禁 + 基线同步流程（§3） |

## 2. 三件产物

### 2.1 功能台账（穷尽性）

| 产物 | 性质 | 说明 |
| --- | --- | --- |
| `docs/gpui-inventory.json` | 自动生成 | 八主题文件集：模板交互点（行号 / 标签 / 事件 / 处理函数 / 文案 / i18n 键）、v-model 绑定、函数、组件、import 图、直接命令、可达命令、文案键；以及 `src-tauri/src/lib.rs` 注册命令与前端引用对照 |
| `docs/20-gpui-feature-inventory.md` | 自动生成 | 台账的阅读版：概览、八主题文件矩阵、全部交互点与 v-model 折叠清单、命令按模块汇总、未引用/未注册命令 |
| `docs/gpui-feature-status.json` | 人工维护 | 每个主题文件的 GPUI 落点、状态（`migrated` / `partial` / `todo` / `degraded` / `not-applicable`）、说明；主题文件缺登记时 `--check` 失败 |

命令：

```bash
node scripts/gen-gpui-feature-inventory.mjs                    # 重新生成 JSON + MD
node scripts/gen-gpui-feature-inventory.mjs --check            # 校验：产物与源码同步 + 覆盖登记完整
node scripts/gen-gpui-feature-inventory.mjs --file <文件路径>  # 看单文件交互点/命令明细
node scripts/gen-gpui-feature-inventory.mjs --init-status      # 给新增主题文件补 todo 登记
node scripts/gen-gpui-feature-inventory.mjs --tauri-root <目录> # 指定 Tauri 源码目录（默认 reference/tauri-4f710ca）
```

当前基线数字（2026-12-24）：Tauri 生产源码 466（功能主题 411：Vue 169 / TS 242；非功能支撑排除 55；未归入主题 0）、
模板交互点 1434、模板 v-model 绑定 451、i18n 键 3683、
Tauri 注册命令 333、前端可达命令 321、注册但前端未引用 12、前端引用但未注册 0。

口径：
- 主题共 8 个：主页、新建会话、侧栏、会话、设置中心、独立窗口（悬浮球/悬浮面板/桌面活动；桌宠已废弃）、业务服务与配置（`services/`、`config/`、`stores/`、`composables/`）、壳层与移动端（`App.vue`/`main.ts`、全局弹窗、layouts 未入四主题的壳层、mobile）；
- 非功能支撑（`src/utils`、`types`、`api`、`styles`、`icons`、`languages`、`directives`、`routers`、`components/{ECharts,MyUI,KLine}`、`grid-utils.ts`）不进主题，`--check` 要求「未归入主题的功能文件」为 0；
- 「交互点」只统计 `@xxx` / `v-on:` 事件绑定；`v-model` 单独统计（`extractVModels`，含 `:prop` / `.modifier`），不混入交互点；
- 「直接命令」= 文件内 `invokeCommand(...)` + 本文件调用的 `@/api/omp/commands` 导出函数所触发的命令；
- 「可达命令」= 沿本地 import 图闭包（含子组件、composable 间接依赖），是**能力面**不是运行时精确序列；
- 台账只证明「被看见」；行为语义以主题基线为准。

### 2.2 主题行为基线（语义与验收）

| 文档 | 范围 | 状态 |
| --- | --- | --- |
| `docs/18-home-behavior-baseline.md` | 生产壳层、侧栏、主工作区框架（项目栏 / 欢迎态 / 会话态）、§7 侧栏能力清单 | v2（2026-12-24 复核） |
| `docs/21-gpui-new-session-baseline.md` | 欢迎态：问候 / 快捷提示条 / 输入卡 / 快捷 chips / 记忆面板；输入卡全部控件；弹层菜单；会话创建与首条消息闭环；快捷动作；快捷键；验收清单 | v1（2026-12-24） |
| `docs/22-gpui-session-baseline.md` | 会话态：布局、消息流条目与行内操作、输入栏与队列、右侧栏与各面板、HUD / 信息栏、审批 / 提问 / 计划 / 扩展 UI、快捷键、验收清单 | v1（2026-12-24） |
| `docs/16-settings-redesign.md` + `docs/19-gpui-home-parity.md` | 设置中心 6 域 35 子页、GPUI 差异台账 | 后续按主题补基线 |

每条基线统一使用字段：**元素构成 / 顺序 / 出现条件 / 动作（处理函数） / 命令或 RPC / 结果与持久化键 / 快捷键 / 验收项**。
不要求像素级一致：px、字号、圆角、动效、DOM 结构、组件内部实现允许取 GPUI kit 的自然值（见 18 §1）。

### 2.3 影子验收（可执行比对）

脚本：`scripts/gpui-shadow-verify.mjs`（测试：`scripts/gpui-shadow-verify.test.mjs`）。

```bash
# 1. 建隔离沙箱：独立 HOME/USERPROFILE/APPDATA/LOCALAPPDATA/XDG_* + workspace + traces + shots
node scripts/gpui-shadow-verify.mjs fixture --label new-session-send --seed <种子项目目录> --out <沙箱目录>
#    打印 manifest：沙箱路径、建议环境变量（启动被测应用时整体注入）

# 2. 录两侧轨迹到 traces/*.json（格式见下），并给沙箱磁盘拍快照
node scripts/gpui-shadow-verify.mjs snapshot --root <沙箱>/workspace --out <沙箱>/traces/tauri.disk.json

# 3. 比对：commands / rpc / steps / ui.controls / ui.screenshots / persistence / disk
node scripts/gpui-shadow-verify.mjs compare --expected <基线 trace> --actual <实测 trace> [--report <报告.json>] [--strict-disk]
```

trace 约定（`schemaVersion: 1`）：

```json
{
  "schemaVersion": 1,
  "side": "tauri",
  "theme": "new-session",
  "scenario": "welcome-send-first-message",
  "sandbox": "<沙箱路径，用于归一化>",
  "steps": [{ "id": "1", "action": "click", "target": "composer.send" }],
  "commands": ["project_list", ["agent_start", "session_list"]],
  "rpc": [{ "method": "session/new", "params": { "cwd": "<SANDBOX>/workspace" } }],
  "ui": {
    "controls": [{ "id": "composer.send", "label": "发送", "visible": true, "enabled": true }],
    "screenshots": ["shots/01-welcome.png"]
  },
  "persistence": { "localStorage": { "omp.theme": "dark" } },
  "disk": { "README.md": "sha256..." }
}
```

比对规则（`compareTraces`）：
- 归一化：沙箱路径 → `<SANDBOX>`、HOME → `<HOME>`；UUID / 长随机 ID 按首次出现 → `$ID1…`；`tabId/sessionId/timestamp…` → `<VOLATILE>`；
- `commands`：有序列表，数组元素表示「同组内任意顺序」（例如 `["agent_start","session_list"]`）；期望侧是实际侧的前缀时通过（允许尾部追加）；
- `rpc`：逐项比对 method 与归一化后的 params；
- `steps`：逐项比对 `id + action + target`；
- `ui.controls`：按 `id` 对齐，期望列出的控件必须存在且 `label/visible/enabled` 一致，实际允许多出；
- `ui.screenshots`：期望张数必须不少于基线张数（只验存在性，不做像素比对）；
- `persistence`：期望列出的键值必须一致，实际允许多出；
- `disk`：期望列出的文件必须存在且 sha256 一致；`--strict-disk` 时拒绝多余文件。

**现状与边界（如实说明）**：夹具、快照、归一化、比对已实现并有测试；**两侧 trace 的采集驱动**尚未自动化——
Tauri 侧需要 WebView2 CDP（`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=…`）或开发者工具日志转 trace，
GPUI 侧需要测试钩子 / 控制桥转 trace。在驱动落地前，每个切片至少手写该切片的 expected trace（从基线抄 commands / 控件 / 持久化键），
实跑后把实际命令日志与磁盘快照转成 actual trace 再跑 `compare`；禁止只贴截图就算通过。

## 3. 基线冻结与同步

- 冻结基准：旧仓 `../ompDesktop` 提交 `4f710ca`（`gpui-new` 分支，2026-12-24），已导出快照到本仓 `reference/tauri-4f710ca/`（`src/` + `src-tauri/src/lib.rs`）；台账与 18/21/22 均从该工作树抽取。默认读快照，`--tauri-root` 或 `OMP_TAURI_ROOT` 可改指其他 Tauri 源码目录。
- Tauri 侧任何新增/修改交互后：
  1. `node scripts/gen-gpui-feature-inventory.mjs` 重新生成台账；
  2. 对照 `docs/20` 的新增交互点，更新对应主题基线（18 / 21 / 22）；
  3. 更新 `docs/gpui-feature-status.json` 受影响文件的状态与说明；
  4. `node scripts/gen-gpui-feature-inventory.mjs --check` 通过后才可提交。
- 建议在 CI 或发布前检查里加入 `--check`（当前已并入 `pnpm test:scripts` 的邻居测试，独立运行见上）。

## 4. 垂直切片实施流程

一次只做一个垂直切片（能独立跑通「界面 → 事件 → 命令/RPC → 状态/落盘 → 回显」的最小闭环），不留占位按钮。

1. **选片**：从 `docs/gpui-feature-status.json` 取 `todo/partial`，或 `docs/20` 中某文件的交互点集合；切片必须能独立验收。
2. **写验收**：从对应基线抄该切片的验收项 + expected trace（commands/rpc/控件/持久化/磁盘）。
3. **实现**：GPUI 界面 + 行为 + 后端命令；缺失的纯 GPUI 能力登记到 §6，不允许静默省略。
4. **验证**：
   - 静态：`pnpm test:scripts`（台账 + 影子脚本测试）、相关 `cargo test -p desktop-gpui`；
   - 界面：真实 GPUI 窗口截图（参照 `docs/19` 的 PrintWindow 取证方式），对照基线结构位置；
   - 行为：隔离沙箱里跑操作序列，收集命令/RPC 日志与磁盘快照 → actual trace → `compare` 通过；
   - 如果改动碰到共享代码或 Tauri 前端规范，按 AGENTS.md 相应门禁走。
5. **收口**：更新 `docs/gpui-feature-status.json`（状态、gpui 落点、被委托的类/函数）、必要时更新基线（仅当 Tauri 行为变了）、
   追加 `RELEASE_NOTES_STAGING.md` 待发布条目、更新 `docs/19` 的差异台账（若该切片属于主页/侧栏）。

状态判定（`docs/gpui-feature-status.json`）：

| 状态 | 判定 |
| --- | --- |
| `migrated` | GPUI 落点存在，且该文件全部交互点/验收项已对照并跑过影子比对 |
| `partial` | 有落点但存在未覆盖交互或未做影子比对/真机走查 |
| `todo` | 未核对或未实现 |
| `degraded` | 该文件核心能力在纯 GPUI 下明确降级，且在 §6 有登记 |
| `not-applicable` | Vue 专属载体，无对等用户能力（需在 note 写明理由，慎用） |

## 5. 验收口径与禁止项

**每个切片必须同时满足**：
- 界面：元素构成、顺序、位置、出现条件与基线一致（不比对像素）；
- 操作：每个交互点都能追到处理函数与命令/RPC，结果可见或可查；
- 数据：来源、刷新机制、持久化键与基线一致；
- 快捷键：组合键、命中条件、阻止冒泡行为一致；
- 证据：截图 + 命令/RPC 轨迹 + 磁盘快照 + `compare` 通过报告。

**禁止**：
- 「画出来就算完成」：单测与截图不能替代交互验证；
- 占位按钮、空回调、静默降级、只抄主路径漏掉条件分支；
- 用「授权已覆盖」跳过基线中的验收项；
- 改了 Tauri 行为却不更新台账/基线（`--check` 会拦）；
- 在纯 GPUI 做不到时临时假装实现，而不登记降级。

## 6. 纯 GPUI 受限能力与降级登记

首轮已知的纯 GPUI 受限能力（触发时必须在 `docs/gpui-feature-status.json` 标 `degraded` 并在 note 写明替代行为）：

| 能力 | Tauri 现状 | 纯 GPUI 约束 | 处置（待逐项确认） |
| --- | --- | --- | --- |
| 等待用户弹窗的 editor 语言高亮 | `UiRequestDialog.vue` 的 editor 弹窗带语法高亮 | GPUI 编辑器控件暂无语言高亮 | 降级为纯文本编辑（m13 判范围外）；其余多选 + Other 自动收卷链、form 媒体字段与预览、自适应分页与草稿跨页、`formIncomplete` 提示均已在第 3 轮对齐（见 docs/19 §5.8.2）；台账 UiRequestDialog.vue 条目 note 已列明；另披露越界新增 `omp-core/src/session_ui_state.rs:22-23` 的 `hud_agents_open` / `hud_my_terminal_open` 供 HUD 分区开合按会话持久化 |
| 内嵌浏览器预览（`BrowserPreviewPanel`） | WebView / iframe | GPUI 无内嵌浏览器控件 | 降级为「外部浏览器打开 + 复制地址」或接入系统 WebView（需评估） |
| 远程端同源 Web（手机/浏览器访问桌面） | relay 托管 `dist-mobile/` 同一份 `src/` | GPUI 应用不天然提供 Web 端 | 单独保留/说明，不计入纯 GPUI 复刻 |
| 托盘 / 悬浮球 / 悬浮面板 / 桌面活动 | Tauri 多窗口与系统集成 | GPUI 尚无对等窗口管理能力 | 后续专项；首轮不迁移，台账中 3 个窗口文件（悬浮球/悬浮面板/桌面活动）与桌面活动服务标 `degraded`；桌宠功能废弃，`desktop-pet` 窗口、4 个 pet 服务与 `PetBrowser` 标 `not-applicable` |
| 窗口材质（透明 / 毛玻璃）与系统集成 | Tauri 窗口 API | 依赖 GPUI 平台支持 | 按平台可用能力降级 |
| 无障碍树（屏幕阅读器语义） | DOM / ARIA | GPUI 可访问性 API 覆盖有限 | 保留键盘可达与焦点可见；其余登记 |
| 富文本 / IME 细节（输入法候选、组合输入、复杂选区） | WebView 原生 | GPUI 文本输入需自实现 | 逐点实测；不达标的交互登记降级 |
| 系统听写 / 语音输入（若依赖 WebView Speech API） | Web API 或命令 | 需调用系统能力 | 确认后决定降级或接系统接口 |
| Hermes 网关 / 远程开发 | `src/services/hermes/*` 与远程会话桥 | GPUI 尚未接通 relay 与 Hermes 网关（`remote_access.rs` 仅只读配置） | 降级：`src/services/hermes/*`、`src/services/omp/remote-*.ts`、`model-sync.ts`、`dictation-model.ts` 标 `degraded`；远程项目/远程会话见 `docs/24-rpc-compat.md` |
| 设置中心 6 域 35 子页 | 完整 | GPUI 已完成 35 页 / 148 字段：此前已有通用与外观 / 默认值 / 可靠性 / 上下文与记忆 / 提示词与人格；S3 模型与对话（供应商/默认值/可靠性/上下文/提示词/压缩阈值）、工作区（项目/终端/远程开发/omp 配置/远程访问）、数据与系统（用量/回收站与 omp gc/配置目录/应用控制/关于/配额）；S4 通用 8 页（语言/启动/运行时/网络/通知/快捷键/隐私/诊断）、外观 5 页（主题与配色/字体与密度/布局与信息/窗口与背景/悬浮球）、扩展 6 页（MCP/技能/插件/命令与钩子/工具/子智能体） | 全部 35 页在台账标 `partial`（未影子验收，`docs/gpui-feature-status.json` 与本节一致）；远程访问 relay 仅读写本地配置/不发起网络请求；配额查询已接入实时查询（omp-core quota 引擎 + 30 秒轮询，悬浮球双环与面板展示），MCP 探活与市场刷新依赖 omp CLI，已在面板内提示；桌宠功能废弃，无 pet 字段；规范见 16 |
| 会话统计 / 上下文与能力面板（session-stats 切片） | `SessionStatsDialog.vue`、`ContextPanel.vue`、`CapabilityPanel.vue` 完整支持 | 未实测项：omp 不支持 `set_auto_compaction` 时的失败 toast + 回滚已用窗口测试断言（kit `overlay_state(cx).toasts`），但未实测真实引擎；`clear_context` 入口按 omp ≥ 19.4.1 门控（Tauri `supportsClearContext` 同阈值），低版本不显示；回合结束 `TurnFinished` 与进行中回合的 3s / 30s 定时器均触发 `get_session_stats` 400ms 防抖刷新（已测）；顶栏 context / capability 按钮的弹层承载（`MyPopover` 包裹 `context_popover_content` / `capability_popover_content`）归 transcript-ui 的状态条；图表与回合汇总 / 运行胶囊中属数据源的部分归 transcript-ui（范围外，本切片只提供 `parse_session_stats` / `SessionLedger` 数据） | 降级：台账 ContextPanel.vue / CapabilityPanel.vue / SessionStatsDialog.vue / stats-*.ts 条目保持 `partial` 并在 note 写明；行为差异见 `docs/19` §5.8.3 |

| 会话输入栏队列拖拽排序 / 慢速模式等 composer-queue 剩余项 | `ComposerBar.vue` 拖拽、`set_slow_mode` + `slowModeSupported` | kit 暂无排序列表原语 | 降级：队列保留 ↑/⤒/↓/⤓ 按钮重排；慢速模式已接（welcome_view 模式菜单 + workbench slow_modes/active_slow_mode + session_actor SetSlowMode RPC）；planAutoEnter/Exit、approvePlanByTyping、保存为流程、规则角标、ModelPicker 常用前 3/上限 12、PersonaChip 搜索/market、极速·思考 toast、窄宽收纳分包、草稿快照含图片 20 份、选中文字拖入 6px、exited 态门控在 docs/19 §5.8.4 列为遗留，feature-status 对应条目保持 `partial` |
| MCP 会话级热重载与临时解禁（reliability-notice） | `use-workbench-sessions.ts`：overlay 写 `set_session_mcp_allowed` + 等 900ms + `/mcp reload`；全局停用服务器写用户级 `enabledServers` | 已补 `liveMcpReloadMinVersion`（`omp-recommended.json` 19.9.0）与 `omp_env::live_mcp_reload_min_version()`；`mcp_pending::hot_reload_supported` 按本机 omp 版本判定；`mcp_config` 无 `enabledServers` 写入 API | 待应用表 1s 轮询空闲后：≥19.9.0 发 `/mcp reload` 热重载；旧版退回 `--resume` 重启保留历史；不提供本会话临时解禁全局停用服务器 |
| 会话恢复自动探测 / 连接告警条 UI / maxTokens 自动修复（reliability-notice） | `session-recovery.ts` 超时中止与恢复队列；`index.vue` 告警条重连 / 结束按钮；`auto-retry.ts` maxTokens 修复 | 本轮未接通 actor 恢复循环与 workbench 告警条视图（仅有状态、文案与纯逻辑模块） | 降级：会话进程退出告警条仅有 `connection_lost` 状态与 toast，无重连 / 结束按钮；恢复阶段常量与文案已备但不自动触发；`maxTokensRepaired` 不自动改配置 |
| 用户消息 `blob:` 图片缩略图（transcript-ui） | `MessageRow.vue` 支持 WebView `blob:` URL | GPUI 桌面端无 `URL.createObjectURL` / `blob:` 协议，图片以本地路径或 `http(s)` 引用呈现 | `not-applicable`：`http(s)` 引用缩略图与多图切换已实现；`blob:` 不适用（台账 MessageRow.vue note 已写明） |
| 落盘「保存中」中间态（transcript-ui） | 超长工具输出异步落盘期间显示 saving | core-frames 在 `end` 帧同步完成落盘并直接给出 `ToolFileOutput::Saved / Failed`，GPUI 无 saving 中间态 | `not-applicable`：仅渲染 Saved / Failed 两态，已在 ToolCard.vue / TranscriptRawOutput.vue note 写明 |
| 渲染模式开关完整渲染回退（transcript-ui） | Tauri 用 `renderAllMessages` 作为 DOM 虚拟化逃生口 | GPUI ListState 虚拟化由列表自行管理，但已提供 `transcript-full-list` 非虚拟化列作为排障 / 屏幕阅读器回退 | 已实现：行数 > `VIRTUALIZE_AFTER=120` 显示开关；未登记降级 |
| 等待用户弹窗 editor 语言高亮 + HUD 分区开合持久化（ui-request-hud） | `UiRequestDialog.vue` editor 弹窗带语法高亮；HUD 分区开合按会话持久化 | GPUI 编辑器控件暂无语言高亮；HUD 分区开合新增 `omp-core/src/session_ui_state.rs` 的 `hud_agents_open` / `hud_my_terminal_open` 字段（越界改动已披露） | 降级为纯文本编辑（m13 判范围外）；其余 select/form/媒体/分页/键盘游标与 HUD 计数已对齐，见 docs/19 §5.8.2 |

## 7. 速查

```bash
# 台账
node scripts/gen-gpui-feature-inventory.mjs
node scripts/gen-gpui-feature-inventory.mjs --check
node scripts/gen-gpui-feature-inventory.mjs --file src/layouts/WorkbenchSidebar.vue
node scripts/gen-gpui-feature-inventory.mjs --tauri-root <Tauri源码目录>
# 脚本测试（含台账解析与影子比对）
pnpm test:scripts
# 影子验收
node scripts/gpui-shadow-verify.mjs fixture --label <场景> --out <沙箱>
node scripts/gpui-shadow-verify.mjs snapshot --root <沙箱>/workspace --out <快照.json>
node scripts/gpui-shadow-verify.mjs compare --expected <基线.json> --actual <实测.json>
# 应用控制层门禁（能力目录、执行/测试覆盖、界面写入收口、生成文档）
node scripts/check-app-control.mjs
node scripts/check-app-control.mjs --write
pnpm control:test
```
