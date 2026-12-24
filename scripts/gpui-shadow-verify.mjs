#!/usr/bin/env node
/**
 * GPUI 复刻影子验收夹具：隔离沙箱 + 轨迹归一化 + 影子比对。
 *
 * 设计见 docs/23-gpui-migration-method.md。同一操作序列分别由 Tauri 与 GPUI 录出 trace JSON，
 * 本脚本把两侧轨迹归一化（沙箱路径、HOME、动态 ID）后逐维度比对，差异即迁移风险。
 *
 * 用法：
 *   node scripts/gpui-shadow-verify.mjs fixture [--label <名字>] [--out <目录>] [--seed <目录>]
 *   node scripts/gpui-shadow-verify.mjs snapshot --root <目录> --out <文件>
 *   node scripts/gpui-shadow-verify.mjs compare --expected <基线.json> --actual <实测.json> [--report <文件>]
 *
 * fixture 打印沙箱路径与建议环境变量（HOME / USERPROFILE / APPDATA / LOCALAPPDATA / XDG_CONFIG_HOME）。
 */
import { createHash } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const DEFAULT_IGNORE_DIRS = new Set(['.git', 'node_modules', 'dist', 'dist-mobile', 'target', '__pycache__'])
// 注意：不能把 'id' 当易变键——steps[].id 与 ui.controls[].id 是比对锚点；动态 id 由字符串归一化处理
const VOLATILE_KEYS = new Set(['tabId', 'tab_id', 'sessionId', 'session_id', 'requestId', 'request_id', 'nonce', 'token', 'timestamp', 'createdAt', 'created_at', 'updatedAt', 'updated_at', 'ts', 'time'])

/* ---------------- 沙箱夹具 ---------------- */

