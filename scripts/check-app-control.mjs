#!/usr/bin/env node
/**
 * GPUI 应用控制层门禁：能力目录、执行/测试覆盖、界面写入收口、生成文档与台账登记。
 *
 * 用法：
 *   node scripts/check-app-control.mjs          校验
 *   node scripts/check-app-control.mjs --write  按能力目录重写 docs/app-control/capabilities.md
 */
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const CATALOG = 'docs/app-control/capabilities.json'
const MARKDOWN = 'docs/app-control/capabilities.md'
const CONTRACT = 'docs/25-app-control-contract.md'
const ACCESS = new Set(['read', 'write', 'admin'])
const EXECUTIONS = new Set(['sync', 'job'])
const EXPECTED_NEW = [
  'control.capabilities',
  'control.status',
  'control.audit.list',
  'control.jobs.list',
  'control.jobs.get',
  'control.jobs.cancel',
  'control.batch',
  'control.trash.list',
  'control.trash.restore',
  'control.trash.purge',
  'models.providers.list',
  'models.providers.get',
  'models.providers.save',
  'models.providers.delete',
  'models.providers.set_enabled',
  'models.providers.reorder',
  'schedules.list',
  'schedules.save',
  'schedules.delete',
  'schedules.set_enabled',
  'schedules.run',
  'idle_tasks.save',
  'idle_tasks.delete',
  'idle_tasks.run',
  'flows.list',
  'flows.save',
  'flows.delete',
  'apps.open_url',
]
const UI_FILES_EXEMPT = new Set(['control.rs', 'management.rs', 'app_ui_actions.rs'])
const BANNED_UI_WRITES = [
  /model_catalog::(?:save_provider|delete_provider|set_provider_enabled|reorder_providers)\s*\(/g,
  /management::(?:upsert_schedule|remove_schedule|set_schedule_enabled|run_schedule_now)\s*\(/g,
  /management::(?:upsert_idle_task|remove_idle_task|run_idle_task_now)\s*\(/g,
  /flow_library::(?:save_workflow|delete_workflow_file|delete_workflow_in)\s*\(/g,
]
const TEST_FILES = [
  'omp-core/src/control.rs',
  'omp-core/src/control_http.rs',
  'omp-core/src/control_store.rs',
  'omp-core/src/app_control.rs',
  'desktop-gpui/src/control.rs',
  'desktop-gpui/src/app_control_dialog.rs',
]

function read(root, path) {
  return readFileSync(join(root, path), 'utf8')
}

function isText(value) {
  return typeof value === 'string' && value.trim().length > 0
}

export function parseAppUiActions(source) {
  const match = /pub const APP_UI_ACTIONS:\s*\[&str;\s*\d+\]\s*=\s*\[([\s\S]*?)\];/.exec(source)
  if (!match) return []
  return [...match[1].matchAll(/"([^"]+)"/g)].map((item) => item[1])
}

export function stripTests(source) {
  const index = source.search(/#\[cfg\(test\)\]\s*mod tests\s*\{/)
  return index < 0 ? source : source.slice(0, index)
}

export function validateCatalog(catalog, legacy) {
  const errors = []
  if (!Array.isArray(catalog)) return ['能力目录必须是数组']
  const legacySet = new Set(legacy)
  const seen = new Set()
  for (const item of catalog) {
    const name = item?.name
    if (!isText(name)) {
      errors.push('能力缺少 name')
      continue
    }
    if (seen.has(name)) errors.push(`能力重复：${name}`)
    seen.add(name)
    if (!isText(item.summary)) errors.push(`${name} 缺少 summary`)
    if (!ACCESS.has(item.access)) errors.push(`${name} access 非法：${item.access}`)
    if (typeof item.confirmation !== 'boolean') errors.push(`${name} 缺少 confirmation`)
    if (typeof item.available !== 'boolean') errors.push(`${name} 缺少 available`)
    if (!EXECUTIONS.has(item.execution)) errors.push(`${name} execution 非法：${item.execution}`)
    if (!isText(item.result)) errors.push(`${name} 缺少 result`)
    if (!item.example || typeof item.example !== 'object' || Array.isArray(item.example)) {
      errors.push(`${name} 缺少 example 对象`)
    }
    if (!Array.isArray(item.params)) {
      errors.push(`${name} 缺少 params 数组`)
    } else {
      const params = new Set()
      for (const param of item.params) {
        if (!isText(param?.name) || !isText(param?.kind) || !isText(param?.description)) {
          errors.push(`${name} 参数字段不完整`)
          continue
        }
        if (params.has(param.name)) errors.push(`${name} 参数重复：${param.name}`)
        params.add(param.name)
        if (typeof param.required !== 'boolean' || typeof param.sensitive !== 'boolean') {
          errors.push(`${name} 参数 ${param.name} 缺少 required/sensitive`)
        }
      }
    }
    if (item.available) {
      if (item.unavailableReason) errors.push(`${name} 可用但带 unavailableReason`)
    } else if (!isText(item.unavailableReason)) {
      errors.push(`${name} 不可用但缺少 unavailableReason`)
    }
    if (item.confirmation && item.access !== 'admin') {
      errors.push(`${name} 需确认但权限不是 admin`)
    }
    if (item.execution === 'job' && item.result && !/作业|job/i.test(item.result)) {
      errors.push(`${name} 为作业能力但 result 未说明作业号`)
    }
  }
  for (const name of legacy) {
    if (!seen.has(name)) errors.push(`缺少既有能力：${name}`)
  }
  for (const name of EXPECTED_NEW) {
    const item = catalog.find((entry) => entry.name === name)
    if (!item) errors.push(`缺少新能力：${name}`)
    else if (!item.available) errors.push(`新能力必须可用：${name}`)
  }
  const extra = catalog.filter((item) => !legacySet.has(item.name) && !EXPECTED_NEW.includes(item.name))
  for (const item of extra) errors.push(`未登记的新能力：${item.name}`)
  return errors
}

export function renderMarkdown(catalog) {
  const lines = [
    '# GPUI 应用控制能力目录',
    '',
    '> 由 `scripts/check-app-control.mjs --write` 从 `docs/app-control/capabilities.json` 生成，请勿手改。',
    '',
    '| 能力 | 权限 | 确认 | 执行 | 状态 | 参数 | 返回 | 说明 |',
    '|---|---|---|---|---|---|---|---|',
  ]
  for (const item of catalog) {
    const params = item.params.length
      ? item.params
          .map((param) => `${param.name}:${param.kind}${param.required ? '*' : ''}${param.sensitive ? '(敏感)' : ''}`)
          .join(', ')
      : '—'
    const status = item.available ? '可用' : `不可用：${item.unavailableReason}`
    const escape = (value) => String(value).replaceAll('|', '\\|').replaceAll('\n', ' ')
    lines.push(
      `| \`${item.name}\` | ${item.access} | ${item.confirmation ? '是' : '否'} | ${item.execution} | ${escape(status)} | ${escape(params)} | ${escape(item.result)} | ${escape(item.summary)} |`,
    )
  }
  lines.push('', '参数列中 `*` 表示必填，`(敏感)` 表示可经 `--stdin-secret` 传入且不会回显或写入明文审计。', '')
  return lines.join('\n')
}

export function scanUiDirectWrites(root) {
  const errors = []
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name)
      if (entry.isDirectory()) {
        walk(path)
        continue
      }
      if (!entry.name.endsWith('.rs') || UI_FILES_EXEMPT.has(entry.name)) continue
      // 独立测试文件（#[cfg(test)] #[path] mod tests*;）不是生产 UI 代码。
      if (/_tests(_[a-z]+)?\.rs$/.test(entry.name)) continue
      const source = stripTests(readFileSync(path, 'utf8'))
      for (const pattern of BANNED_UI_WRITES) {
        pattern.lastIndex = 0
        let match
        // 逐处收集全部命中：只报第一处会漏掉同一文件里的其它违规写调用。
        while ((match = pattern.exec(source)) !== null) {
          const line = source.slice(0, match.index).split('\n').length
          const lines = source.split('\n')
          const lineText = `${lines[line - 2] ?? ''}\n${lines[line - 1] ?? ''}`
          // 明确标注的兜底路径（如损坏文件无法经能力目录定位）允许直接写（注释可写在上一行或同行）。
          if (lineText.includes('control-gate-ignore')) continue
          errors.push(`${relative(root, path).replaceAll('\\', '/')}:${line} 直接调用受管控写 API：${match[0].replace(/\s*\($/, '')}`)
        }
      }
    }
  }
  walk(join(root, 'desktop-gpui', 'src'))
  return errors
}

export function validateExecutionAndTests(root, catalog, legacy) {
  const errors = []
  const legacySet = new Set(legacy)
  const controlSource = read(root, 'desktop-gpui/src/control.rs')
  const actionsSource = read(root, 'desktop-gpui/src/app_ui_actions.rs')
  const testSource = TEST_FILES.filter((path) => existsSync(join(root, path)))
    .map((path) => read(root, path))
    .join('\n')
  for (const item of catalog) {
    if (!item.available) continue
    if (legacySet.has(item.name)) {
      if (!actionsSource.includes(`"${item.name}"`)) {
        errors.push(`既有能力缺少动作分发入口：${item.name}`)
      }
    } else if (!controlSource.includes(`"${item.name}"`)) {
      errors.push(`能力缺少执行入口：${item.name}`)
    }
    if (!legacySet.has(item.name) && !testSource.includes(`"${item.name}"`)) {
      errors.push(`能力缺少测试引用：${item.name}`)
    }
  }
  return errors
}

export function validateDocsAndLedger(root, catalog) {
  const errors = []
  if (!existsSync(join(root, CONTRACT))) {
    errors.push(`缺少契约文档：${CONTRACT}`)
  } else {
    const contract = read(root, CONTRACT)
    for (const needle of ['127.0.0.1', 'Bearer', 'control.batch', 'control.jobs', 'control.trash', 'stdin-secret', 'check-app-control']) {
      if (!contract.includes(needle)) errors.push(`${CONTRACT} 缺少契约要点：${needle}`)
    }
  }
  const markdown = read(root, MARKDOWN)
  if (markdown !== renderMarkdown(catalog)) {
    errors.push(`${MARKDOWN} 与能力目录不一致，请运行 node scripts/check-app-control.mjs --write`)
  }
  const pkg = JSON.parse(read(root, 'package.json'))
  for (const script of ['control:check', 'control:test']) {
    if (!pkg.scripts?.[script]) errors.push(`package.json 缺少脚本：${script}`)
  }
  const agents = read(root, 'AGENTS.md')
  if (!agents.includes('docs/25-app-control-contract.md')) {
    errors.push('AGENTS.md 缺少应用控制契约指针')
  }
  const method = read(root, 'docs/23-gpui-migration-method.md')
  if (!method.includes('25-app-control-contract.md')) {
    errors.push('docs/23 缺少应用控制契约指针')
  }
  const rpc = read(root, 'docs/24-rpc-compat.md')
  if (!rpc.includes('docs/25-app-control-contract.md')) {
    errors.push('docs/24 主窗动作宿主条目未更新到统一控制接口')
  }
  const status = JSON.parse(read(root, 'docs/gpui-feature-status.json'))
  for (const file of ['src/components/AppControlDialog.vue', 'src/views/settings/components/AppControlPanel.vue']) {
    const entry = status.files?.[file]
    if (!entry) {
      errors.push(`功能台账缺少 ${file}`)
      continue
    }
    if (!entry.gpui?.includes('desktop-gpui/src/control.rs')) {
      errors.push(`${file} 台账未登记 desktop-gpui/src/control.rs`)
    }
    if (!entry.gpui?.includes('omp-core/src/control_store.rs')) {
      errors.push(`${file} 台账未登记 omp-core/src/control_store.rs`)
    }
  }
  const qa = JSON.parse(read(root, 'docs/manual-qa.json'))
  const qaItems = [...(qa.pending ?? []), ...(qa.archived ?? [])]
  if (!qaItems.some((item) => item.id === 'QA-086' && /应用控制/.test(item.feature ?? ''))) {
    errors.push('docs/manual-qa.json 缺少 QA-086 应用控制接口真机验收项')
  }
  return errors
}

export function check(root = ROOT) {
  const errors = []
  const legacy = parseAppUiActions(read(root, 'omp-core/src/app_ui_actions.rs'))
  if (legacy.length !== 48) errors.push(`既有动作白名单应为 48 项，实际 ${legacy.length}`)
  const catalog = JSON.parse(read(root, CATALOG))
  errors.push(...validateCatalog(catalog, legacy))
  errors.push(...scanUiDirectWrites(root))
  errors.push(...validateExecutionAndTests(root, catalog, legacy))
  errors.push(...validateDocsAndLedger(root, catalog))
  return errors
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const root = ROOT
  if (process.argv.includes('--write')) {
    const catalog = JSON.parse(read(root, CATALOG))
    writeFileSync(join(root, MARKDOWN), renderMarkdown(catalog))
    console.log(`已生成 ${MARKDOWN}`)
  } else {
    const errors = check(root)
    if (errors.length) {
      for (const error of errors) console.error(`[app-control] ${error}`)
      process.exitCode = 1
    } else {
      console.log('[app-control] 能力目录、执行/测试覆盖、界面写入收口、生成文档与台账登记均通过')
    }
  }
}
