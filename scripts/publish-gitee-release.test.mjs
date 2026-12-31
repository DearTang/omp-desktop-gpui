import test from 'node:test'
import assert from 'node:assert/strict'
import { assertInstallerName, buildChecksumText, normalizeVersion } from './publish-gitee-release.mjs'

test('normalizeVersion 去 v 前缀并拒绝非 semver', () => {
  assert.equal(normalizeVersion('v2.21.0'), '2.21.0')
  assert.equal(normalizeVersion('2.21.0'), '2.21.0')
  assert.throws(() => normalizeVersion(''), /不能为空/)
  assert.throws(() => normalizeVersion('abc'), /不是有效 semver/)
})

test('assertInstallerName 只接受精确版本安装器', () => {
  assert.equal(
    assertInstallerName('OMP-Desktop-GPUI-2.21.0-windows-x64-setup.exe', '2.21.0'),
    'OMP-Desktop-GPUI-2.21.0-windows-x64-setup.exe',
  )
  assert.throws(
    () => assertInstallerName('OMP-Desktop-GPUI-2.20.0-windows-x64-setup.exe', '2.21.0'),
    /与版本不匹配/,
  )
  assert.throws(
    () => assertInstallerName('OMP-Desktop-GPUI-2.21.0-windows-x64.zip', '2.21.0'),
    /与版本不匹配/,
  )
})

test('buildChecksumText 输出 sha256sum 兼容格式', () => {
  const text = buildChecksumText([
    { name: 'a-setup.exe', sha256: '1'.repeat(64) },
    { name: 'a.zip', sha256: '2'.repeat(64) },
  ])
  assert.equal(text, `${'1'.repeat(64)}  a-setup.exe\n${'2'.repeat(64)}  a.zip\n`)
})
