/**
 * OMP Desktop 跨会话协作扩展（宿主经 `--extension` 挂载到顶层会话）。
 *
 * 宿主经环境变量 `OMP_DESKTOP_CROSS_SESSION` 传入 JSON 配置
 * `{ enabled, defaultMode, outputLanguage, projects: [{ path, name }] }`。
 * 会话需要其他项目上下文时由宿主队列与侧栏镜像处理（`cross_session::collect_local_projects`、
 * `cross-session://started`、`cross-session://awaiting-ui`）。
 */
const ENV_KEY = 'OMP_DESKTOP_CROSS_SESSION'

export function readCrossSessionConfig(env) {
  const raw = env && env[ENV_KEY] ? env[ENV_KEY] : ''
  const fallback = { enabled: false, defaultMode: 'default', outputLanguage: 'auto', projects: [] }
  if (!raw) return fallback
  try {
    const parsed = JSON.parse(raw)
    return {
      enabled: parsed.enabled === true,
      defaultMode: typeof parsed.defaultMode === 'string' ? parsed.defaultMode : 'default',
      outputLanguage: typeof parsed.outputLanguage === 'string' ? parsed.outputLanguage : 'auto',
      projects: Array.isArray(parsed.projects)
        ? parsed.projects
            .filter((item) => item && typeof item.path === 'string')
            .map((item) => ({ path: item.path, name: typeof item.name === 'string' ? item.name : '' }))
        : [],
    }
  } catch (error) {
    console.warn('[ompdesktop] 跨会话配置解析失败', error)
    return fallback
  }
}

export default function crossSessionExtension(pi) {
  const config = readCrossSessionConfig(process.env)
  if (!config.enabled) return
  void pi
}
