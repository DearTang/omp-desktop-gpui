#!/usr/bin/env node
/**
 * UI 浮层与滚动门禁：
 * - 禁止裸 `overflow_y_scroll()` / `overflow_x_scroll()` / `overflow_scroll()`，
 *   必须走 `overflow_y_scrollbar()` 或带 `thin_scrollbar` 的 `overlay::scroll_area`。
 * - 禁止在 `MyDialog` 调用点写死 `body_max_height(<数字>)`，改用视口自适应。
 *
 * 例外文件是手动挂了 `thin_scrollbar` 的合规滚动容器。
 */
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')

/** 手动挂 thin_scrollbar 的合规滚动容器文件（按 basename）。 */
export const SCROLL_EXEMPT = new Set([
  'overlay.rs',
  'task_hud.rs',
  'compact_menu.rs',
  'command_palette.rs',
  'sidebar_view.rs',
])

const BARE_SCROLL = /\.(?:overflow_y_scroll|overflow_x_scroll|overflow_scroll)\(\)/g
const FIXED_DIALOG_HEIGHT = /\.body_max_height\(\s*\d+(?:\.\d+)?\s*\)/g

export function scanSource(fileName, text) {
  const issues = []
  if (!SCROLL_EXEMPT.has(fileName)) {
    for (const match of text.matchAll(BARE_SCROLL)) {
      issues.push({
        rule: 'bare-scroll',
        detail: `裸 ${match[0]}，改用 overflow_y_scrollbar() 或 overlay::scroll_area`,
      })
    }
  }
  for (const match of text.matchAll(FIXED_DIALOG_HEIGHT)) {
    issues.push({
      rule: 'fixed-dialog-height',
      detail: `固定弹窗高度 ${match[0]}，改用 MyDialog 默认视口上限或 overlay_content_height`,
    })
  }
  return issues
}

export function scanDir(dir) {
  const out = []
  for (const name of readdirSync(dir)) {
    const full = join(dir, name)
    if (statSync(full).isDirectory()) {
      out.push(...scanDir(full))
      continue
    }
    if (!name.endsWith('.rs')) continue
    const text = readFileSync(full, 'utf8')
    for (const issue of scanSource(name, text)) {
      out.push({ file: relative(ROOT, full), ...issue })
    }
  }
  return out
}

function main() {
  const issues = scanDir(join(ROOT, 'desktop-gpui/src'))
  if (issues.length === 0) {
    console.log('UI scroll gate: ok')
    return
  }
  for (const issue of issues) {
    console.error(`${issue.file}: [${issue.rule}] ${issue.detail}`)
  }
  console.error(`UI scroll gate: ${issues.length} violation(s)`)
  process.exitCode = 1
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main()
}
