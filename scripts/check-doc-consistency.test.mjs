import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { checkDocConsistency } from './check-doc-consistency.mjs'

function writeFixture(root, overrides = {}) {
  const files = {
    'desktop-gpui/Cargo.toml': '[package]\nname = "desktop-gpui"\nversion = "2.23.0"\n',
    'CHANGELOG.md': '# Changelog\n## 2.23.0 - 2027-01-01\n\n### Added\n- x\n',
    'desktop-gpui/src/settings/settings-fields.json': JSON.stringify({
      domains: [{ id: 'general' }, { id: 'appearance' }],
      pages: [{ id: 'general.language' }, { id: 'general.startup' }, { id: 'appearance.theme' }],
      fields: [{ id: 'a' }, { id: 'b' }, { id: 'c' }, { id: 'd' }],
    }),
    'docs/app-control/capabilities.json': JSON.stringify([{ name: 'a' }, { name: 'b' }, { name: 'c' }]),
    'docs/manual-qa.json': JSON.stringify({
      archived: [{ status: 'passed' }, { status: 'passed' }],
      pending: [{ status: 'pending' }, { status: 'pending' }, { status: 'blocked' }],
    }),
    'docs/gpui-feature-status.json': JSON.stringify({
      files: {
        'a.vue': { status: 'migrated' },
        'b.vue': { status: 'partial' },
        'c.vue': { status: 'partial' },
        'd.vue': { status: 'todo' },
        'e.vue': { status: 'degraded' },
        'f.vue': { status: 'not-applicable' },
      },
    }),
    'docs/gpui-session-handoff.md':
      '> 当前版本：`desktop-gpui 2.23.0`\n\n| `docs/manual-qa.json` | 2 passed / 2 pending / 1 blocked |\n',
    'docs/26-omp-feature-integration.md': '设置中心 6 域 3 页 4 字段、应用控制 3 项能力；能力 3 项（`docs/app-control/capabilities.json`）\n',
    'docs/28-gpui-optimization-plan.md': '| 设置中心 | 6 域 / 3 页 / 4 字段 |\n| 应用控制 | 3 项能力 |\n',
    'docs/20-gpui-feature-inventory.md':
      '| 已迁移（`migrated`） | 1 |\n| 部分（`partial`） | 2 |\n| 未核对/未迁移（`todo`） | 1 |\n| 降级登记（`degraded`） | 1 |\n| 不适用（`not-applicable`） | 1 |\n',
    ...overrides,
  }
  for (const [relative, content] of Object.entries(files)) {
    const path = join(root, relative)
    mkdirSync(join(path, '..'), { recursive: true })
    writeFileSync(path, content)
  }
}

test('checkDocConsistency 在文档与事实一致时通过', () => {
  const root = mkdtempSync(join(tmpdir(), 'omp-doc-check-'))
  try {
    writeFixture(root)
    const { facts, errors } = checkDocConsistency(root)
    assert.deepEqual(errors, [])
    assert.equal(facts.version, '2.23.0')
    assert.equal(facts.fields, 4)
    assert.equal(facts.capabilities, 3)
    assert.deepEqual(facts.qa, { passed: 2, pending: 2, blocked: 1 })
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})

test('checkDocConsistency 不把数字前缀漂移当成命中', () => {
  const root = mkdtempSync(join(tmpdir(), 'omp-doc-check-'))
  try {
    writeFixture(root, {
      'docs/gpui-session-handoff.md':
        '> 当前版本：`desktop-gpui 2.23.0`\n\n| 12 passed / 2 pending / 1 blocked |\n',
    })
    const { errors } = checkDocConsistency(root)
    assert.ok(
      errors.some((error) => error.includes('2 passed / 2 pending / 1 blocked')),
      errors.join('\n'),
    )
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})

test('checkDocConsistency 校验 manual-qa 截图引用存在且位于分类目录', () => {
  const root = mkdtempSync(join(tmpdir(), 'omp-doc-check-'))
  try {
    const manualQa = (ref) =>
      JSON.stringify({
        archived: [
          {
            status: 'passed',
            history: [
              {
                result: 'passed',
                testedAt: '2027-01-01',
                testedVersion: '2.23.0',
                evidence: `截图：${ref}`,
              },
            ],
          },
          { status: 'passed' },
        ],
        pending: [{ status: 'pending' }, { status: 'pending' }, { status: 'blocked' }],
      })
    writeFixture(root, { 'docs/manual-qa.json': manualQa('docs/screenshots/evidence/ok.png') })
    mkdirSync(join(root, 'docs', 'screenshots', 'evidence'), { recursive: true })
    writeFileSync(join(root, 'docs', 'screenshots', 'evidence', 'ok.png'), 'png')
    assert.deepEqual(checkDocConsistency(root).errors, [])

    writeFixture(root, { 'docs/manual-qa.json': manualQa('docs/screenshots/evidence/missing.png') })
    assert.ok(
      checkDocConsistency(root).errors.some((error) =>
        error.includes('manual-qa 截图缺失：docs/screenshots/evidence/missing.png'),
      ),
    )

    writeFixture(root, { 'docs/manual-qa.json': manualQa('docs/screenshots/old.png') })
    assert.ok(
      checkDocConsistency(root).errors.some((error) =>
        error.includes('docs/screenshots/{evidence,reference,fixtures}/'),
      ),
    )
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})

test('checkDocConsistency 报告版本、字段数、能力数与 QA 统计漂移', () => {
  const root = mkdtempSync(join(tmpdir(), 'omp-doc-check-'))
  try {
    writeFixture(root, {
      'desktop-gpui/Cargo.toml': '[package]\nname = "desktop-gpui"\nversion = "2.24.0"\n',
      'docs/26-omp-feature-integration.md': '设置中心 6 域 3 页 9 字段、应用控制 3 项能力\n',
      'docs/gpui-session-handoff.md': '> 当前版本：`desktop-gpui 2.23.0`\n\n9 passed / 2 pending / 1 blocked\n',
    })
    const { errors } = checkDocConsistency(root)
    assert.ok(errors.some((error) => error.includes('CHANGELOG')), errors.join('\n'))
    assert.ok(errors.some((error) => error.includes('当前版本')), errors.join('\n'))
    assert.ok(errors.some((error) => error.includes('3 页 4 字段')), errors.join('\n'))
    assert.ok(errors.some((error) => error.includes('能力 3 项（')), errors.join('\n'))
    assert.ok(errors.some((error) => error.includes('2 passed / 2 pending / 1 blocked')), errors.join('\n'))
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})
