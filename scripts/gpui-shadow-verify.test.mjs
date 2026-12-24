import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { compareTraces, createSandbox, normalizeTrace, snapshotDir } from './gpui-shadow-verify.mjs'

function withTemp(fn) {
  const dir = mkdtempSync(join(tmpdir(), 'omp-shadow-test-'))
  try {
    return fn(dir)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

const BASE_TRACE = {
  schemaVersion: 1,
  side: 'tauri',
  scenario: 'new-session-send',
  commands: ['project_list', ['agent_start', 'session_list']],
  rpc: [{ method: 'session/new', params: { cwd: '<SANDBOX>/workspace' } }],
  steps: [{ id: '1', action: 'click', target: 'composer.send' }],
  ui: {
    controls: [
      { id: 'composer.send', label: '发送', visible: true, enabled: true },
      { id: 'composer.model', label: '模型', visible: true, enabled: true },
    ],
    screenshots: ['shots/01-welcome.png'],
  },
  persistence: { localStorage: { 'omp.theme': 'dark' } },
  disk: { 'README.md': 'hash-a' },
}

test('createSandbox 生成隔离目录、默认种子与 manifest', () => {
  withTemp((dir) => {
    const sandbox = join(dir, 'sandbox')
    const manifest = createSandbox({ label: 'demo', out: sandbox })
    assert.equal(manifest.sandbox, sandbox)
    assert.ok(manifest.home.startsWith(sandbox))
    assert.ok(manifest.workspace.startsWith(sandbox))
    assert.deepEqual(manifest.seedFiles, ['README.md', 'src/main.ts'])
    assert.equal(manifest.env.HOME, manifest.home)
    assert.equal(manifest.env.USERPROFILE, manifest.home)
    assert.equal(manifest.env.APPDATA, join(manifest.home, 'AppData', 'Roaming'))
    const onDisk = JSON.parse(readFileSync(join(sandbox, 'manifest.json'), 'utf8'))
    assert.equal(onDisk.label, 'demo')
  })
})

test('createSandbox 拒绝复用非空目录', () => {
  withTemp((dir) => {
    const sandbox = join(dir, 'sandbox')
    createSandbox({ out: sandbox })
    assert.throws(() => createSandbox({ out: sandbox }), /沙箱目录非空/)
  })
})

test('snapshotDir 忽略 .git/node_modules 并对内容变化敏感', () => {
  withTemp((dir) => {
    writeFileSync(join(dir, 'a.txt'), 'one')
    mkdirSync(join(dir, 'sub'))
    writeFileSync(join(dir, 'sub', 'b.txt'), 'two')
    mkdirSync(join(dir, '.git'))
    writeFileSync(join(dir, '.git', 'HEAD'), 'ref: refs/heads/main')
    mkdirSync(join(dir, 'node_modules'))
    writeFileSync(join(dir, 'node_modules', 'x.js'), '')
    const first = snapshotDir(dir)
    assert.deepEqual(Object.keys(first).sort(), ['a.txt', 'sub/b.txt'])
    writeFileSync(join(dir, 'a.txt'), 'changed')
    const second = snapshotDir(dir)
    assert.notEqual(first['a.txt'], second['a.txt'])
    assert.equal(first['sub/b.txt'], second['sub/b.txt'])
  })
})

test('normalizeTrace 归一化沙箱路径、动态 ID 与易变字段', () => {
  const sandbox = 'C:/sandbox/run-1'
  const normalized = normalizeTrace(
    {
      rpc: [{ method: 'session/new', params: { cwd: `${sandbox}/workspace`, sessionId: '550e8400-e29b-41d4-a716-446655440000', tabId: 'abc', createdAt: 1700000000000 } }],
      ui: { controls: [{ id: '550e8400-e29b-41d4-a716-446655440000', label: 'x' }] },
    },
    { sandbox },
  )
  assert.equal(normalized.rpc[0].params.cwd, '<SANDBOX>/workspace')
  assert.equal(normalized.rpc[0].params.sessionId, '<VOLATILE>')
  assert.equal(normalized.rpc[0].params.tabId, '<VOLATILE>')
  assert.equal(normalized.rpc[0].params.createdAt, '<VOLATILE>')
  assert.equal(normalized.ui.controls[0].id, '$ID1')
  const again = normalizeTrace({ ui: { controls: [{ id: '550e8400-e29b-41d4-a716-446655440000' }] } })
  assert.equal(again.ui.controls[0].id, '$ID1')
})

test('compareTraces 在归一化后视为一致（沙箱不同、顺序乱序组不同）', () => {
  withTemp((dir) => {
    const expected = { ...BASE_TRACE, sandbox: join(dir, 'a') }
    const actual = {
      ...BASE_TRACE,
      side: 'gpui',
      sandbox: join(dir, 'b'),
      commands: ['project_list', ['session_list', 'agent_start']],
      ui: {
        ...BASE_TRACE.ui,
        controls: [...BASE_TRACE.ui.controls, { id: 'composer.extra', label: '额外', visible: true, enabled: true }],
      },
      persistence: { localStorage: { 'omp.theme': 'dark', 'omp.extra': '1' } },
      disk: { 'README.md': 'hash-a', 'extra.txt': 'hash-b' },
    }
    const result = compareTraces(expected, actual)
    assert.equal(result.ok, true)
    assert.deepEqual(result.dimensions, { commands: true, rpc: true, steps: true, ui: true, persistence: true, disk: true })
  })
})

test('compareTraces 报出命令顺序、控件、持久化与磁盘差异', () => {
  const expected = BASE_TRACE
  const actual = {
    ...BASE_TRACE,
    commands: ['session_list', 'project_list', ['agent_start']],
    ui: {
      controls: [{ id: 'composer.send', label: '发送', visible: true, enabled: false }],
      screenshots: [],
    },
    persistence: { localStorage: { 'omp.theme': 'light' } },
    disk: { 'README.md': 'hash-changed' },
  }
  const result = compareTraces(expected, actual)
  assert.equal(result.ok, false)
  assert.equal(result.dimensions.commands, false)
  assert.equal(result.dimensions.ui, false)
  assert.equal(result.dimensions.persistence, false)
  assert.equal(result.dimensions.disk, false)
  assert.ok(result.diffs.some((d) => d.includes('commands[0]')))
  assert.ok(result.diffs.some((d) => d.includes('ui.controls.composer.send.enabled')))
  assert.ok(result.diffs.some((d) => d.includes('ui.controls.composer.model: 实际缺少')))
  assert.ok(result.diffs.some((d) => d.includes('ui.screenshots')))
  assert.ok(result.diffs.some((d) => d.includes('persistence.localStorage.omp.theme')))
  assert.ok(result.diffs.some((d) => d.includes('disk.README.md')))
})

test('compareTraces strictDisk 拒绝多余文件', () => {
  const expected = { ...BASE_TRACE }
  const actual = { ...BASE_TRACE, disk: { 'README.md': 'hash-a', 'extra.txt': 'x' } }
  assert.equal(compareTraces(expected, actual).ok, true)
  const strict = compareTraces(expected, actual, { strictDisk: true })
  assert.equal(strict.ok, false)
  assert.ok(strict.diffs.some((d) => d.includes('disk.extra.txt')))
})