export function createSandbox({ label = 'scenario', out, seed } = {}) {
  const root = out ? resolve(out) : join(tmpdir(), `omp-shadow-${label.replace(/[^\w.-]+/g, '_')}`)
  if (existsSync(root) && readdirSync(root).length) {
    throw new Error(`沙箱目录非空：${root}（换一个 --out 或先手动清理）`)
  }
  const home = join(root, 'home')
  const workspace = join(root, 'workspace')
  const traces = join(root, 'traces')
  const shots = join(root, 'shots')
  for (const dir of [home, workspace, traces, shots]) mkdirSync(dir, { recursive: true })

  if (seed) {
    if (!existsSync(seed)) throw new Error(`seed 目录不存在：${seed}`)
    cpSync(seed, workspace, {
      recursive: true,
      filter: (src) => {
        const base = src.split(/[\\/]/).pop()
        return !DEFAULT_IGNORE_DIRS.has(base)
      },
    })
  } else {
    writeFileSync(join(workspace, 'README.md'), '# shadow fixture\n')
    mkdirSync(join(workspace, 'src'), { recursive: true })
    writeFileSync(join(workspace, 'src', 'main.ts'), 'export const answer = 42\n')
  }

  const env = {
    HOME: home,
    USERPROFILE: home,
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
    XDG_CONFIG_HOME: join(home, '.config'),
    XDG_DATA_HOME: join(home, '.local', 'share'),
    OMP_SHADOW_SANDBOX: root,
  }
  for (const key of ['APPDATA', 'LOCALAPPDATA', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME']) mkdirSync(env[key], { recursive: true })

  const manifest = {
    schemaVersion: 1,
    label,
    createdAt: new Date().toISOString(),
    sandbox: root,
    home,
    workspace,
    traces,
    shots,
    env,
    seedFiles: Object.keys(snapshotDir(workspace)).sort(),
  }
  writeFileSync(join(root, 'manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`)
  return manifest
}

/* ---------------- 磁盘快照 ---------------- */

function sha256File(full) {
  return createHash('sha256').update(readFileSync(full)).digest('hex')
}

export function snapshotDir(root, { ignoreDirs = DEFAULT_IGNORE_DIRS } = {}) {
  const out = {}
  const walk = (dir) => {
    for (const name of readdirSync(dir).sort()) {
      const full = join(dir, name)
      const st = statSync(full)
      if (st.isDirectory()) {
        if (!ignoreDirs.has(name)) walk(full)
      } else if (st.isFile()) {
        const rel = relative(root, full).split(sep).join('/')
        out[rel] = sha256File(full)
      }
    }
  }
  if (existsSync(root)) walk(root)
  return out
}

/* ---------------- 归一化与比对 ---------------- */

function globToRegExp(glob) {
  const escaped = glob.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.')
  return new RegExp(`^${escaped}$`)
}

/**
 * 归一化单侧轨迹：
 *  - 把沙箱路径 / HOME 替换为占位符；
 *  - 动态 ID（UUID / 长随机串）按首次出现顺序替换为 $ID1、$ID2…；
 *  - 命令序列支持乱序组（数组元素视为同一组任意顺序）。
 */
export function normalizeTrace(trace, { sandbox } = {}) {
  const idMap = new Map()
  const nextId = () => `$ID${idMap.size + 1}`
  const idLike = /^(?:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|[0-9a-f]{16,32}|[A-Za-z0-9_-]{20,40})$/

  const replacePaths = (text) => {
    let out = text
    if (sandbox) {
      const root = resolve(sandbox)
      out = out.split(root).join('<SANDBOX>').split(root.split(sep).join('/')).join('<SANDBOX>')
      out = out.split(join(root, 'home')).join('<HOME>').split(join(root, 'home').split(sep).join('/')).join('<HOME>')
    }
    return out
  }

  const normString = (value) => {
    let s = replacePaths(value)
    if (idLike.test(s)) {
      if (!idMap.has(s)) idMap.set(s, nextId())
      return idMap.get(s)
    }
    return s
  }

  const norm = (value, key) => {
    if (value === null || value === undefined) return value
    if (typeof value === 'string') return normString(value)
    if (Array.isArray(value)) {
      const items = value.map((v) => norm(v, key))
      return key === 'commands' ? normalizeSequence(items) : items
    }
    if (typeof value === 'object') {
      const out = {}
      for (const k of Object.keys(value).sort()) {
        if (VOLATILE_KEYS.has(k)) {
          out[k] = '<VOLATILE>'
          continue
        }
        out[k] = norm(value[k], k)
      }
      return out
    }
    return value
  }

  return norm(trace)
}

export function normalizeSequence(items) {
  const out = []
  for (const item of items) {
    if (Array.isArray(item)) out.push({ group: item.map((x) => (typeof x === 'string' ? x : JSON.stringify(x))).sort() })
    else out.push(typeof item === 'string' ? item : JSON.stringify(item))
  }
  return out
}

function formatValue(value) {
  return typeof value === 'string' ? value : JSON.stringify(value)
}

function diffLists(expected, actual, path, diffs, { allowExtra }) {
  const max = Math.max(expected.length, actual.length)
  for (let i = 0; i < max; i += 1) {
    if (i >= actual.length) diffs.push(`${path}[${i}]: 缺少 ${formatValue(expected[i])}`)
    else if (i >= expected.length) {
      if (!allowExtra) diffs.push(`${path}[${i}]: 多出 ${formatValue(actual[i])}`)
    } else {
      const e = formatValue(expected[i])
      const a = formatValue(actual[i])
      if (e !== a) diffs.push(`${path}[${i}]: 期望 ${e}，实际 ${a}`)
    }
  }
}

function diffObjects(expected, actual, path, diffs, { subset }) {
  const exp = expected ?? {}
  const act = actual ?? {}
  for (const key of Object.keys(exp).sort()) {
    const next = path ? `${path}.${key}` : key
    if (!(key in act)) {
      diffs.push(`${next}: 实际缺少`)
      continue
    }
    const e = exp[key]
    const a = act[key]
    if (e && typeof e === 'object' && !Array.isArray(e)) diffObjects(e, a, next, diffs, { subset })
    else if (Array.isArray(e)) diffLists(e, Array.isArray(a) ? a : [], next, diffs, { allowExtra: false })
    else if (JSON.stringify(e) !== JSON.stringify(a)) diffs.push(`${next}: 期望 ${formatValue(e)}，实际 ${formatValue(a)}`)
  }
  if (!subset) {
    for (const key of Object.keys(act).sort()) {
      if (!(key in exp)) diffs.push(`${path ? `${path}.` : ''}${key}: 期望没有该键，实际存在`)
    }
  }
}

/**
 * 比对两份轨迹。返回 { ok, dimensions: { commands, rpc, steps, ui, persistence, disk }, diffs }。
 * 约定：
 *  - commands / rpc（sequence 维度）：顺序必须一致，乱序组内可任意；
 *  - steps：若任一侧提供，则逐项比对 id + action + target；
 *  - ui.controls：按 id 对齐，expected 中列出的控件必须存在且 label/visible/enabled 一致，actual 允许多出；
 *  - ui.screenshots：文件存在性 + 数量逐一核对（不做像素比较）；
 *  - persistence：expected 列出的键必须值一致（actual 允许多出）；
 *  - disk：expected 列出的文件必须存在且 sha256 一致（actual 允许多出，除非 strictDisk）。
 */
export function compareTraces(expectedRaw, actualRaw, { sandboxExpected, sandboxActual, strictDisk = false } = {}) {
  const expected = normalizeTrace(expectedRaw, { sandbox: sandboxExpected })
  const actual = normalizeTrace(actualRaw, { sandbox: sandboxActual })
  const dimensions = {}
  const diffs = []

  const seq = (name) => {
    const before = diffs.length
    diffLists(expected[name] ?? [], actual[name] ?? [], name, diffs, { allowExtra: true })
    dimensions[name] = diffs.length === before
  }
  seq('commands')
  seq('rpc')
  seq('steps')

  // UI 控件按 id 对齐
  {
    const before = diffs.length
    const expControls = expected.ui?.controls ?? []
    const actControls = actual.ui?.controls ?? []
    const actById = new Map(actControls.map((c) => [c.id, c]))
    for (const c of expControls) {
      const got = actById.get(c.id)
      if (!got) {
        diffs.push(`ui.controls.${c.id}: 实际缺少`)
        continue
      }
      for (const field of ['label', 'visible', 'enabled']) {
        if (field in c && JSON.stringify(c[field]) !== JSON.stringify(got[field])) {
          diffs.push(`ui.controls.${c.id}.${field}: 期望 ${formatValue(c[field])}，实际 ${formatValue(got[field])}`)
        }
      }
    }
    const expShots = expected.ui?.screenshots ?? []
    const actShots = actual.ui?.screenshots ?? []
    if (expShots.length && actShots.length < expShots.length) {
      diffs.push(`ui.screenshots: 期望至少 ${expShots.length} 张，实际 ${actShots.length} 张`)
    }
    dimensions.ui = diffs.length === before
  }

  {
    const before = diffs.length
    diffObjects(expected.persistence ?? {}, actual.persistence ?? {}, 'persistence', diffs, { subset: true })
    dimensions.persistence = diffs.length === before
  }

  {
    const before = diffs.length
    const exp = expected.disk ?? {}
    const act = actual.disk ?? {}
    for (const key of Object.keys(exp).sort()) {
      if (!(key in act)) diffs.push(`disk.${key}: 实际缺少`)
      else if (exp[key] !== act[key]) diffs.push(`disk.${key}: 内容与期望不一致`)
    }
    if (strictDisk) {
      for (const key of Object.keys(act).sort()) {
        if (!(key in exp)) diffs.push(`disk.${key}: 期望没有该文件，实际存在`)
      }
    }
    dimensions.disk = diffs.length === before
  }

  return { ok: diffs.length === 0, dimensions, diffs }
}

/* ---------------- CLI ---------------- */

function argValue(args, name) {
  const idx = args.indexOf(name)
  return idx >= 0 ? args[idx + 1] : undefined
}

function cmdFixture(args) {
  const manifest = createSandbox({
    label: argValue(args, '--label') ?? 'scenario',
    out: argValue(args, '--out'),
    seed: argValue(args, '--seed'),
  })
  console.log(JSON.stringify(manifest, null, 2))
}

function cmdSnapshot(args) {
  const root = argValue(args, '--root')
  const out = argValue(args, '--out')
  if (!root || !out) throw new Error('snapshot 需要 --root <目录> 与 --out <文件>')
  if (!existsSync(root)) throw new Error(`快照目录不存在：${root}`)
  const files = snapshotDir(root)
  writeFileSync(resolve(out), `${JSON.stringify({ schemaVersion: 1, disk: files }, null, 2)}\n`)
  console.log(`已写入磁盘快照：${out}（${Object.keys(files).length} 个文件）`)
}

function cmdCompare(args) {
  const expectedPath = argValue(args, '--expected')
  const actualPath = argValue(args, '--actual')
  if (!expectedPath || !actualPath) throw new Error('compare 需要 --expected <基线.json> 与 --actual <实测.json>')
  const expected = JSON.parse(readFileSync(resolve(expectedPath), 'utf8'))
  const actual = JSON.parse(readFileSync(resolve(actualPath), 'utf8'))
  const result = compareTraces(expected, actual, {
    sandboxExpected: expected.sandbox,
    sandboxActual: actual.sandbox,
    strictDisk: args.includes('--strict-disk'),
  })
  const report = {
    schemaVersion: 1,
    expected: expectedPath,
    actual: actualPath,
    scenario: expected.scenario ?? actual.scenario ?? '',
    ok: result.ok,
    dimensions: result.dimensions,
    diffs: result.diffs,
  }
  const reportOut = argValue(args, '--report')
  if (reportOut) writeFileSync(resolve(reportOut), `${JSON.stringify(report, null, 2)}\n`)
  if (result.ok) {
    console.log(`影子比对通过：${report.scenario || '(未命名场景)'}（commands/rpc/steps/ui/persistence/disk 全部一致）`)
    return
  }
  console.error(`影子比对失败：${report.scenario || '(未命名场景)'}，${result.diffs.length} 处差异`)
  for (const line of result.diffs.slice(0, 30)) console.error(`  - ${line}`)
  if (result.diffs.length > 30) console.error(`  … 其余 ${result.diffs.length - 30} 条见 ${reportOut ?? '--report 输出'}`)
  process.exitCode = 1
}

function main() {
  const [sub, ...rest] = process.argv.slice(2)
  if (sub === 'fixture') cmdFixture(rest)
  else if (sub === 'snapshot') cmdSnapshot(rest)
  else if (sub === 'compare') cmdCompare(rest)
  else {
    console.error('用法：fixture | snapshot | compare（见脚本头部注释）')
    process.exitCode = 2
  }
}

const isEntry = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)
if (isEntry) main()
