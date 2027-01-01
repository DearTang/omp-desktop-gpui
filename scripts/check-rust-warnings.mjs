#!/usr/bin/env node
/**
 * Rust 编译警告预算门禁：统计 workspace 自身 crate 的唯一编译警告数，超过预算即失败。
 * 预算来源：scripts/rust-warning-budget.json（用 --update 重写基线）。
 * 用法：node scripts/check-rust-warnings.mjs [--update]
 */
import { spawnSync } from 'node:child_process'
import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_PATH = fileURLToPath(import.meta.url)
const ROOT = resolve(dirname(SCRIPT_PATH), '..')
const BUDGET_PATH = join(ROOT, 'scripts', 'rust-warning-budget.json')

/** 从 cargo --message-format=json 输出里统计 workspace 各 crate 的去重警告数。 */
export function parseWarningCounts(jsonLines) {
  const seen = new Map()
  for (const line of jsonLines) {
    if (!line.trim().startsWith('{')) continue
    let record
    try {
      record = JSON.parse(line)
    } catch {
      continue
    }
    if (record.reason !== 'compiler-message') continue
    const message = record.message
    if (!message || message.level !== 'warning') continue
    const packageId = String(record.package_id ?? '')
    // 只统计 workspace 路径依赖（path+file://...#version）；registry/git 依赖不计入。
    if (!packageId.startsWith('path+')) continue
    const crate = packageId.split('#')[0].split('/').pop() ?? ''
    if (!crate) continue
    const key = `${crate}|${message.rendered ?? message.message ?? ''}`
    if (!seen.has(crate)) seen.set(crate, new Set())
    seen.get(crate).add(key)
  }
  const counts = {}
  for (const [crate, keys] of seen) counts[crate] = keys.size
  return counts
}

/** 比较实测警告数与预算，返回超预算/未登记的错误列表。 */
export function checkBudgets(counts, budget) {
  const errors = []
  for (const [crate, limit] of Object.entries(budget)) {
    const actual = counts[crate] ?? 0
    if (actual > limit) {
      errors.push(`${crate}: 警告 ${actual} 条超过预算 ${limit}（新增 ${actual - limit}）`)
    }
  }
  for (const [crate, actual] of Object.entries(counts)) {
    if (!(crate in budget)) {
      errors.push(`${crate}: 未登记警告预算（当前 ${actual} 条）`)
    }
  }
  return errors
}

function runCargoCheck() {
  const result = spawnSync(
    'cargo',
    ['check', '--workspace', '--all-targets', '--locked', '--offline', '--message-format=json'],
    { cwd: ROOT, encoding: 'utf8', maxBuffer: 256 * 1024 * 1024 },
  )
  if (result.error) throw result.error
  if (result.status !== 0) {
    const stderr = result.stderr ?? ''
    throw new Error(`cargo check 失败（exit ${result.status}）：\n${stderr.slice(-2000)}`)
  }
  return (result.stdout ?? '').split(/\r?\n/)
}

if (process.argv[1] && resolve(process.argv[1]) === SCRIPT_PATH) {
  try {
    const counts = parseWarningCounts(runCargoCheck())
    if (process.argv.includes('--update')) {
      const budget = Object.fromEntries(Object.entries(counts).sort(([a], [b]) => a.localeCompare(b)))
      writeFileSync(BUDGET_PATH, `${JSON.stringify(budget, null, 2)}\n`, 'utf8')
      console.log(`警告预算已更新：${JSON.stringify(budget)}`)
    } else {
      const budget = JSON.parse(readFileSync(BUDGET_PATH, 'utf8'))
      const errors = checkBudgets(counts, budget)
      if (errors.length) {
        console.error('Rust 警告预算检查失败：')
        for (const error of errors) console.error(`  - ${error}`)
        process.exitCode = 1
      } else {
        console.log(
          `Rust 警告预算检查通过：${Object.entries(counts)
            .map(([crate, count]) => `${crate} ${count}/${budget[crate]}`)
            .join('，')}`,
        )
      }
    }
  } catch (error) {
    console.error(error.message || error)
    process.exitCode = 1
  }
}
