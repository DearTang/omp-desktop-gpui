#!/usr/bin/env node
/**
 * Rust 结构预算门禁：单文件行数（含测试）+ 生产段错误面（unwrap/expect/panic）。
 * 预算来源：scripts/rust-structure-budget.json（用 --update 重写基线）。
 * 口径：生产段 = 排除 `#[cfg(test)]` 修饰的 item 后的代码；字符串与注释不计。
 * 用法：node scripts/check-rust-structure.mjs [--update]
 */
import { readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_PATH = fileURLToPath(import.meta.url)
const ROOT = resolve(dirname(SCRIPT_PATH), '..')
const BUDGET_PATH = join(ROOT, 'scripts', 'rust-structure-budget.json')
const SOURCE_DIRS = ['omp-core/src', 'desktop-gpui/src']
const RE_UNWRAP = /\.unwrap\(\)/g
const RE_EXPECT = /\.expect\(/g
const RE_PANIC = /\bpanic!\(/g

function isIdentChar(ch) {
  return !!ch && /[A-Za-z0-9_]/.test(ch)
}

/** 原始字符串起始（r"..." / r#"..."# / br#"..."#）；返回起始索引或 -1。 */
function rawStringStart(text, i) {
  let j = i
  if (text[j] === 'b') j += 1
  if (text[j] !== 'r') return -1
  let k = j + 1
  let hashes = 0
  while (text[k] === '#') { hashes += 1; k += 1 }
  if (text[k] !== '"') return -1
  // 标识符里的 r（如 for、iter）不算
  if (i > 0 && isIdentChar(text[i - 1])) return -1
  return k
}

function markRawStringEnd(text, from, hashes) {
  // from 指向开头引号
  const close = `"${'#'.repeat(hashes)}`
  const idx = text.indexOf(close, from + 1)
  return idx === -1 ? text.length : idx + close.length
}

function markLineCommentEnd(text, i) {
  const end = text.indexOf('\n', i)
  return end === -1 ? text.length : end
}

function markBlockCommentEnd(text, i) {
  let depth = 1
  let j = i + 2
  while (j < text.length && depth > 0) {
    if (text[j] === '/' && text[j + 1] === '*') { depth += 1; j += 2; continue }
    if (text[j] === '*' && text[j + 1] === '/') { depth -= 1; j += 2; continue }
    j += 1
  }
  return j
}

/** 标记注释、字符串、字符字面量为非代码（mask=0）。 */
function maskNonCode(text, mask) {
  const n = text.length
  let i = 0
  while (i < n) {
    const c = text[i]
    if (c === '/' && text[i + 1] === '/') {
      const end = markLineCommentEnd(text, i)
      mask.fill(0, i, end)
      i = end
      continue
    }
    if (c === '/' && text[i + 1] === '*') {
      const end = markBlockCommentEnd(text, i)
      mask.fill(0, i, end)
      i = end
      continue
    }
    const rawQuote = rawStringStart(text, i)
    if (rawQuote !== -1) {
      let hashes = 0
      let k = rawQuote - 1
      while (text[k] === '#') { hashes += 1; k -= 1 }
      const end = markRawStringEnd(text, rawQuote, hashes)
      mask.fill(0, i, end)
      i = end
      continue
    }
    if (c === '"') {
      let j = i + 1
      while (j < n) {
        if (text[j] === '\\') { j += 2; continue }
        if (text[j] === '"') { j += 1; break }
        j += 1
      }
      mask.fill(0, i, j)
      i = j
      continue
    }
    if (c === "'") {
      if (text[i + 1] === '\\') {
        let j = i + 2
        while (j < n && text[j] !== "'") j += 1
        if (j < n) { mask.fill(0, i, j + 1); i = j + 1; continue }
      } else if (text[i + 1] && text[i + 1] !== '\n' && text[i + 2] === "'") {
        mask.fill(0, i, i + 3)
        i += 3
        continue
      }
    }
    i += 1
  }
}

/** 跳过 item 起始的属性与修饰，返回 item（含主体）结束后的索引。 */
function cfgTestItemEnd(text, mask, from) {
  const n = text.length
  let j = from
  // 跳过空白与后续属性 #[...]
  while (j < n) {
    if (/\s/.test(text[j])) { j += 1; continue }
    if (text[j] === '#' && text[j + 1] === '[') {
      let depth = 0
      while (j < n) {
        if (text[j] === '[') depth += 1
        else if (text[j] === ']') {
          depth -= 1
          if (depth === 0) { j += 1; break }
        }
        j += 1
      }
      continue
    }
    break
  }
  // 找 item 的 { 或 ;
  while (j < n && !(mask[j] === 1 && (text[j] === '{' || text[j] === ';'))) j += 1
  if (j >= n) return n
  if (text[j] === ';') return j + 1
  let depth = 0
  while (j < n) {
    if (mask[j] === 1) {
      if (text[j] === '{') depth += 1
      else if (text[j] === '}') {
        depth -= 1
        if (depth === 0) return j + 1
      }
    }
    j += 1
  }
  return n
}

/** 每个字符位置 1=生产代码，0=注释/字符串/`#[cfg(test)]` 修饰的 item。 */
export function productionMask(text) {
  const n = text.length
  const mask = new Uint8Array(n)
  mask.fill(1)
  maskNonCode(text, mask)
  let i = 0
  while (i < n) {
    if (!(mask[i] === 1 && text[i] === '#' && text[i + 1] === '[')) { i += 1; continue }
    // 取整个属性文本
    let j = i + 1
    let depth = 0
    while (j < n) {
      if (text[j] === '[') depth += 1
      else if (text[j] === ']') {
        depth -= 1
        if (depth === 0) { j += 1; break }
      }
      j += 1
    }
    const attr = text.slice(i, j).replace(/\s+/g, '')
    const isCfgTest = attr.startsWith('#[cfg(test)]') || attr.startsWith('#[cfg(all(test')
    if (!isCfgTest) { i += 1; continue }
    const end = cfgTestItemEnd(text, mask, j)
    mask.fill(0, i, end)
    i = end
  }
  return mask
}

/** 统计单个 Rust 源文件的行数与生产段错误面。 */
export function analyzeRustSource(text) {
  const mask = productionMask(text)
  const count = (re) => {
    re.lastIndex = 0
    let n = 0
    let m
    while ((m = re.exec(text)) !== null) {
      if (mask[m.index] === 1) n += 1
    }
    return n
  }
  const total = text.split('\n').length - (text.endsWith('\n') ? 1 : 0)
  let prodLines = 0
  let lineStart = 0
  for (let i = 0; i <= text.length; i += 1) {
    if (i === text.length || text[i] === '\n') {
      let hasCode = false
      for (let k = lineStart; k < i; k += 1) {
        if (mask[k] === 1 && !/\s/.test(text[k])) { hasCode = true; break }
      }
      if (hasCode) prodLines += 1
      lineStart = i + 1
    }
  }
  return {
    lines: total,
    prodLines,
    unwrap: count(RE_UNWRAP),
    expect: count(RE_EXPECT),
    panic: count(RE_PANIC),
  }
}

function listRustFiles(dir) {
  const out = []
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name)
    if (entry.isDirectory()) out.push(...listRustFiles(full))
    else if (entry.name.endsWith('.rs')) out.push(full)
  }
  return out
}

/** 被父模块以 `#[cfg(test)] #[path = "..."] mod x;` 引入的文件属于测试代码。 */
function collectTestOnlyFiles(root, files) {
  const testOnly = new Set()
  const pattern = /#\[cfg\(test\)\]\s*\r?\n\s*#\[path\s*=\s*"([^"]+)"\]\s*\r?\n\s*mod\s+\w+\s*;/g
  for (const file of files) {
    const text = readFileSync(file, 'utf8')
    for (const match of text.matchAll(pattern)) {
      const target = resolve(dirname(file), match[1])
      testOnly.add(relative(root, target).split(sep).join('/'))
    }
  }
  return testOnly
}

/** 收集 workspace 两个 crate 的全部 rust 源文件的统计。 */
export function collectRustStructure(root = ROOT) {
  const files = []
  for (const dir of SOURCE_DIRS) files.push(...listRustFiles(join(root, dir)))
  const testOnly = collectTestOnlyFiles(root, files)
  const report = {}
  for (const file of files) {
    const key = relative(root, file).split(sep).join('/')
    const info = analyzeRustSource(readFileSync(file, 'utf8'))
    // 独立测试文件（#[cfg(test)] #[path] mod）不计入生产段错误面。
    if (testOnly.has(key)) {
      info.unwrap = 0
      info.expect = 0
      info.panic = 0
    }
    report[key] = info
  }
  return report
}

/** 由当前统计生成预算（含超限文件登记与错误面基线）。 */
export function budgetFromReport(report, maxFileLines = 2000) {
  const grandfathered = {}
  const errorSurface = {}
  for (const [file, info] of Object.entries(report).sort(([a], [b]) => a.localeCompare(b))) {
    if (info.lines > maxFileLines) grandfathered[file] = info.lines
    if (info.unwrap + info.expect + info.panic > 0) {
      errorSurface[file] = { unwrap: info.unwrap, expect: info.expect, panic: info.panic }
    }
  }
  return { maxFileLines, grandfathered, errorSurface }
}

/** 比较实测与预算，返回全部违规项。 */
export function checkStructure(report, budget) {
  const errors = []
  const maxFileLines = budget.maxFileLines ?? 2000
  const grandfathered = budget.grandfathered ?? {}
  const errorSurface = budget.errorSurface ?? {}
  for (const [file, info] of Object.entries(report)) {
    const limit = grandfathered[file] ?? maxFileLines
    if (info.lines > limit) {
      errors.push(
        file in grandfathered
          ? `${file}: ${info.lines} 行超过登记上限 ${limit}（只允许降，不允许涨）`
          : `${file}: ${info.lines} 行超过单文件上限 ${maxFileLines}`,
      )
    }
    const budgeted = errorSurface[file]
    const counts = { unwrap: info.unwrap, expect: info.expect, panic: info.panic }
    if (!budgeted) {
      const total = counts.unwrap + counts.expect + counts.panic
      if (total > 0) {
        errors.push(
          `${file}: 未登记生产段错误面（unwrap ${counts.unwrap} / expect ${counts.expect} / panic ${counts.panic}）`,
        )
      }
      continue
    }
    for (const key of ['unwrap', 'expect', 'panic']) {
      const limit = budgeted[key] ?? 0
      if (counts[key] > limit) {
        errors.push(`${file}: 生产段 ${key} ${counts[key]} 超过预算 ${limit}`)
      }
    }
  }
  for (const file of Object.keys(grandfathered)) {
    if (!(file in report)) errors.push(`预算登记的巨型文件不存在：${file}`)
  }
  return errors
}

if (process.argv[1] && resolve(process.argv[1]) === SCRIPT_PATH) {
  try {
    const report = collectRustStructure(ROOT)
    if (process.argv.includes('--update')) {
      const budget = budgetFromReport(report)
      writeFileSync(BUDGET_PATH, `${JSON.stringify(budget, null, 2)}\n`, 'utf8')
      console.log(`结构预算已更新：${Object.keys(budget.grandfathered).length} 个超限文件，${Object.keys(budget.errorSurface).length} 个错误面登记`)
    } else {
      const budget = JSON.parse(readFileSync(BUDGET_PATH, 'utf8'))
      const errors = checkStructure(report, budget)
      if (errors.length) {
        console.error('Rust 结构预算检查失败：')
        for (const error of errors) console.error(`  - ${error}`)
        process.exitCode = 1
      } else {
        const over = Object.values(budget.grandfathered ?? {}).length
        console.log(`Rust 结构预算检查通过（单文件上限 ${budget.maxFileLines ?? 2000} 行，超限登记 ${over} 个）`)
      }
    }
  } catch (error) {
    console.error(error.message || error)
    process.exitCode = 1
  }
}
