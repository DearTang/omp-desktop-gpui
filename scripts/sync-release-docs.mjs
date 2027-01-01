#!/usr/bin/env node
/**
 * 发版文档同步：把文档里的「当前版本」引用同步到目标版本，并刷新真机 QA 生成物版本头。
 * 由发布流水线的 docs 步骤调用（pnpm doc:sync <目标版本>），也可单独运行：
 *   node scripts/sync-release-docs.mjs [目标版本] [--root <目录>]
 * 目标版本缺省取 desktop-gpui/Cargo.toml；旧版本取 RELEASE_NOTES_STAGING.md 的
 * baseline，缺省取 CHANGELOG 顶部不等于目标版本的小节。
 */
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_PATH = fileURLToPath(import.meta.url)

function readText(root, rel) {
  return readFileSync(join(root, rel), 'utf8')
}

function parseArgs(argv) {
  const args = { root: resolve(dirname(SCRIPT_PATH), '..'), target: null }
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--root') args.root = resolve(argv[++i] ?? '.')
    else if (!argv[i].startsWith('--') && !args.target) args.target = argv[i]
  }
  return args
}

function detectTarget(root) {
  const cargo = readText(root, 'desktop-gpui/Cargo.toml')
  return cargo.match(/^version\s*=\s*"([^"]+)"/m)?.[1] ?? ''
}

function detectOldVersion(root, target) {
  const staging = join(root, 'RELEASE_NOTES_STAGING.md')
  if (existsSync(staging)) {
    const m = readText(root, 'RELEASE_NOTES_STAGING.md').match(/^baseline:\s*v?(\S+)/m)
    if (m && m[1] !== target) return m[1]
  }
  if (existsSync(join(root, 'CHANGELOG.md'))) {
    const sections = [...readText(root, 'CHANGELOG.md').matchAll(/^##\s+(\S+)/gm)].map((m) => m[1])
    const old = sections.find((v) => v !== target)
    if (old) return old
  }
  return ''
}

/** 要同步的文档：README.md、AGENTS.md、docs/**\/*.md（跳过历史/生成物命名与 docs/15）。 */
function docFiles(root) {
  const files = []
  const skipName = /^(CHANGELOG\.md|RELEASE_NOTES.*\.md|\.release-notes-.*\.md)$/i
  const add = (rel) => {
    const base = rel.split(/[\\/]/).pop()
    if (skipName.test(base) || rel === 'docs/15-manual-qa.md' || files.includes(rel)) return
    files.push(rel)
  }
  for (const rel of ['README.md', 'AGENTS.md']) {
    if (existsSync(join(root, rel))) add(rel)
  }
  const walk = (relDir) => {
    let names
    try {
      names = readdirSync(join(root, relDir))
    } catch {
      return
    }
    for (const name of names) {
      if (['.git', 'node_modules', 'target', 'dist', 'artifacts'].includes(name)) continue
      const rel = `${relDir}/${name}`
      let st
      try {
        st = statSync(join(root, rel))
      } catch {
        continue
      }
      if (st.isDirectory()) walk(rel)
      else if (name.toLowerCase().endsWith('.md')) add(rel)
    }
  }
  if (existsSync(join(root, 'docs'))) walk('docs')
  return files
}

/** 只改「行内同时含『当前』与『版本』」的行里的旧版本号，避免误伤历史记录与基线版本。 */
function syncVersionRefs(root, oldVersion, target) {
  const changed = []
  let replaced = 0
  const pattern = new RegExp(`\\b${oldVersion.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\b`, 'g')
  for (const rel of docFiles(root)) {
    const path = join(root, rel)
    const text = readText(root, rel)
    if (!text.includes(oldVersion)) continue
    let count = 0
    const out = text.replace(/[^\n]+/g, (line) => {
      if (!line.includes('当前') || !line.includes('版本') || !line.includes(oldVersion)) return line
      const matches = line.match(pattern)
      if (!matches) return line
      count += matches.length
      return line.replace(pattern, () => target)
    })
    if (out !== text) {
      writeFileSync(path, out)
      changed.push(rel)
      replaced += count
    }
  }
  return { changed, replaced }
}

/** 刷新 docs/15-manual-qa.md：版本头取自 Cargo.toml，由 manual-qa.mjs render 生成。 */
function refreshManualQa(root) {
  const script = join(root, 'scripts', 'manual-qa.mjs')
  if (!existsSync(script)) return false
  execFileSync(process.execPath, [script, 'render'], { cwd: root, stdio: 'inherit' })
  return true
}

const { root, target: argTarget } = parseArgs(process.argv.slice(2))
const target = argTarget || detectTarget(root)
if (!target) {
  console.error('无法读取目标版本：请传目标版本号或确保 desktop-gpui/Cargo.toml 有 version')
  process.exit(1)
}
const oldVersion = detectOldVersion(root, target)
const { changed, replaced } = oldVersion ? syncVersionRefs(root, oldVersion, target) : { changed: [], replaced: 0 }
if (changed.length > 0) {
  console.log(`文档当前版本引用已同步：${oldVersion} → ${target}（${changed.join('、')}，${replaced} 处）`)
} else {
  console.log('文档当前版本引用已是目标版本或无匹配，跳过')
}
const rendered = refreshManualQa(root)
console.log(rendered ? '真机 QA 清单已重新生成（docs/15-manual-qa.md）' : '未找到 scripts/manual-qa.mjs，跳过 QA 清单刷新')
