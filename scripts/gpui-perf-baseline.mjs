#!/usr/bin/env node
/**
 * GPUI 性能基线：测量 release exe / 测试包体积与 CLI 冷启动耗时，并对照预算阻断回退。
 *
 * 用法：
 *   node scripts/gpui-perf-baseline.mjs            # 打印测量值
 *   node scripts/gpui-perf-baseline.mjs --write    # 写入 docs/perf-baseline.json
 *   node scripts/gpui-perf-baseline.mjs --check    # 对照 scripts/gpui-perf-budget.json，超预算失败
 * 选项：--exe <path> --artifacts <dir> --runs <n>
 */
import { spawnSync } from 'node:child_process'
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_PATH = fileURLToPath(import.meta.url)
const ROOT = resolve(dirname(SCRIPT_PATH), '..')
const BUDGET_PATH = join(ROOT, 'scripts', 'gpui-perf-budget.json')
const BASELINE_PATH = join(ROOT, 'docs', 'perf-baseline.json')

export function median(values) {
  if (values.length === 0) return 0
  const sorted = [...values].sort((a, b) => a - b)
  const mid = Math.floor(sorted.length / 2)
  return sorted.length % 2 === 0 ? Math.round((sorted[mid - 1] + sorted[mid]) / 2) : sorted[mid]
}

/** 从 artifacts/gpui-test 目录挑选最新版本的 zip 与 setup 安装包。 */
export function pickLatestArtifacts(files) {
  const versionKey = (name) => {
    const match = name.match(/(\d+)\.(\d+)\.(\d+)/)
    return match ? match.slice(1).map(Number) : [0, 0, 0]
  }
  const pick = (suffix) => {
    const matches = files.filter((name) => name.endsWith(suffix))
    if (matches.length === 0) return null
    // 按版本号数值比较：字符串排序会把 2.9.0 排在 2.10.0 之后。
    return matches
      .sort((a, b) => {
        const left = versionKey(a)
        const right = versionKey(b)
        for (let index = 0; index < 3; index += 1) {
          if (left[index] !== right[index]) return left[index] - right[index]
        }
        return a.localeCompare(b)
      })
      .pop()
  }
  return {
    zip: pick('-windows-x64.zip'),
    setup: pick('-windows-x64-setup.exe'),
  }
}

const UNIT_BY_SUFFIX = [
  ['_bytes', '字节'],
  ['_ms', '毫秒'],
]

/** 比较实测值与预算；缺失的预算项跳过，超预算返回中文错误列表。 */
export function compareBudget(measured, budget) {
  const errors = []
  for (const [key, limit] of Object.entries(budget)) {
    const actual = measured[key]
    if (typeof actual !== 'number') continue
    if (actual > limit) {
      const unit = UNIT_BY_SUFFIX.find(([suffix]) => key.endsWith(suffix))?.[1] ?? ''
      errors.push(`${key}: 实测 ${actual}${unit} 超过预算 ${limit}${unit}`)
    }
  }
  return errors
}

function cargoTargetDir() {
  const result = spawnSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], {
    cwd: ROOT,
    encoding: 'utf8',
  })
  if (result.status === 0) {
    try {
      return JSON.parse(result.stdout).target_directory
    } catch {
      // 回退到默认目录
    }
  }
  return join(ROOT, 'target')
}

function argValue(args, name, fallback) {
  const index = args.indexOf(name)
  return index >= 0 && args[index + 1] ? args[index + 1] : fallback
}

function measureCliColdStart(exe, runs) {
  const samples = []
  for (let index = 0; index < runs; index += 1) {
    const started = process.hrtime.bigint()
    // --no-start：探测绝不能冷启动整个桌面端（拉起的 GUI 不回收集，且把 GUI 启动算进 CLI 耗时）。
    const result = spawnSync(exe, ['control', '--action', 'control.capabilities', '--no-start'], {
      encoding: 'utf8',
      timeout: 30_000,
    })
    const elapsedMs = Number(process.hrtime.bigint() - started) / 1_000_000
    if (result.status !== 0) {
      return null
    }
    samples.push(Math.round(elapsedMs))
  }
  return { median: median(samples), samples }
}

function main() {
  const args = process.argv.slice(2)
  const exe = resolve(argValue(args, '--exe', join(cargoTargetDir(), 'release', 'desktop-gpui.exe')))
  const artifactsDir = resolve(argValue(args, '--artifacts', join(ROOT, 'artifacts', 'gpui-test')))
  const runs = Math.max(1, Number(argValue(args, '--runs', '3')))

  const measured = {}
  if (existsSync(exe)) {
    measured.release_exe_bytes = statSync(exe).size
    const cold = measureCliColdStart(exe, runs)
    if (cold) {
      measured.cli_cold_start_ms = cold.median
      measured.cli_cold_start_samples_ms = cold.samples
    } else {
      console.warn('没有运行中的桌面实例：跳过 cli_cold_start_ms 测量（探测不自动冷启动应用）')
    }
  } else {
    console.warn(`未找到 release exe：${exe}（跳过体积与冷启动测量；先 cargo build -p desktop-gpui --release）`)
  }
  if (existsSync(artifactsDir)) {
    const latest = pickLatestArtifacts(readdirSync(artifactsDir))
    for (const [key, name] of [
      ['zip_bytes', latest.zip],
      ['setup_bytes', latest.setup],
    ]) {
      if (name) measured[key] = statSync(join(artifactsDir, name)).size
    }
    measured.artifact_zip = latest.zip
    measured.artifact_setup = latest.setup
  }

  const summary = JSON.stringify(measured, null, 2)
  console.log(summary)

  if (args.includes('--write')) {
    const baseline = {
      measuredAt: new Date().toISOString(),
      ...measured,
    }
    writeFileSync(BASELINE_PATH, `${JSON.stringify(baseline, null, 2)}\n`, 'utf8')
    console.log(`已写入 ${BASELINE_PATH}`)
  }
  if (args.includes('--check')) {
    const budget = JSON.parse(readFileSync(BUDGET_PATH, 'utf8'))
    const errors = compareBudget(measured, budget)
    if (errors.length) {
      console.error('GPUI 性能预算检查失败：')
      for (const error of errors) console.error(`  - ${error}`)
      process.exitCode = 1
    } else {
      console.log('GPUI 性能预算检查通过')
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === SCRIPT_PATH) {
  try {
    main()
  } catch (error) {
    console.error(error.message || error)
    process.exitCode = 1
  }
}
