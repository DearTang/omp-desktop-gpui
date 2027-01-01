import test from 'node:test'
import assert from 'node:assert/strict'
import { checkBudgets, parseWarningCounts } from './check-rust-warnings.mjs'

function messageLine(packageId, rendered, level = 'warning') {
  return JSON.stringify({
    reason: 'compiler-message',
    package_id: packageId,
    message: { level, rendered },
  })
}

test('parseWarningCounts 只统计 workspace 路径包并按渲染文本去重', () => {
  const lines = [
    messageLine('path+file:///F:/proj/omp-core#0.1.0', 'warning: unused variable'),
    messageLine('path+file:///F:/proj/omp-core#0.1.0', 'warning: unused variable'),
    messageLine('path+file:///F:/proj/omp-core#0.1.0', 'warning: dead code'),
    messageLine('path+file:///F:/proj/omp-core#0.1.0', 'error: boom', 'error'),
    messageLine('registry+https://github.com/rust-lang/crates.io-index#serde@1.0.0', 'warning: dep'),
    JSON.stringify({ reason: 'compiler-artifact', package_id: 'path+file:///F:/proj/omp-core#0.1.0' }),
    'not json',
  ]
  assert.deepEqual(parseWarningCounts(lines), { 'omp-core': 2 })
})

test('checkBudgets 报告超预算与未登记 crate', () => {
  assert.deepEqual(checkBudgets({ 'omp-core': 2, 'desktop-gpui': 5 }, { 'omp-core': 2, 'desktop-gpui': 5 }), [])
  const errors = checkBudgets({ 'omp-core': 3, 'desktop-gpui': 5, extra: 1 }, { 'omp-core': 2, 'desktop-gpui': 5 })
  assert.equal(errors.length, 2, errors.join('\n'))
  assert.ok(errors.some((error) => error.includes('omp-core') && error.includes('超过预算 2')))
  assert.ok(errors.some((error) => error.includes('extra') && error.includes('未登记')))
})
