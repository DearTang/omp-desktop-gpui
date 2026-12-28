/**
 * OMP Desktop 应用控制扩展（宿主经 `--extension` 挂载到每个会话）。
 *
 * 宿主经环境变量 `OMP_DESKTOP_APP_CONTROL` 传入 JSON 设置
 * `{ enabled, writeEnabled, adminEnabled }`，经 `OMP_DESKTOP_APP_CONTROL_CWD` 传入会话工作目录。
 * 宿主侧 UI 请求经 `app_control::enqueue_ui_request` 入队，由主窗 AppControlDialog 处理：
 * `confirm` / `secret` / `activeSessions` / `uiAction`。
 *
 * 本扩展只负责校验宿主环境并保留挂载点；工具注册协议未随 Tauri 冻结源码提供，
 * 落地后在此注册 `app_control_*` 工具并回调宿主队列。
 */
const ENV_KEY = 'OMP_DESKTOP_APP_CONTROL'

export function readAppControlSettings(env) {
  const raw = env && env[ENV_KEY] ? env[ENV_KEY] : ''
  const fallback = { enabled: false, writeEnabled: false, adminEnabled: false }
  if (!raw) return fallback
  try {
    const parsed = JSON.parse(raw)
    return {
      enabled: parsed.enabled === true,
      writeEnabled: parsed.writeEnabled === true,
      adminEnabled: parsed.adminEnabled === true,
    }
  } catch (error) {
    console.warn('[ompdesktop] 应用控制环境变量解析失败', error)
    return fallback
  }
}

export default function appControlExtension(pi) {
  const settings = readAppControlSettings(process.env)
  if (!settings.enabled) return
  void pi
}
