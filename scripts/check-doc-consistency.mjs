#!/usr/bin/env node
/**
 * 文档与仓库事实一致性门禁：版本号、设置字段/页面数、应用控制能力数、真机 QA 统计、功能台账统计。
 * 用法：node scripts/check-doc-consistency.mjs
 */
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_PATH = fileURLToPath(import.meta.url)
const ROOT = resolve(dirname(SCRIPT_PATH), '..')

function readText(root, relative) {
  return readFileSync(join(root, relative), 'utf8')
}

function readJson(root, relative) {
  return JSON.parse(readText(root, relative))
}

function expectText(errors, label, text, needle) {
  // 针串首尾是数字时加边界：`17 passed` 不能被 `117 passed` 的子串命中。
  const escaped = needle.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const prefix = /^\d/.test(needle) ? '(?<!\\d)' : ''
  const suffix = /\d$/.test(needle) ? '(?!\\d)' : ''
  if (!new RegExp(`${prefix}${escaped}${suffix}`).test(text)) {
    errors.push(`${label} 缺少「${needle}」`)
  }
}

export function collectFacts(root = ROOT) {
  const cargo = readText(root, 'desktop-gpui/Cargo.toml')
  const version = cargo.match(/^version\s*=\s*"([^"]+)"/m)?.[1] ?? ''
  const changelog = readText(root, 'CHANGELOG.md')
  const changelogVersion = changelog.match(/^##\s+(\S+)/m)?.[1] ?? ''
  const fields = readJson(root, 'desktop-gpui/src/settings/settings-fields.json')
  const capabilities = readJson(root, 'docs/app-control/capabilities.json')
  const manualQa = readJson(root, 'docs/manual-qa.json')
  const featureStatus = readJson(root, 'docs/gpui-feature-status.json')
  const archived = Array.isArray(manualQa.archived) ? manualQa.archived : []
  const pendingItems = Array.isArray(manualQa.pending) ? manualQa.pending : []
  const statusCounts = {}
  for (const entry of Object.values(featureStatus.files ?? {})) {
    const status = entry?.status ?? 'unknown'
    statusCounts[status] = (statusCounts[status] ?? 0) + 1
  }
  return {
    version,
    changelogVersion,
    domains: fields.domains?.length ?? 0,
    pages: fields.pages?.length ?? 0,
    fields: fields.fields?.length ?? 0,
    capabilities: Array.isArray(capabilities) ? capabilities.length : 0,
    qa: {
      passed: archived.filter((item) => item?.status === 'passed').length,
      pending: pendingItems.filter((item) => item?.status === 'pending').length,
      blocked: pendingItems.filter((item) => item?.status === 'blocked').length,
    },
    statusCounts,
  }
}

export function screenshotRefs(manualQa) {
  const refs = new Set()
  for (const item of [...(manualQa?.archived ?? []), ...(manualQa?.pending ?? [])]) {
    for (const entry of item?.history ?? []) {
      const text = typeof entry?.evidence === 'string' ? entry.evidence : ''
      for (const match of text.matchAll(/docs\/screenshots\/[A-Za-z0-9_./-]+\.(?:png|jpe?g|webp)/g)) {
        refs.add(match[0])
      }
    }
  }
  return [...refs].sort()
}

export function checkDocConsistency(root = ROOT) {
  const facts = collectFacts(root)
  const errors = []
  const manualQaRaw = readText(root, 'docs/manual-qa.json')
  const manualQa = JSON.parse(manualQaRaw)
  for (const ref of screenshotRefs(manualQa)) {
    if (!existsSync(join(root, ref))) errors.push(`manual-qa 截图缺失：${ref}`)
  }
  if (/docs\/screenshots\/(?!evidence\/|reference\/|fixtures\/)/.test(manualQaRaw)) {
    errors.push('manual-qa 截图引用必须位于 docs/screenshots/{evidence,reference,fixtures}/ 下')
  }
  if (!facts.version) errors.push('desktop-gpui/Cargo.toml 缺少 version')
  if (facts.version !== facts.changelogVersion) {
    errors.push(`Cargo 版本 ${facts.version} 与 CHANGELOG 顶部 ${facts.changelogVersion} 不一致`)
  }
  const handoff = readText(root, 'docs/gpui-session-handoff.md')
  const integration = readText(root, 'docs/26-omp-feature-integration.md')
  const plan = readText(root, 'docs/28-gpui-optimization-plan.md')
  const inventory = readText(root, 'docs/20-gpui-feature-inventory.md')
  expectText(errors, 'docs/gpui-session-handoff.md', handoff, `当前版本：\`desktop-gpui ${facts.version}\``)
  expectText(
    errors,
    'docs/gpui-session-handoff.md',
    handoff,
    `${facts.qa.passed} passed / ${facts.qa.pending} pending / ${facts.qa.blocked} blocked`,
  )
  expectText(errors, 'docs/26-omp-feature-integration.md', integration, `${facts.pages} 页 ${facts.fields} 字段`)
  expectText(
    errors,
    'docs/26-omp-feature-integration.md',
    integration,
    `应用控制 ${facts.capabilities} 项能力`,
  )
  expectText(errors, 'docs/26-omp-feature-integration.md', integration, `能力 ${facts.capabilities} 项（`)
  expectText(
    errors,
    'docs/28-gpui-optimization-plan.md',
    plan,
    `${facts.pages} 页 / ${facts.fields} 字段`,
  )
  expectText(errors, 'docs/28-gpui-optimization-plan.md', plan, `${facts.capabilities} 项能力`)
  const inventoryRows = [
    ['migrated', '已迁移（`migrated`）'],
    ['partial', '部分（`partial`）'],
    ['todo', '未核对/未迁移（`todo`）'],
    ['degraded', '降级登记（`degraded`）'],
    ['not-applicable', '不适用（`not-applicable`）'],
  ]
  for (const [status, label] of inventoryRows) {
    expectText(
      errors,
      'docs/20-gpui-feature-inventory.md',
      inventory,
      `| ${label} | ${facts.statusCounts[status] ?? 0} |`,
    )
  }
  return { facts, errors }
}

if (process.argv[1] && resolve(process.argv[1]) === SCRIPT_PATH) {
  const { facts, errors } = checkDocConsistency()
  if (errors.length) {
    console.error('文档一致性检查失败：')
    for (const error of errors) console.error(`  - ${error}`)
    process.exitCode = 1
  } else {
    console.log(
      `文档一致性检查通过：版本 ${facts.version}，${facts.domains} 域 / ${facts.pages} 页 / ${facts.fields} 字段，` +
        `能力 ${facts.capabilities} 项，QA ${facts.qa.passed} passed / ${facts.qa.pending} pending / ${facts.qa.blocked} blocked`,
    )
  }
}
