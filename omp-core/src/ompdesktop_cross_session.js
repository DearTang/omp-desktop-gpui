/**
 * ompDesktop 跨项目会话协作扩展（由桌面端经 `--extension=<绝对路径>` 自动挂载）。
 * 仅使用 loopback + 进程级 Bearer Token；项目白名单由宿主强校验。
 */
const URL_ENV = 'OMP_DESKTOP_CROSS_SESSION_URL'
const TOKEN_ENV = 'OMP_DESKTOP_CROSS_SESSION_TOKEN'
const SOURCE_TAB_ENV = 'OMP_DESKTOP_CROSS_SESSION_TAB'
const DEPTH_ENV = 'OMP_DESKTOP_CROSS_SESSION_DEPTH'
const MAX_DEPTH_ENV = 'OMP_DESKTOP_CROSS_SESSION_MAX_DEPTH'

function readEnv(key) {
  try {
    return String(globalThis.process?.env?.[key] ?? '').trim()
  } catch {
    return ''
  }
}

function parseIntEnv(key, fallback) {
  const raw = readEnv(key)
  if (!raw) return fallback
  const n = Number.parseInt(raw, 10)
  return Number.isFinite(n) ? n : fallback
}

async function callBridge(baseUrl, token, path, method, body, signal) {
  const res = await fetch(`${baseUrl}${path}`, {
    method,
    headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal,
  })
  const text = await res.text()
  let parsed = null
  try {
    parsed = text ? JSON.parse(text) : {}
  } catch {
    parsed = { error: text || `HTTP ${res.status}` }
  }
  if (!res.ok) {
    throw new Error((parsed && typeof parsed.error === 'string' && parsed.error) || `HTTP ${res.status}`)
  }
  return parsed
}

function sessionModelSelector(ctx) {
  const provider = typeof ctx?.model?.provider === 'string' ? ctx.model.provider.trim() : ''
  const id = typeof ctx?.model?.id === 'string' ? ctx.model.id.trim() : ''
  if (!provider || !id) {
    throw new Error('Cannot start cross-project session: the current session model is unavailable; switch to a model and retry.')
  }
  return `${provider}/${id}`
}

function sessionThinkingLevel(pi, ctx) {
  try {
    if (typeof pi?.getThinkingLevel === 'function') {
      const level = pi.getThinkingLevel()
      if (typeof level === 'string' && level.trim()) return level.trim()
    }
  } catch {
    // 读取失败按未指定处理。
  }
  return typeof ctx?.thinkingLevel === 'string' ? ctx.thinkingLevel.trim() : ''
}

function sessionStateLabel(session) {
  if (session.busy) return 'running'
  if (session.exited) return 'exited'
  return 'idle'
}

function formatTurnSummary(data) {
  const lines = [`sessionId: ${data.sessionId ?? ''}`]
  if (data.projectPath) lines.push(`projectPath: ${data.projectPath}`)
  lines.push(`status: ${data.status ?? 'unknown'}`)
  if (data.sessionFile) lines.push(`sessionFile: ${data.sessionFile}`)
  if (Array.isArray(data.changedFiles) && data.changedFiles.length > 0) {
    lines.push(`changedFiles:\n${data.changedFiles.map((file) => `- ${file}`).join('\n')}`)
  }
  if (data.error) lines.push(`error: ${data.error}`)
  if (data.reply) lines.push(`\n--- reply ---\n${data.reply}`)
  return lines.join('\n')
}

export default function crossSessionExtension(pi) {
  const baseUrl = readEnv(URL_ENV).replace(/\/+$/, '')
  const token = readEnv(TOKEN_ENV)
  const sourceTabId = readEnv(SOURCE_TAB_ENV)
  const depth = parseIntEnv(DEPTH_ENV, 0)
  const maxDepth = parseIntEnv(MAX_DEPTH_ENV, 1)
  if (!baseUrl || !token || depth >= maxDepth) return
  const z = pi && pi.zod
  if (!z || typeof pi.registerTool !== 'function') return

  pi.registerTool({
    name: 'cross_session_list_projects',
    label: 'List Registered Projects & Cross Sessions',
    description: 'List registered local projects and active cross-project sessions. Call this first to find the exact path of another project.',
    parameters: z.object({}),
    approval: 'read',
    async execute(_toolCallId, _params, signal) {
      const data = await callBridge(baseUrl, token, '/projects', 'GET', undefined, signal)
      const projects = Array.isArray(data.projects) ? data.projects : []
      const sessions = Array.isArray(data.sessions) ? data.sessions : []
      const parts = [projects.length
        ? `Registered projects (${projects.length}):\n${projects.map((p) => `- ${p.name || p.path}: ${p.path}`).join('\n')}`
        : 'No registered projects found in ompDesktop.']
      if (sessions.length) {
        parts.push(`\nActive cross-project sessions (${sessions.length}):\n${sessions
          .map((s) => `- ${s.sessionId} [${sessionStateLabel(s)}] ${s.title || ''} (${s.projectPath})`)
          .join('\n')}`)
      }
      return { content: [{ type: 'text', text: parts.join('\n') }], details: data }
    },
  })

  pi.registerTool({
    name: 'cross_session_start',
    label: 'Start Cross-Project Session',
    description: 'Start a visible session in another registered project and wait for its reply. Keep sessionId for follow-up turns.',
    parameters: z.object({
      projectPath: z.string().min(1).describe('Exact absolute path of a registered project.'),
      message: z.string().optional().describe('Initial task instruction.'),
      title: z.string().optional().describe('Short session title.'),
      timeoutSec: z.number().int().min(10).max(1800).optional(),
    }),
    approval: 'exec',
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const data = await callBridge(baseUrl, token, '/sessions/start', 'POST', {
        projectPath: params.projectPath,
        message: params.message ?? '',
        title: params.title ?? '',
        model: sessionModelSelector(ctx),
        thinkingLevel: sessionThinkingLevel(pi, ctx),
        timeoutSec: params.timeoutSec,
        sourceTabId,
        depth,
      }, signal)
      return { content: [{ type: 'text', text: formatTurnSummary(data) }], details: data }
    },
  })

  pi.registerTool({
    name: 'cross_session_send',
    label: 'Send Follow-up to Cross-Project Session',
    description: 'Send a follow-up instruction to an existing cross-project session, preserving context, and wait for its reply.',
    parameters: z.object({
      sessionId: z.string().min(1),
      message: z.string().min(1),
      timeoutSec: z.number().int().min(10).max(1800).optional(),
    }),
    approval: 'exec',
    async execute(_toolCallId, params, signal) {
      const data = await callBridge(baseUrl, token, '/sessions/send', 'POST', {
        sessionId: params.sessionId, message: params.message,
        timeoutSec: params.timeoutSec, sourceTabId, depth,
      }, signal)
      return { content: [{ type: 'text', text: formatTurnSummary(data) }], details: data }
    },
  })

  pi.registerTool({
    name: 'cross_session_close',
    label: 'Close Cross-Project Session',
    description: 'Gracefully stop a cross-project session after collaboration and verification are complete.',
    parameters: z.object({ sessionId: z.string().min(1) }),
    approval: 'write',
    async execute(_toolCallId, params, signal) {
      const data = await callBridge(baseUrl, token, '/sessions/close', 'POST', { sessionId: params.sessionId }, signal)
      return { content: [{ type: 'text', text: data.closed
        ? `Closed cross-project session ${params.sessionId}.`
        : `Cross-project session ${params.sessionId} was already closed.` }], details: data }
    },
  })
}
