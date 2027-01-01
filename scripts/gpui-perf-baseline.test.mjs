import test from 'node:test'
import assert from 'node:assert/strict'
import { compareBudget, median, pickLatestArtifacts } from './gpui-perf-baseline.mjs'

test('median 处理奇数与偶数样本', () => {
  assert.equal(median([]), 0)
  assert.equal(median([900]), 900)
  assert.equal(median([1200, 900, 1000]), 1000)
  assert.equal(median([100, 200]), 150)
})

test('pickLatestArtifacts 选最新版本的 zip 与 setup', () => {
  const latest = pickLatestArtifacts([
    'OMP-Desktop-GPUI-2.21.1-test-windows-x64.zip',
    'OMP-Desktop-GPUI-2.22.0-test-windows-x64-setup.exe',
    'OMP-Desktop-GPUI-2.22.0-test-windows-x64.zip',
    'OMP-Desktop-GPUI-2.21.1-test-windows-x64-setup.exe',
    'OMP-Desktop-GPUI-2.22.0-test-windows-x64.zip.sha256',
  ])
  assert.equal(latest.zip, 'OMP-Desktop-GPUI-2.22.0-test-windows-x64.zip')
  assert.equal(latest.setup, 'OMP-Desktop-GPUI-2.22.0-test-windows-x64-setup.exe')
  assert.deepEqual(pickLatestArtifacts([]), { zip: null, setup: null })
})

test('pickLatestArtifacts 按版本号数值比较（2.10.0 比 2.9.0 新）', () => {
  const latest = pickLatestArtifacts([
    'OMP-Desktop-GPUI-2.9.0-test-windows-x64.zip',
    'OMP-Desktop-GPUI-2.10.0-test-windows-x64.zip',
  ])
  assert.equal(latest.zip, 'OMP-Desktop-GPUI-2.10.0-test-windows-x64.zip')
})

test('compareBudget 只比较有实测值的项并报告超预算', () => {
  const budget = { release_exe_bytes: 1000, zip_bytes: 500, cli_cold_start_ms: 300 }
  assert.deepEqual(compareBudget({ release_exe_bytes: 1000, cli_cold_start_ms: 250 }, budget), [])
  const errors = compareBudget({ release_exe_bytes: 1200, cli_cold_start_ms: 400 }, budget)
  assert.equal(errors.length, 2, errors.join('\n'))
  assert.ok(errors.some((error) => error.includes('release_exe_bytes') && error.includes('字节')))
  assert.ok(errors.some((error) => error.includes('cli_cold_start_ms') && error.includes('毫秒')))
})
