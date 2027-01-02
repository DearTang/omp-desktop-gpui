import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import {
  parseAppUiActions,
  renderMarkdown,
  scanUiDirectWrites,
  stripTests,
  validateCatalog,
} from './check-app-control.mjs'

const LEGACY = ['sessions.active.list', 'settings.get']
const NEW = [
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

function catalog() {
  return [
    ...LEGACY.map((name) => ({
      name,
      summary: '既有动作',
      access: 'read',
      confirmation: false,
      available: true,
      params: [],
      result: '结果',
      example: {},
      execution: 'sync',
    })),
    ...NEW.map((name) => ({
      name,
      summary: '新能力',
      access: 'read',
      confirmation: false,
      available: true,
      params: [],
      result: '结果',
      example: {},
      execution: 'sync',
    })),
  ]
}

test('parseAppUiActions 提取白名单字面量', () => {
  const source = 'pub const APP_UI_ACTIONS: [&str; 2] = [\n    "a.b",\n    "c.d",\n];'
  assert.deepEqual(parseAppUiActions(source), ['a.b', 'c.d'])
  assert.deepEqual(parseAppUiActions('nothing'), [])
})

test('validateCatalog 通过完整目录并拦住重复、缺字段与未登记新能力', () => {
  assert.deepEqual(validateCatalog(catalog(), LEGACY), [])
  const dup = catalog()
  dup.push({ ...dup[0] })
  assert.ok(validateCatalog(dup, LEGACY).some((error) => error.includes('能力重复')))
  const missing = catalog()
  missing[0] = { ...missing[0], result: '' }
  assert.ok(validateCatalog(missing, LEGACY).some((error) => error.includes('缺少 result')))
  const extra = catalog()
  extra.push({ ...extra[0], name: 'mystery.action' })
  assert.ok(validateCatalog(extra, LEGACY).some((error) => error.includes('未登记的新能力')))
})

test('renderMarkdown 输出参数、敏感标记与不可用原因', () => {
  const list = catalog()
  list[list.length - 1] = {
    ...list[list.length - 1],
    params: [{ name: 'provider.apiKey', kind: 'string', required: false, description: '密钥', sensitive: true }],
    result: '作业号（jobId）',
    execution: 'job',
  }
  list[0] = { ...list[0], available: false, unavailableReason: '尚未接通' }
  const markdown = renderMarkdown(list)
  assert.match(markdown, /provider\.apiKey:string\(敏感\)/)
  assert.match(markdown, /作业号（jobId）/)
  assert.match(markdown, /不可用：尚未接通/)
})

test('stripTests 忽略测试模块，scanUiDirectWrites 只拦界面直接写 API', () => {
  const source = 'fn save() { model_catalog::save_provider(dirs, p); }\n#[cfg(test)]\nmod tests {\n    fn t() { management::upsert_schedule(dirs, task); }\n}\n'
  assert.ok(!stripTests(source).includes('upsert_schedule'))
  const root = mkdtempSync(join(tmpdir(), 'app-control-check-'))
  try {
    mkdirSync(join(root, 'desktop-gpui', 'src', 'settings'), { recursive: true })
    writeFileSync(join(root, 'desktop-gpui', 'src', 'panel.rs'), 'fn run() { crate::management::run_schedule_now(&dirs, &id); }\n')
    writeFileSync(join(root, 'desktop-gpui', 'src', 'control.rs'), 'fn run() { crate::management::run_schedule_now(&dirs, &id); }\n')
    writeFileSync(join(root, 'desktop-gpui', 'src', 'settings', 'view.rs'), 'fn run() { flow_library::save_workflow(dirs, scope, cwd, name, value); }\n')
    writeFileSync(join(root, 'desktop-gpui', 'src', 'fallback.rs'), 'fn run() { flow_library::delete_workflow_file(path); // control-gate-ignore: 损坏文件兜底\n}\n')
    const errors = scanUiDirectWrites(root)
    assert.ok(errors.some((error) => error.startsWith('desktop-gpui/src/panel.rs:1')))
    assert.ok(errors.some((error) => error.startsWith('desktop-gpui/src/settings/view.rs:1')))
    assert.ok(!errors.some((error) => error.includes('control.rs')))
    assert.ok(!errors.some((error) => error.includes('fallback.rs')))
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})
