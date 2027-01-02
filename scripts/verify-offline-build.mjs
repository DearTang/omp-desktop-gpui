#!/usr/bin/env node
/**
 * 离线构建验证：先 cargo fetch --locked 拉齐依赖，再 --offline 编译检查整个 workspace。
 * 用法：node scripts/verify-offline-build.mjs
 */
import { spawnSync } from 'node:child_process'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..')

function run(args) {
  const result = spawnSync('cargo', args, { cwd: ROOT, stdio: 'inherit' })
  if (result.error) throw result.error
  if (result.status !== 0) process.exit(result.status ?? 1)
}

run(['fetch', '--locked'])
run(['check', '--workspace', '--locked', '--offline'])
console.log('离线构建检查通过：cargo fetch --locked + cargo check --workspace --locked --offline')
