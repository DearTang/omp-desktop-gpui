#!/usr/bin/env node
/**
 * Tauri → GPUI 功能台账生成器。
 *
 * 从 Tauri 冻结快照（默认 reference/tauri-4f710ca，可用 --tauri-root 或 OMP_TAURI_ROOT 覆盖）静态抽取：
 *  - 全部功能主题（主页 / 新建会话 / 左侧菜单 / 会话界面 / 设置中心 / 独立窗口 / 业务服务与配置 / 壳层与移动端）涉及的 Vue/TS 文件；
 *  - 模板里的全部交互点（事件、处理函数、文案、i18n 键、行号）与 v-model 绑定；
 *  - 每文件直接调用与 import 图可达的 Tauri 命令；
 *  - src-tauri/src/lib.rs 注册的命令与前端的对照；
 *  - 未归入主题且不属于非功能支撑的生产文件（必须为 0）。
 *
 * 产出 docs/gpui-inventory.json 与 docs/20-gpui-feature-inventory.md；
 * 人工覆盖登记在 docs/gpui-feature-status.json（主题文件必须在册）。
 *
 * 用法：
 *   node scripts/gen-gpui-feature-inventory.mjs            重新生成
 *   node scripts/gen-gpui-feature-inventory.mjs --check    校验台账/登记是否与源码同步
 *   node scripts/gen-gpui-feature-inventory.mjs --file <path>  打印单个文件的交互明细
 *   node scripts/gen-gpui-feature-inventory.mjs --init-status  为缺失的主题文件补 todo 登记
 *   node scripts/gen-gpui-feature-inventory.mjs --tauri-root <dir>  指定 Tauri 源码目录（默认 reference/tauri-4f710ca）
 */
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { dirname, isAbsolute, join, posix, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const OUT_JSON = 'docs/gpui-inventory.json'
const OUT_MD = 'docs/20-gpui-feature-inventory.md'
const STATUS_FILE = 'docs/gpui-feature-status.json'
const DEFAULT_TAURI_ROOT = 'reference/tauri-4f710ca'
let tauriRoot = process.env.OMP_TAURI_ROOT || DEFAULT_TAURI_ROOT

const THEMES = [
  {
    id: 'home',
    title: '主页（工作台壳 / 欢迎态 / 项目栏 / 全局弹窗）',
    files: [
      'src/layouts/index.vue',
      'src/layouts/components/AppMain/index.vue',
      'src/components/runtime/MainWindowRuntime.vue',
      'src/components/AppUpdateNotice/index.vue',
      'src/components/OmpInstallNotice/index.vue',
      'src/components/OmpInstallGuideDialog/index.vue',
      'src/components/AppFeedbackDialog/index.vue',
      'src/components/AppImageViewer.vue',
      'src/components/RemoteAccessDialog/index.vue',
      'src/components/TelemetryConsentDialog.vue',
      'src/components/workbench/SearchPalette.vue',
      'src/views/workbench/index.vue',
      'src/views/workbench/components/QuickPromptBar.vue',
      'src/views/workbench/components/LiveSessionsPanel.vue',
      'src/views/workbench/components/AbnormalSessionsDialog.vue',
      'src/views/workbench/components/ProjectMenu.vue',
      'src/views/workbench/components/RemoteProjectDialog.vue',
      'src/views/workbench/components/RemoteDirPicker.vue',
      'src/views/workbench/components/ProjectTypeBadge.vue',
      'src/views/workbench/components/use-workbench-projects.ts',
      'src/views/workbench/components/use-workbench-welcome.ts',
      'src/views/workbench/components/use-workbench-panels.ts',
      'src/views/workbench/components/use-workbench-remote.ts',
    ],
  },
  {
    id: 'new-session',
    title: '新建会话（欢迎态输入卡 / 模型 / 人格 / 模式 / 附件 / 提及）',
    files: [
      'src/views/workbench/index.vue',
      'src/views/workbench/components/ComposerBar.vue',
      'src/views/workbench/components/ComposerTextarea.vue',
      'src/views/workbench/components/ComposerMore.vue',
      'src/views/workbench/components/ModelPicker.vue',
      'src/views/workbench/components/PersonaChip.vue',
      'src/views/workbench/components/GoalChip.vue',
      'src/views/workbench/components/ExpertTeamPicker.vue',
      'src/views/workbench/components/SlashCommandMenu.vue',
      'src/views/workbench/components/FileMentionMenu.vue',
      'src/views/workbench/components/QuickPromptBar.vue',
      'src/views/workbench/components/ProjectMenu.vue',
      'src/views/workbench/components/RemoteProjectDialog.vue',
      'src/views/workbench/components/ProjectTypeBadge.vue',
      'src/views/workbench/components/composer-extras.ts',
      'src/views/workbench/components/composer-more.ts',
      'src/views/workbench/components/use-workbench-composer.ts',
      'src/views/workbench/components/use-workbench-drop.ts',
      'src/views/workbench/components/use-workbench-remote.ts',
      'src/views/workbench/components/use-workbench-sessions.ts',
      'src/views/workbench/components/use-text-drag.ts',
      'src/views/workbench/components/use-welcome-dictation.ts',
      'src/views/workbench/components/welcome-draft.ts',
      'src/views/workbench/components/use-slash-commands.ts',
      'src/views/workbench/components/use-file-mentions.ts',
      'src/views/workbench/components/use-dictation.ts',
      'src/views/workbench/components/prompt-history.ts',
    ],
  },
  {
    id: 'sidebar',
    title: '左侧菜单（侧栏 / 会话列表 / 项目树 / 今日用量 / 页脚）',
    files: [
      'src/layouts/WorkbenchSidebar.vue',
      'src/layouts/components/SidebarSessionRow.vue',
      'src/layouts/components/SidebarLabelSubmenu.vue',
      'src/layouts/components/AppPerfPanel.vue',
      'src/views/workbench/components/TodayUsageWidget.vue',
      'src/views/workbench/components/ProjectTypeBadge.vue',
      'src/views/workbench/components/ExpertTeamPicker.vue',
      'src/views/workbench/components/RecycleBinDialog.vue',
      'src/views/workbench/components/WorktreeListDialog.vue',
      'src/views/workbench/components/SessionSyncDialog.vue',
      'src/views/workbench/components/SessionStatsDialog.vue',
      'src/views/workbench/components/ScheduleManagerDialog.vue',
      'src/views/workbench/components/FlowLibraryDialog.vue',
      'src/views/workbench/components/AboutDialog.vue',
      'src/views/workbench/components/AboutUpdateSection.vue',
      'src/components/AppFeedbackDialog/index.vue',
      'src/components/RemoteAccessDialog/index.vue',
    ],
  },
  {
    id: 'session',
    title: '会话界面（消息流 / HUD / 侧栏 / 终端 / Git / 文件 / 队列）',
    files: [
      'src/views/workbench/index.vue',
      'src/views/workbench/components/TranscriptPane.vue',
      'src/views/workbench/components/MessageRow.vue',
      'src/views/workbench/components/MessageMarkdown.vue',
      'src/views/workbench/components/MarkdownCodeBlock.vue',
      'src/views/workbench/components/ToolGroupRow.vue',
      'src/views/workbench/components/ToolCard.vue',
      'src/views/workbench/components/TranscriptRawOutput.vue',
      'src/views/workbench/components/SvgChartBlock.vue',
      'src/views/workbench/components/SessionNameBar.vue',
      'src/views/workbench/components/TaskHudPanel.vue',
      'src/views/workbench/components/TaskSidePanel.vue',
      'src/views/workbench/components/SessionMemoriesPanel.vue',
      'src/views/workbench/components/SubagentPanel.vue',
      'src/views/workbench/components/BtwPanel.vue',
      'src/views/workbench/components/AgentDetailPanel.vue',
      'src/views/workbench/components/QuestionHistoryPanel.vue',
      'src/views/workbench/components/QueueEditDialog.vue',
      'src/views/workbench/components/QueueConsolidationDialog.vue',
      'src/views/workbench/components/SessionChangesPanel.vue',
      'src/views/workbench/components/SessionChangesPill.vue',
      'src/views/workbench/components/FileTreePanel.vue',
      'src/views/workbench/components/FileViewPane.vue',
      'src/views/workbench/components/GitPanel.vue',
      'src/views/workbench/components/GitDiffView.vue',
      'src/views/workbench/components/GitCommitGraph.vue',
      'src/views/workbench/components/GitBranchPicker.vue',
      'src/views/workbench/components/RemoteGitPanel.vue',
      'src/views/workbench/components/TerminalDock.vue',
      'src/views/workbench/components/TerminalView.vue',
      'src/views/workbench/components/TerminalRunPanel.vue',
      'src/views/workbench/components/BrowserPreviewPanel.vue',
      'src/views/workbench/components/DiffCommentDialog.vue',
      'src/views/workbench/components/ContextPanel.vue',
      'src/views/workbench/components/CapabilityPanel.vue',
      'src/views/workbench/components/ExtensionWidgetCards.vue',
      'src/views/workbench/components/UiRequestDialog.vue',
      'src/views/workbench/components/SessionStatsDialog.vue',
      'src/views/workbench/components/LiveSessionsPanel.vue',
      'src/views/workbench/components/WorkflowPanel.vue',
      'src/views/workbench/components/FlowEditorDialog.vue',
      'src/views/workbench/components/WorkflowGraphEditor.vue',
      'src/views/workbench/components/VsCodeIcon.vue',
      'src/views/workbench/components/FlowComposeDialog.vue',
      'src/views/workbench/components/ComposerBar.vue',
      'src/views/workbench/components/ComposerTextarea.vue',
      'src/views/workbench/components/ComposerMore.vue',
      'src/views/workbench/components/ModelPicker.vue',
      'src/views/workbench/components/PersonaChip.vue',
      'src/views/workbench/components/GoalChip.vue',
      'src/views/workbench/components/ExpertTeamPicker.vue',
      'src/views/workbench/components/SlashCommandMenu.vue',
      'src/views/workbench/components/FileMentionMenu.vue',
      'src/views/workbench/components/QuickPromptBar.vue',
      'src/views/workbench/components/UsageSummaryRows.vue',
      'src/views/workbench/components/UsageBreakdownGrid.vue',
      'src/views/workbench/components/ModelBreakdownList.vue',
      'src/components/AppImageViewer.vue',
      'src/views/workbench/components/composer-extras.ts',
      'src/views/workbench/components/composer-more.ts',
      'src/views/workbench/components/use-workbench-composer.ts',
      'src/views/workbench/components/use-workbench-sessions.ts',
      'src/views/workbench/components/use-workbench-panels.ts',
      'src/views/workbench/components/use-workbench-files.ts',
      'src/views/workbench/components/use-workbench-plan.ts',
      'src/views/workbench/components/use-workbench-drop.ts',
      'src/views/workbench/components/use-text-drag.ts',
      'src/views/workbench/components/session-ui-state.ts',
      'src/views/workbench/components/session-branch.ts',
      'src/views/workbench/components/task-hud.ts',
      'src/views/workbench/components/stats-breakdown.ts',
      'src/views/workbench/components/stats-summary.ts',
      'src/views/workbench/components/pending-jump.ts',
      'src/views/workbench/components/use-collapsible-row.ts',
      'src/views/workbench/components/use-git-status.ts',
      'src/views/workbench/components/use-subagent-transcript.ts',
      'src/views/workbench/components/temp-prompts.ts',
      'src/views/workbench/components/use-slash-commands.ts',
      'src/views/workbench/components/use-file-mentions.ts',
      'src/views/workbench/components/guard-injection.ts',
      'src/views/workbench/components/workbench-types.ts',
      'src/views/workbench/composables/use-session-changes.ts',
    ],
  },
  {
    id: 'settings',
    title: '设置中心（6 域 35 子页 / 供应商与模型 / MCP / 技能 / 提示词 / 人格 / 用量 / 远程控制）',
    files: [
      'src/views/settings/index.vue',
      'src/views/settings/components/AppControlPanel.vue',
      'src/views/settings/components/AppearanceThemePanel.vue',
      'src/views/settings/components/AutoFallbackSection.vue',
      'src/views/settings/components/AutoRetryPanel.vue',
      'src/views/settings/components/AutoSwitchPanel.vue',
      'src/views/settings/components/CcSafetyNetPanel.vue',
      'src/views/settings/components/CommandsPanel.vue',
      'src/views/settings/components/CompactThresholdDialog.vue',
      'src/views/settings/components/ContextFilesPanel.vue',
      'src/views/settings/components/ContextOptimizeDialog.vue',
      'src/views/settings/components/EvolutionPanel.vue',
      'src/views/settings/components/ExpertLibraryDialog.vue',
      'src/views/settings/components/FallbackChainEditor.vue',
      'src/views/settings/components/HooksPanel.vue',
      'src/views/settings/components/LoginCaptureDialog.vue',
      'src/views/settings/components/MarketAuditList.vue',
      'src/views/settings/components/MarketSourcesDialog.vue',
      'src/views/settings/components/MarketplaceSourcesDialog.vue',
      'src/views/settings/components/McpMarketPanel.vue',
      'src/views/settings/components/McpPanel.vue',
      'src/views/settings/components/McpServerFormDialog.vue',
      'src/views/settings/components/McpToolsDialog.vue',
      'src/views/settings/components/ModelsPanel.vue',
      'src/views/settings/components/OmpConfigBrowser.vue',
      'src/views/settings/components/OmpConfigPanel.vue',
      'src/views/settings/components/OmpGcPanel.vue',
      'src/views/settings/components/PersonasPanel.vue',
      'src/views/settings/components/PetBrowser.vue',
      'src/views/settings/components/PluginDetailDialog.vue',
      'src/views/settings/components/PluginsPanel.vue',
      'src/views/settings/components/ProjectsPanel.vue',
      'src/views/settings/components/PromptsPanel.vue',
      'src/views/settings/components/ProseThemePanel.vue',
      'src/views/settings/components/ProviderLoginDialog.vue',
      'src/views/settings/components/ProviderLoginPanel.vue',
      'src/views/settings/components/ProviderLogoutDialog.vue',
      'src/views/settings/components/QuotaQueryDialog.vue',
      'src/views/settings/components/QuotaSpecEditor.vue',
      'src/views/settings/components/QuotaVarsDialog.vue',
      'src/views/settings/components/RemoteControlPanel.vue',
      'src/views/settings/components/RemoteHostsPanel.vue',
      'src/views/settings/components/ResourceListPanel.vue',
      'src/views/settings/components/ShortcutsPanel.vue',
      'src/views/settings/components/SkillMarketPanel.vue',
      'src/views/settings/components/SkillsPanel.vue',
      'src/views/settings/components/SubagentsPanel.vue',
      'src/views/settings/components/TelemetrySettings.vue',
      'src/views/settings/components/TerminalPanel.vue',
      'src/views/settings/components/TerminalThemePreview.vue',
      'src/views/settings/components/ToolsPanel.vue',
      'src/views/settings/components/UsageDonut.vue',
      'src/views/settings/components/UsageHeatmap.vue',
      'src/views/settings/components/UsagePanel.vue',
      'src/views/settings/components/ZaiLoginDialog.vue',
      'src/views/settings/components/ZaiLoginPanel.vue',
      'src/views/settings/components/mcp-args.ts',
      'src/views/settings/components/models-order.ts',
    ],
  },
  {
    id: 'windows',
    title: '独立窗口（悬浮球 / 悬浮面板 / 桌面活动；桌宠已废弃）',
    files: [
      'src/views/float-ball/index.vue',
      'src/views/float-panel/index.vue',
      'src/views/desktop-pet/index.vue',
      'src/views/desktop-activity/index.vue',
    ],
  },
  {
    id: 'services',
    title: '业务服务与配置（services / config / stores / composables）',
    dirs: ['src/services/', 'src/config/', 'src/stores/', 'src/composables/'],
    files: [],
  },
  {
    id: 'shell',
    title: '壳层与移动端（顶栏 / 标签栏 / 页脚 / 错误页 / 移动端远程页）',
    files: [
      'src/App.vue',
      'src/main.ts',
      'src/components/AppControlDialog.vue',
      'src/components/WindowControls/index.vue',
      'src/components/ErrorMessage/403.vue',
      'src/components/ErrorMessage/404.vue',
      'src/components/ErrorMessage/500.vue',
      'src/layouts/AppShell.vue',
      'src/layouts/components/AppMain/page-refresh.ts',
      'src/layouts/components/Footer/index.vue',
      'src/layouts/components/Sidebar/index.vue',
      'src/layouts/components/Sidebar/SubMenu.vue',
      'src/layouts/components/TabsBar/index.vue',
      'src/layouts/components/TabsBar/components/TabsActions.vue',
      'src/layouts/components/TopBar/index.vue',
      'src/layouts/components/TopBar/components/Breadcrumb.vue',
      'src/layouts/components/TopBar/components/CollapseToggle.vue',
      'src/layouts/components/TopBar/components/Fullscreen.vue',
      'src/layouts/components/TopBar/components/LocaleToggle.vue',
      'src/layouts/components/TopBar/components/SearchMenu.vue',
      'src/layouts/components/TopBar/components/SettingsDrawer.vue',
      'src/layouts/components/TopBar/components/ThemeToggle.vue',
      'src/layouts/components/TopBar/components/UserMenu.vue',
      'src/layouts/hooks/useResponsive.ts',
      'src/mobile/App.vue',
      'src/mobile/cmd-bridge.ts',
      'src/mobile/link-fragment.ts',
      'src/mobile/main.ts',
      'src/mobile/remote-crypto.ts',
      'src/mobile/store.ts',
      'src/mobile/tab-run-states.ts',
      'src/mobile/transport.ts',
      'src/mobile/views/CodeView.vue',
      'src/mobile/views/VersionMismatchView.vue',
    ],
  },
]

const STATUSES = ['migrated', 'partial', 'todo', 'degraded', 'not-applicable']
const STATUS_LABEL = {
  migrated: '已迁移',
  partial: '部分',
  todo: '未核对/未迁移',
  degraded: '降级登记',
  'not-applicable': '不适用',
}

const PRODUCTION_EXCLUDE = [/^src\/views\/showcase\//, /^src\/views\/demo\//, /^src\/showcase\//, /^src\/views\/login\//]
// 非功能支撑：纯工具/类型/接口桥/样式/图标/多语言/指令/路由与基础 UI 包装，不单独作为功能点验收
const SUPPORT_EXCLUDE = [
  /^src\/utils\//,
  /^src\/types\//,
  /^src\/api\//,
  /^src\/styles\//,
  /^src\/icons\//,
  /^src\/languages\//,
  /^src\/directives\//,
  /^src\/routers\//,
  /^src\/components\/ECharts\//,
  /^src\/components\/MyUI\//,
  /^src\/components\/KLine\//,
  /^src\/components\/grid-utils\.ts$/,
]
const CONTAINER_TAGS = new Set(['div', 'span', 'section', 'article', 'ul', 'ol', 'li', 'form', 'label', 'header', 'footer', 'main', 'aside', 'template'])
const INVOKE_RE = /invokeCommand(?:\s*<[^(]*?>)?\s*\(\s*['"`]([^'"`]+)['"`]/g

/* ---------------- 通用读取 ---------------- */

function repoPath(rel) {
  return join(ROOT, ...rel.split('/'))
}

function tauriPath(rel) {
  const base = isAbsolute(tauriRoot) ? tauriRoot : repoPath(tauriRoot)
  return join(base, ...rel.split('/'))
}

function walkSrc(dirRel = 'src') {
  const out = []
  const dir = tauriPath(dirRel)
  if (!existsSync(dir)) return out
  for (const name of readdirSync(dir)) {
    const rel = `${dirRel}/${name}`
    const full = tauriPath(rel)
    if (statSync(full).isDirectory()) out.push(...walkSrc(rel))
    else if (/\.(vue|ts)$/.test(name) && !name.endsWith('.d.ts')) out.push(rel)
  }
  return out
}

function lineStartsOf(text) {
  const starts = [0]
  for (let i = 0; i < text.length; i += 1) if (text[i] === '\n') starts.push(i + 1)
  return starts
}

function lineAt(starts, offset) {
  let lo = 0
  let hi = starts.length - 1
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1
    if (starts[mid] <= offset) lo = mid
    else hi = mid - 1
  }
  return lo + 1
}

/* ---------------- i18n ---------------- */

export function parseI18nSource(text) {
  const source = text.replace(/^\uFEFF/, '').replace(/^\s*export\s+default\s*/, '')
  let pos = 0
  const fail = () => {
    throw new Error(`无法解析 i18n 源（位置 ${pos}）`)
  }
  const skip = () => {
    for (;;) {
      while (pos < source.length && /\s/.test(source[pos])) pos += 1
      if (source.startsWith('//', pos)) {
        const end = source.indexOf('\n', pos)
        pos = end < 0 ? source.length : end + 1
      } else if (source.startsWith('/*', pos)) {
        const end = source.indexOf('*/', pos + 2)
        if (end < 0) fail()
        pos = end + 2
      } else {
        return
      }
    }
  }
  const parseString = () => {
    const quote = source[pos++]
    let value = ''
    while (pos < source.length) {
      const ch = source[pos++]
      if (ch === quote) return value
      if (ch !== '\\') {
        value += ch
        continue
      }
      if (pos >= source.length) fail()
      const esc = source[pos++]
      const simple = { n: '\n', r: '\r', t: '\t', b: '\b', f: '\f', v: '\v', 0: '\0' }
      if (esc in simple) {
        value += simple[esc]
      } else if (esc === 'x') {
        const hex = source.slice(pos, pos + 2)
        if (!/^[0-9A-Fa-f]{2}$/.test(hex)) fail()
        value += String.fromCharCode(parseInt(hex, 16))
        pos += 2
      } else if (esc === 'u') {
        if (source[pos] === '{') {
          const end = source.indexOf('}', pos)
          const hex = end < 0 ? '' : source.slice(pos + 1, end)
          if (!/^[0-9A-Fa-f]{1,6}$/.test(hex)) fail()
          value += String.fromCodePoint(parseInt(hex, 16))
          pos = end + 1
        } else {
          const hex = source.slice(pos, pos + 4)
          if (!/^[0-9A-Fa-f]{4}$/.test(hex)) fail()
          value += String.fromCharCode(parseInt(hex, 16))
          pos += 4
        }
      } else if (esc === '\n') {
        // 行继续
      } else {
        value += esc
      }
    }
    return fail()
  }
  const parseIdentifier = () => {
    const match = /^[A-Za-z_$][\w$]*/.exec(source.slice(pos))
    if (!match) return null
    pos += match[0].length
    return match[0]
  }
  const parseValue = () => {
    skip()
    const ch = source[pos]
    if (ch === '{') return parseObject()
    if (ch === '[') return parseArray()
    if (ch === "'" || ch === '"') return parseString()
    if (ch === '-' || ch === '+' || (ch >= '0' && ch <= '9')) {
      const match = /^[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?/.exec(source.slice(pos))
      if (!match) return fail()
      pos += match[0].length
      return Number(match[0])
    }
    const ident = parseIdentifier()
    if (ident === 'true') return true
    if (ident === 'false') return false
    if (ident === 'null') return null
    return fail()
  }
  const parseObject = () => {
    const result = {}
    pos += 1
    for (;;) {
      skip()
      if (source[pos] === '}') {
        pos += 1
        return result
      }
      let key
      if (source[pos] === "'" || source[pos] === '"') {
        key = parseString()
      } else {
        key = parseIdentifier()
        if (key === null) fail()
      }
      skip()
      if (source[pos] !== ':') fail()
      pos += 1
      result[key] = parseValue()
      skip()
      if (source[pos] === ',') {
        pos += 1
        continue
      }
      if (source[pos] === '}') {
        pos += 1
        return result
      }
      fail()
    }
  }
  const parseArray = () => {
    const result = []
    pos += 1
    for (;;) {
      skip()
      if (source[pos] === ']') {
        pos += 1
        return result
      }
      result.push(parseValue())
      skip()
      if (source[pos] === ',') {
        pos += 1
        continue
      }
      if (source[pos] === ']') {
        pos += 1
        return result
      }
      fail()
    }
  }
  const value = parseValue()
  skip()
  if (source[pos] === ';') pos += 1
  skip()
  if (pos !== source.length) fail()
  return value
}

export function translateKey(dict, key) {
  let node = dict
  for (const part of key.split('.')) {
    if (node === null || node === undefined || typeof node !== 'object') return null
    node = node[part]
  }
  return typeof node === 'string' ? node : null
}

const I18N_KEY_RE = /\b(?:\$t|t)\(\s*['"`]([A-Za-z][\w.-]*)['"`]/g

function collectI18nKeys(text) {
  const keys = new Set()
  for (const m of text.matchAll(I18N_KEY_RE)) keys.add(m[1])
  return [...keys]
}

/* ---------------- Vue 模板 ---------------- */

export function findTemplateRange(text) {
  const close = text.lastIndexOf('</template>')
  if (close < 0) return null
  const openMatch = /<template(\s[^>]*)?>/.exec(text)
  if (!openMatch) return null
  const start = openMatch.index + openMatch[0].length
  if (start > close) return null
  return { start, end: close, content: text.slice(start, close) }
}

export function scanTags(content) {
  const tags = []
  let i = 0
  while (i < content.length) {
    const lt = content.indexOf('<', i)
    if (lt < 0) break
    if (content.startsWith('<!--', lt)) {
      const endComment = content.indexOf('-->', lt)
      if (endComment < 0) break
      i = endComment + 3
      continue
    }
    if (content[lt + 1] === '/') {
      const gt = content.indexOf('>', lt)
      if (gt < 0) break
      i = gt + 1
      continue
    }
    const nameMatch = /^<([A-Za-z][\w.-]*)/.exec(content.slice(lt))
    if (!nameMatch) {
      i = lt + 1
      continue
    }
    let j = lt + nameMatch[0].length
    let quote = null
    for (; j < content.length; j += 1) {
      const ch = content[j]
      if (quote) {
        if (ch === quote) quote = null
      } else if (ch === '"' || ch === "'") quote = ch
      else if (ch === '>') break
    }
    const attrsText = content.slice(lt + nameMatch[0].length, j)
    const nextLt = content.indexOf('<', j + 1)
    const innerText = content.slice(j + 1, nextLt < 0 ? content.length : nextLt)
    tags.push({
      tag: nameMatch[1],
      attrsText,
      innerText,
      start: lt,
      end: j,
      selfClosing: /\/\s*$/.test(attrsText),
    })
    i = j + 1
  }
  return tags
}

export function parseAttrs(attrsText) {
  const out = []
  const re = /([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g
  let m
  while ((m = re.exec(attrsText))) {
    if (m[1] === '/') continue
    out.push({ name: m[1], value: m[2] ?? m[3] ?? m[4] ?? null })
  }
  return out
}

function eventNameOf(attrName) {
  if (attrName.startsWith('@')) return attrName.slice(1).split('.')[0]
  if (attrName.startsWith('v-on:')) return attrName.slice(5).split('.')[0]
  return null
}

function keysInValue(value) {
  const keys = []
  if (!value) return keys
  for (const m of value.matchAll(I18N_KEY_RE)) keys.push(m[1])
  return keys
}

function chineseText(text) {
  const stripped = text.replace(/\{\{[\s\S]*?\}\}/g, ' ').replace(/\s+/g, ' ').trim()
  const m = /[\u4e00-\u9fff][\u4e00-\u9fff\w：:·、，。()（）\-… ]{0,23}/.exec(stripped)
  return m ? m[0].trim() : null
}

function resolveLabel({ tagInfo, attrs, content, dict }) {
  const attrPriority = ['title', ':title', 'aria-label', ':aria-label', 'label', ':label', 'placeholder', ':placeholder', 'alt', ':alt']
  const tryKey = (key) => translateKey(dict, key)

  for (const name of attrPriority) {
    const attr = attrs.find((a) => a.name === name)
    const key = keysInValue(attr?.value)[0]
    if (key) return { label: tryKey(key) ?? key, key }
  }
  const innerKey = keysInValue(tagInfo.innerText)[0]
  if (innerKey) return { label: tryKey(innerKey) ?? innerKey, key: innerKey }

  // 仅按钮类标签做向后看一眼（图标按钮后面紧跟文案）；容器/列表组件向后看会串到子元素
  if (!tagInfo.innerText.trim() && !CONTAINER_TAGS.has(tagInfo.tag.toLowerCase())) {
    const buttonLike = tagInfo.tag.toLowerCase() === 'button' || /Button$|Icon$|Tag$/.test(tagInfo.tag)
    if (buttonLike) {
      const raw = content.slice(tagInfo.end + 1, tagInfo.end + 120)
      const nextTag = raw.indexOf('<')
      const lookahead = nextTag < 0 ? raw : raw.slice(0, nextTag)
      const key = keysInValue(lookahead)[0]
      if (key) return { label: tryKey(key) ?? key, key }
    }
  }

  const cn = chineseText(tagInfo.innerText)
  if (cn) return { label: cn, key: '' }
  for (const name of ['title', 'aria-label', 'label', 'placeholder']) {
    const attr = attrs.find((a) => a.name === name)
    if (attr?.value && /[\u4e00-\u9fff]/.test(attr.value)) return { label: attr.value.trim(), key: '' }
  }
  return { label: '', key: '' }
}

export function extractEvents(sfcText, dict) {
  const range = findTemplateRange(sfcText)
  if (!range) return []
  const starts = lineStartsOf(sfcText)
  const events = []
  for (const tagInfo of scanTags(range.content)) {
    const attrs = parseAttrs(tagInfo.attrsText)
    const eventAttrs = attrs.filter((a) => eventNameOf(a.name))
    if (!eventAttrs.length) continue
    const { label, key } = resolveLabel({ tagInfo, attrs, content: range.content, dict })
    for (const attr of eventAttrs) {
      const event = eventNameOf(attr.name)
      const handler = (attr.value ?? '').replace(/\s+/g, ' ').trim()
      events.push({
        line: lineAt(starts, range.start + tagInfo.start),
        tag: tagInfo.tag,
        event,
        handler: handler.length > 100 ? `${handler.slice(0, 97)}…` : handler,
        label,
        key,
      })
    }
  }
  return events
}

function vModelNameOf(attrName) {
  return /^v-model(:[\w.-]+)?(\.[\w.-]+)*$/.test(attrName) ? attrName : null
}

export function extractVModels(sfcText) {
  const range = findTemplateRange(sfcText)
  if (!range) return []
  const starts = lineStartsOf(sfcText)
  const models = []
  for (const tagInfo of scanTags(range.content)) {
    const attrs = parseAttrs(tagInfo.attrsText)
    for (const attr of attrs) {
      if (!vModelNameOf(attr.name)) continue
      const expression = (attr.value ?? '').replace(/\s+/g, ' ').trim()
      models.push({
        line: lineAt(starts, range.start + tagInfo.start),
        tag: tagInfo.tag,
        attr: attr.name,
        expression: expression.length > 100 ? `${expression.slice(0, 97)}…` : expression,
      })
    }
  }
  return models
}

export function extractFunctions(scriptText) {
  const names = []
  const seen = new Set()
  const patterns = [
    /(?:^|\n)[ \t]*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s+([A-Za-z_$][\w$]*)\s*\(/g,
    /(?:^|\n)[ \t]*(?:export\s+)?const\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s*)?\(/g,
  ]
  for (const re of patterns) {
    for (const m of scriptText.matchAll(re)) {
      if (!seen.has(m[1])) {
        seen.add(m[1])
        names.push(m[1])
      }
    }
  }
  return names
}

function scriptAndTemplate(sfcText) {
  const range = findTemplateRange(sfcText)
  const scriptParts = [...sfcText.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g)].map((m) => m[1])
  return { script: scriptParts.join('\n'), template: range?.content ?? '' }
}

function importedComponents(template) {
  const names = new Set()
  for (const m of template.matchAll(/<([A-Z][\w]*)/g)) names.add(m[1])
  return [...names]
}

/* ---------------- import 解析与命令图 ---------------- */

const IMPORT_RE = /\bimport\s+(type\s+)?([\s\S]{0,600}?)\s+from\s+['"]([^'"]+)['"]/g

export function parseImports(text) {
  const imports = []
  for (const m of text.matchAll(IMPORT_RE)) {
    const names = []
    const clause = m[2].trim()
    const namedMatch = /\{([\s\S]*?)\}/.exec(clause)
    if (namedMatch) {
      for (const raw of namedMatch[1].split(',')) {
        const part = raw.trim().replace(/^type\s+/, '')
        if (!part) continue
        const [imported, local] = part.split(/\s+as\s+/).map((s) => s.trim())
        if (imported) names.push({ imported, local: local || imported })
      }
    }
    if (!namedMatch || clause.split(/\{/)[0].trim()) {
      const def = clause.split(/\{/)[0].trim().replace(/^type\s+/, '')
      if (def && !def.startsWith('*')) {
        const local = def.replace(/\s+as\s+.*$/, '').trim()
        if (/^[A-Za-z_$][\w$]*$/.test(local)) names.push({ imported: 'default', local })
      }
    }
    imports.push({ typeOnly: Boolean(m[1]), specifier: m[3], names })
  }
  return imports
}

export function parseCommandsTs(text) {
  const fnRe = /export\s+(?:async\s+)?function\s+([A-Za-z_$][\w$]*)\s*\(/g
  const starts = []
  for (const m of text.matchAll(fnRe)) starts.push({ name: m[1], index: m.index })
  const known = new Set(starts.map((s) => s.name))
  const direct = new Map()
  const calls = new Map()
  for (let i = 0; i < starts.length; i += 1) {
    const from = starts[i].index
    const to = i + 1 < starts.length ? starts[i + 1].index : text.length
    const body = text.slice(from, to)
    const cmds = new Set()
    for (const m of body.matchAll(INVOKE_RE)) cmds.add(m[1])
    const called = new Set()
    for (const m of body.matchAll(/(?:^|[^\w$.])([A-Za-z_$][\w$]*)\s*\(/g)) {
      if (known.has(m[1]) && m[1] !== starts[i].name) called.add(m[1])
    }
    direct.set(starts[i].name, cmds)
    calls.set(starts[i].name, called)
  }
  // 闭包：函数调用同文件其他导出函数时并入其命令
  const resolved = new Map([...direct].map(([k, v]) => [k, new Set(v)]))
  for (let round = 0; round < 4; round += 1) {
    let changed = false
    for (const name of resolved.keys()) {
      for (const callee of calls.get(name) ?? []) {
        for (const cmd of resolved.get(callee) ?? []) {
          if (!resolved.get(name).has(cmd)) {
            resolved.get(name).add(cmd)
            changed = true
          }
        }
      }
    }
    if (!changed) break
  }
  return { functions: resolved }
}

function directInvokeCommands(text) {
  const cmds = new Set()
  for (const m of text.matchAll(INVOKE_RE)) cmds.add(m[1])
  return cmds
}

function resolveLocalImport(fromFile, specifier, fileSet) {
  let base
  if (specifier.startsWith('@/')) base = `src/${specifier.slice(2)}`
  else if (specifier.startsWith('./') || specifier.startsWith('../')) base = posix.normalize(posix.join(posix.dirname(fromFile), specifier))
  else return null
  base = base.split('?')[0]
  const candidates = [base, `${base}.ts`, `${base}.vue`, `${base}.js`, `${base}/index.ts`, `${base}/index.vue`]
  return candidates.find((c) => fileSet.has(c)) ?? null
}

/* ---------------- 命令注册表 ---------------- */

export function parseRegisteredCommands(libRsText) {
  const start = libRsText.indexOf('generate_handler!')
  if (start < 0) return []
  const open = libRsText.indexOf('[', start)
  if (open < 0) return []
  let depth = 0
  let end = -1
  for (let i = open; i < libRsText.length; i += 1) {
    if (libRsText[i] === '[') depth += 1
    else if (libRsText[i] === ']') {
      depth -= 1
      if (depth === 0) {
        end = i
        break
      }
    }
  }
  if (end < 0) return []
  const body = libRsText.slice(open + 1, end)
  const out = []
  for (const raw of body.split(',')) {
    const entry = raw.replace(/\/\/.*$/gm, '').trim()
    if (!entry) continue
    const clean = entry.replace(/^tauri::/, '')
    const parts = clean.split('::').map((s) => s.trim()).filter(Boolean)
    if (!parts.length) continue
    const name = parts[parts.length - 1]
    const module = parts.length > 1 ? parts[0] : '_root'
    if (/^[A-Za-z_][\w]*$/.test(name)) out.push({ name, module })
  }
  return out
}

/* ---------------- 台账构建 ---------------- */

function buildInventory() {
  const dict = parseI18nSource(readFileSync(tauriPath('src/languages/modules/zh.ts'), 'utf8'))
  const allSrc = walkSrc('src')
  const fileSet = new Set(allSrc)

  const commandsTsText = readFileSync(tauriPath('src/api/omp/commands.ts'), 'utf8')
  const commandsTs = parseCommandsTs(commandsTsText)
  const registered = parseRegisteredCommands(readFileSync(tauriPath('src-tauri/src/lib.rs'), 'utf8'))

  const fileData = new Map()
  for (const file of allSrc) {
    const text = readFileSync(tauriPath(file), 'utf8')
    const isVue = file.endsWith('.vue')
    const { script, template } = isVue ? scriptAndTemplate(text) : { script: text, template: '' }
    const imports = parseImports(text)
    fileData.set(file, { text, script, template, imports, isVue })
  }

  // 每文件直接命令
  const directCmds = new Map()
  for (const [file, data] of fileData) {
    const cmds = directInvokeCommands(data.text)
    for (const imp of data.imports) {
      if (imp.specifier !== '@/api/omp/commands') continue
      for (const { local } of imp.names) {
        if (!commandsTs.functions.has(local)) continue
        if (new RegExp(`\\b${local}\\s*\\(`).test(data.text)) {
          for (const c of commandsTs.functions.get(local)) cmds.add(c)
        }
      }
    }
    directCmds.set(file, cmds)
  }

  // 可达命令闭包
  const reachable = new Map([...fileData.keys()].map((f) => [f, new Set(directCmds.get(f) ?? [])]))
  const edges = new Map()
  for (const [file, data] of fileData) {
    const list = []
    for (const imp of data.imports) {
      if (imp.typeOnly) continue
      const target = resolveLocalImport(file, imp.specifier, fileSet)
      if (!target || target === file) continue
      list.push({ target, names: imp.names, isCommands: imp.specifier === '@/api/omp/commands' })
    }
    edges.set(file, list)
  }
  for (let round = 0; round < 30; round += 1) {
    let changed = false
    for (const [file, list] of edges) {
      const set = reachable.get(file)
      for (const edge of list) {
        const add = edge.isCommands
          ? edge.names.flatMap((n) => [...(commandsTs.functions.get(n.imported) ?? [])])
          : [...(reachable.get(edge.target) ?? [])]
        for (const c of add) {
          if (!set.has(c)) {
            set.add(c)
            changed = true
          }
        }
      }
    }
    if (!changed) break
  }

  const themeFiles = new Map()
  for (const theme of THEMES) {
    const listed = [...(theme.files ?? [])]
    for (const dir of theme.dirs ?? []) {
      for (const f of allSrc) if (f.startsWith(dir)) listed.push(f)
    }
    themeFiles.set(theme.id, [...new Set(listed)])
  }
  const themeByFile = new Map()
  for (const theme of THEMES) {
    for (const file of themeFiles.get(theme.id)) {
      if (!fileSet.has(file)) throw new Error(`主题 ${theme.id} 列出的文件不存在：${file}`)
      if (!themeByFile.has(file)) themeByFile.set(file, [])
      if (!themeByFile.get(file).includes(theme.id)) themeByFile.get(file).push(theme.id)
    }
  }

  const productionFiles = allSrc.filter((f) => !PRODUCTION_EXCLUDE.some((re) => re.test(f)))
  const supportFiles = productionFiles.filter((f) => SUPPORT_EXCLUDE.some((re) => re.test(f)))
  const functionalFiles = productionFiles.filter((f) => !SUPPORT_EXCLUDE.some((re) => re.test(f)))
  const unclassified = functionalFiles.filter((f) => !themeByFile.has(f))

  const files = {}
  const allKeys = new Set()
  let eventCount = 0
  let vModelCount = 0
  for (const file of [...themeByFile.keys()].sort()) {
    const data = fileData.get(file)
    const isVue = data.isVue
    const events = isVue ? extractEvents(data.text, dict) : []
    const vModels = isVue ? extractVModels(data.text) : []
    const labelKeys = collectI18nKeys(data.text).sort()
    for (const k of labelKeys) allKeys.add(k)
    eventCount += events.length
    vModelCount += vModels.length
    files[file] = {
      kind: isVue ? 'vue' : 'module',
      lines: data.text.split(/\r?\n/).length,
      themes: themeByFile.get(file),
      events,
      vModels,
      functions: extractFunctions(data.script),
      components: isVue ? importedComponents(data.template) : [],
      imports: edges.get(file).filter((e) => !e.isCommands).map((e) => e.target).sort(),
      directCommands: [...directCmds.get(file)].sort(),
      commands: [...reachable.get(file)].sort(),
      labelKeys,
    }
  }

  const frontendCommands = new Set()
  for (const cmds of directCmds.values()) for (const c of cmds) frontendCommands.add(c)
  const registeredNames = new Set(registered.map((r) => r.name))
  const registeredSet = [...registered]
  const unregistered = [...frontendCommands].filter((c) => !registeredNames.has(c)).sort()
  const unreferenced = registeredSet.filter((r) => !frontendCommands.has(r.name))
  const unreferencedByModule = new Map()
  for (const r of unreferenced) {
    if (!unreferencedByModule.has(r.module)) unreferencedByModule.set(r.module, [])
    unreferencedByModule.get(r.module).push(r.name)
  }

  const byModule = new Map()
  for (const r of registeredSet) {
    if (!byModule.has(r.module)) byModule.set(r.module, { module: r.module, registered: 0, referenced: 0, unreferenced: 0 })
    const row = byModule.get(r.module)
    row.registered += 1
    if (frontendCommands.has(r.name)) row.referenced += 1
    else row.unreferenced += 1
  }
  // 前端引用但未注册按模块前缀归组
  const unregisteredByModule = new Map()
  for (const name of unregistered) {
    const guess = registered.find((r) => name.startsWith(`${r.module}_`))?.module ?? (name.split('_')[0] || '_other')
    if (!unregisteredByModule.has(guess)) unregisteredByModule.set(guess, [])
    unregisteredByModule.get(guess).push(name)
  }

  return {
    schemaVersion: 1,
    generator: 'scripts/gen-gpui-feature-inventory.mjs',
    themes: THEMES.map((t) => ({ id: t.id, title: t.title, files: themeFiles.get(t.id) })),
    unclassified,
    summary: {
      productionSourceFiles: productionFiles.length,
      supportFiles: supportFiles.length,
      unclassifiedFiles: unclassified.length,
      themedFiles: Object.keys(files).length,
      vueFiles: Object.values(files).filter((f) => f.kind === 'vue').length,
      moduleFiles: Object.values(files).filter((f) => f.kind === 'module').length,
      templateEvents: eventCount,
      vModelBindings: vModelCount,
      i18nKeys: allKeys.size,
      registeredCommands: registeredSet.length,
      frontendCommands: frontendCommands.size,
      unreferencedCommands: unreferenced.length,
      unregisteredCommands: unregistered.length,
    },
    files,
    commands: {
      registered: registeredSet.map((r) => r.name).sort(),
      registeredByModule: [...byModule.values()].sort((a, b) => b.registered - a.registered),
      frontend: [...frontendCommands].sort(),
      unreferenced: unreferenced.map((r) => r.name).sort(),
      unreferencedByModule: Object.fromEntries([...unreferencedByModule].sort(([a], [b]) => a.localeCompare(b))),
      unregistered,
      unregisteredByModule: Object.fromEntries([...unregisteredByModule].sort(([a], [b]) => a.localeCompare(b))),
    },
  }
}

/* ---------------- 人工覆盖登记 ---------------- */

function loadStatus() {
  const full = repoPath(STATUS_FILE)
  if (!existsSync(full)) return { schemaVersion: 1, files: {} }
  return JSON.parse(readFileSync(full, 'utf8'))
}

export function validateStatus(status, inventory) {
  const errors = []
  if (inventory.unclassified?.length) {
    errors.push(`有 ${inventory.unclassified.length} 个功能文件未归入任何主题（请加入 THEMES 或 SUPPORT_EXCLUDE）：\n  ${inventory.unclassified.join('\n  ')}`)
  }
  const entries = status.files ?? {}
  const themedFiles = Object.keys(inventory.files)
  const missing = themedFiles.filter((f) => !entries[f])
  if (missing.length) errors.push(`缺少覆盖登记（${missing.length} 个）：\n  ${missing.join('\n  ')}`)
  for (const [file, entry] of Object.entries(entries)) {
    if (!inventory.files[file]) {
      errors.push(`登记了不在本轮主题范围内的文件：${file}`)
      continue
    }
    if (!STATUSES.includes(entry.status)) errors.push(`${file}: status 非法（${entry.status}）`)
    for (const gpui of entry.gpui ?? []) {
      if (!existsSync(repoPath(gpui))) errors.push(`${file}: GPUI 落点不存在：${gpui}`)
    }
  }
  return errors
}

function initStatus(inventory) {
  const status = loadStatus()
  status.schemaVersion = 1
  status.files = status.files ?? {}
  let added = 0
  for (const file of Object.keys(inventory.files)) {
    if (status.files[file]) continue
    status.files[file] = { status: 'todo', gpui: [], note: '' }
    added += 1
  }
  status.files = Object.fromEntries(Object.entries(status.files).sort(([a], [b]) => a.localeCompare(b)))
  writeFileSync(repoPath(STATUS_FILE), `${JSON.stringify(status, null, 2)}\n`)
  return added
}

/* ---------------- Markdown 渲染 ---------------- */

function renderMarkdown(inventory, status) {
  const s = inventory.summary
  const entries = status.files ?? {}
  const statusCounts = Object.fromEntries(STATUSES.map((k) => [k, 0]))
  for (const file of Object.keys(inventory.files)) {
    const st = entries[file]?.status ?? 'todo'
    statusCounts[st] = (statusCounts[st] ?? 0) + 1
  }
  const lines = []
  const push = (...xs) => lines.push(...xs)
  push(
    '# 20 · GPUI 复刻功能台账（Tauri → GPUI）',
    '',
    '> 由 `scripts/gen-gpui-feature-inventory.mjs` 从 Tauri 源码静态生成，**勿手改**。',
    '> 重新生成：`node scripts/gen-gpui-feature-inventory.mjs`；校验是否过期：`--check`。',
    '> 机器数据：`docs/gpui-inventory.json`；人工覆盖登记：`docs/gpui-feature-status.json`（主题文件必须登记，`--check` 会拦住漏登记）。',
    '> 看单个文件交互明细：`node scripts/gen-gpui-feature-inventory.mjs --file <路径>`。',
    '',
    '## 1. 概览',
    '',
    '| 项 | 数量 |',
    '| --- | ---: |',
    `| Tauri 生产源码文件（src，排除演示页） | ${s.productionSourceFiles} |`,
    `| 非功能支撑文件（排除） | ${s.supportFiles} |`,
    `| 未归入主题的功能文件（必须为 0） | ${s.unclassifiedFiles} |`,
    `| 本轮主题涉及文件（去重） | ${s.themedFiles}（Vue ${s.vueFiles} / TS 模块 ${s.moduleFiles}） |`,
    `| 模板交互点（@click / @change / @keydown 等） | ${s.templateEvents} |`,
    `| 模板 v-model 绑定 | ${s.vModelBindings} |`,
    `| 文件内引用的 i18n 文案键（去重） | ${s.i18nKeys} |`,
    `| Tauri 注册命令（src-tauri/src/lib.rs） | ${s.registeredCommands} |`,
    `| 前端可达命令（src 内 invokeCommand / commands.ts 调用） | ${s.frontendCommands} |`,
    `| 注册但前端未引用 | ${s.unreferencedCommands} |`,
    `| 前端引用但 Rust 未注册 | ${s.unregisteredCommands} |`,
    '',
    'GPUI 覆盖登记（`docs/gpui-feature-status.json`）：',
    '',
    '| 状态 | 文件数 |',
    '| --- | ---: |',
    ...STATUSES.map((k) => `| ${STATUS_LABEL[k]}（\`${k}\`） | ${statusCounts[k]} |`),
    '',
  )

  for (const theme of inventory.themes) {
    const themeFiles = [...new Set(theme.files)]
    push(`## 2.${inventory.themes.indexOf(theme) + 1} ${theme.title}`, '')
    push('| 文件 | 行数 | 交互点 | 直接命令 | 可达命令 | GPUI 落点 | 状态 | 说明 |', '| --- | ---: | ---: | --- | ---: | --- | --- | --- |')
    for (const file of themeFiles) {
      const f = inventory.files[file]
      if (!f) continue
      const st = entries[file] ?? { status: 'todo', gpui: [], note: '' }
      const direct = f.directCommands.length ? f.directCommands.map((c) => `\`${c}\``).join(' ') : '—'
      const gpui = (st.gpui ?? []).length ? st.gpui.map((p) => `\`${p}\``).join(' ') : '—'
      const note = (st.note ?? '').replace(/\|/g, '\\|').replace(/\n/g, ' ')
      push(`| \`${file}\` | ${f.lines} | ${f.events.length} | ${direct} | ${f.commands.length} | ${gpui} | ${STATUS_LABEL[st.status] ?? st.status} | ${note || '—'} |`)
    }
    push('')
  }

  push('## 3. 主题文件交互点全量清单', '', '> 每个文件只列一次（按路径排序）；行号指向 `src/` 下文件。', '')
  for (const file of Object.keys(inventory.files)) {
    const f = inventory.files[file]
    push(`<details>`, `<summary><code>${file}</code> · ${f.events.length} 个交互点 · ${(f.vModels ?? []).length} 个 v-model · ${f.functions.length} 个函数 · 主题 ${f.themes.join('/') || '—'}</summary>`, '')
    if (f.kind === 'module') {
      push(`- 导出/顶层函数：${f.functions.length ? f.functions.map((x) => `\`${x}\``).join(' ') : '—'}`)
      push(`- 直接命令：${f.directCommands.length ? f.directCommands.map((x) => `\`${x}\``).join(' ') : '—'}`)
    } else if (f.events.length) {
      for (const e of f.events) {
        const label = e.label ? `${e.label}${e.key ? `（${e.key}）` : ''}` : '（无文案）'
        push(`- L${e.line} \`${e.event}\` <${e.tag}> ${label} → \`${e.handler || '（空）'}\``)
      }
    } else {
      push('- 模板无交互点（纯展示组件）')
    }
    for (const m of f.vModels ?? []) {
      push(`- L${m.line} \`${m.attr}\` <${m.tag}> → \`${m.expression || '（空）'}\``)
    }
    if (f.directCommands.length && f.kind === 'vue') {
      push(`- 直接命令：${f.directCommands.map((x) => `\`${x}\``).join(' ')}`)
    }
    push(`- 可达命令数：${f.commands.length}`, `- 引用文案键数：${f.labelKeys.length}`, '', '</details>', '')
  }

  push('## 4. 后端命令对照', '')
  push('### 4.1 按 Tauri 模块汇总', '', '| 模块 | 注册 | 前端引用 | 前端未引用 |', '| --- | ---: | ---: | ---: |')
  for (const row of inventory.commands.registeredByModule) {
    push(`| \`${row.module}\` | ${row.registered} | ${row.referenced} | ${row.unreferenced} |`)
  }
  push('')
  push('### 4.2 前端引用但 Rust 未注册', '')
  if (!inventory.commands.unregistered.length) push('- 无')
  else {
    for (const [mod, names] of Object.entries(inventory.commands.unregisteredByModule)) {
      push(`- **${mod}**（${names.length}）：${names.map((n) => `\`${n}\``).join(' ')}`)
    }
  }
  push('')
  push('### 4.3 注册但前端未引用的命令', '', '> 仅表示在 `src/` 的静态 import/invokeCommand 扫描里没有入口；可能经 Rust 内部或事件间接使用，逐一判定时再核实。', '')
  for (const [mod, names] of Object.entries(inventory.commands.unreferencedByModule)) {
    push(`- **${mod}**（${names.length}）：${names.map((n) => `\`${n}\``).join(' ')}`)
  }
  push('')
  push('## 5. 使用规则', '',
    '- 台账只是**覆盖清单**：`docs/20` 证明每个文件/交互点/命令都被看见；语义级「元素顺序、条件、结果、持久化键」以主题行为基线为准（主页+侧栏：`docs/18`，新建会话：`docs/21`，会话界面：`docs/22`，方法：`docs/23`）。',
    '- Tauri 源码改动后 `--check` 会失败：请先重新生成本台账，再核对新增交互点，同时更新主题基线与 `docs/gpui-feature-status.json` 的覆盖状态。',
    '- `gpui` 列是人工登记（文件级），不是自动推断；GPUI 是否真的实现了某交互点，仍以逐条验收与影子比对为准。',
    '- 直接命令 = 该文件 import 的 `@/api/omp/commands` 函数被调用时触发的命令 + 文件内直接 `invokeCommand`；可达命令 = 沿本地 import 图闭包（近似能力面，含间接依赖）。',
    '- 主题分 8 块：主页 / 新建会话 / 左侧菜单 / 会话界面 / 设置中心 / 独立窗口 / 业务服务与配置 / 壳层与移动端；`services` 主题按目录前缀纳入 services/config/stores/composables。',
    '- 非功能支撑文件（utils / types / api / styles / icons / languages / directives / routers 与 ECharts / MyUI / KLine / grid-utils 基础包装）列入 `SUPPORT_EXCLUDE`，不单独作为功能点验收；生产文件必须被主题或支撑排除覆盖，未归入主题的功能文件必须为 0，`--check` 会拦住。',
    '- 模板 v-model 绑定单独统计（不计入事件数）；事件抽取口径仍为 `@xxx` / `v-on:xxx`。',
    '')
  return `${lines.join('\n').replace(/\n{3,}/g, '\n\n')}\n`
}

/* ---------------- 单文件明细 ---------------- */

function printFileDetail(inventory, file) {
  const normalized = file.replace(/\\/g, '/').replace(/^\.\//, '')
  const f = inventory.files[normalized]
  if (!f) {
    console.error(`不在主题文件清单中：${normalized}`)
    process.exitCode = 1
    return
  }
  console.log(`${normalized}  (${f.lines} 行, 主题 ${f.themes.join(', ')})`)
  console.log(`函数(${f.functions.length}): ${f.functions.join(', ') || '—'}`)
  console.log(`直接命令(${f.directCommands.length}): ${f.directCommands.join(', ') || '—'}`)
  console.log(`可达命令(${f.commands.length}): ${f.commands.join(', ') || '—'}`)
  console.log(`交互点(${f.events.length}):`)
  for (const e of f.events) {
    console.log(`  L${e.line} ${e.event} <${e.tag}> ${e.label || ''}${e.key ? ` [${e.key}]` : ''} -> ${e.handler || '(空)'}`)
  }
  console.log(`v-model(${(f.vModels ?? []).length}):`)
  for (const m of f.vModels ?? []) {
    console.log(`  L${m.line} ${m.attr} <${m.tag}> -> ${m.expression || '(空)'}`)
  }
}

/* ---------------- CLI ---------------- */

function main() {
  const args = process.argv.slice(2)
  const rootIdx = args.indexOf('--tauri-root')
  if (rootIdx >= 0) {
    if (!args[rootIdx + 1]) {
      console.error('--tauri-root 缺少目录参数')
      process.exitCode = 1
      return
    }
    tauriRoot = args[rootIdx + 1]
  }
  if (!existsSync(tauriPath('src')) || !existsSync(tauriPath('src-tauri/src/lib.rs'))) {
    console.error(`Tauri 源码目录不存在或不完整：${tauriRoot}（需包含 src/ 与 src-tauri/src/lib.rs）`)
    process.exitCode = 1
    return
  }
  const inventory = buildInventory()
  const jsonText = `${JSON.stringify(inventory, null, 2)}\n`
  const status = loadStatus()
  const mdText = renderMarkdown(inventory, status)

  if (args.includes('--init-status')) {
    const added = initStatus(inventory)
    console.log(`覆盖登记已补齐：新增 ${added} 条 todo，写入 ${STATUS_FILE}`)
    if (!args.includes('--file')) return
  }

  if (args.includes('--file')) {
    const idx = args.indexOf('--file')
    printFileDetail(inventory, args[idx + 1] ?? '')
    return
  }

  if (args.includes('--check')) {
    const problems = []
    const currentJson = existsSync(repoPath(OUT_JSON)) ? readFileSync(repoPath(OUT_JSON), 'utf8') : ''
    const currentMd = existsSync(repoPath(OUT_MD)) ? readFileSync(repoPath(OUT_MD), 'utf8') : ''
    if (currentJson !== jsonText) problems.push(`${OUT_JSON} 与源码不同步`)
    if (currentMd !== mdText) problems.push(`${OUT_MD} 与源码不同步`)
    problems.push(...validateStatus(status, inventory))
    if (problems.length) {
      console.error(`台账校验失败：\n- ${problems.join('\n- ')}\n\n请运行 node scripts/gen-gpui-feature-inventory.mjs 重新生成，并补齐 ${STATUS_FILE} 的覆盖登记。`)
      process.exitCode = 1
      return
    }
    console.log(`台账与源码同步：${inventory.summary.themedFiles} 个主题文件 / ${inventory.summary.templateEvents} 个交互点 / ${inventory.summary.vModelBindings} 个 v-model / ${inventory.summary.unclassifiedFiles} 个未分类 / ${inventory.summary.registeredCommands} 条注册命令 / ${inventory.summary.frontendCommands} 条前端可达命令。`)
    return
  }

  writeFileSync(repoPath(OUT_JSON), jsonText)
  writeFileSync(repoPath(OUT_MD), mdText)
  console.log(`已生成 ${OUT_JSON} 与 ${OUT_MD}：`)
  console.log(`  主题文件 ${inventory.summary.themedFiles} / 交互点 ${inventory.summary.templateEvents} / 注册命令 ${inventory.summary.registeredCommands} / 前端可达 ${inventory.summary.frontendCommands}`)
  const errors = validateStatus(status, inventory)
  if (errors.length) {
    console.warn(`注意：${STATUS_FILE} 覆盖登记还有问题（--check 会失败）：\n- ${errors.join('\n- ')}`)
  }
}

const isEntry = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)
if (isEntry) main()
