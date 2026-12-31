import assert from 'node:assert/strict'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { installerPaths, nsisDefines } from './package-gpui-installer.mjs'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..')

test('安装包路径与图标来自测试版本和仓库图标目录', () => {
  const paths = installerPaths(ROOT, '2.20.0-test')
  assert.equal(
    paths.installerPath,
    join(ROOT, 'artifacts', 'gpui-test', 'OMP-Desktop-GPUI-2.20.0-test-windows-x64-setup.exe'),
  )
  assert.equal(
    paths.checksumPath,
    join(ROOT, 'artifacts', 'gpui-test', 'OMP-Desktop-GPUI-2.20.0-test-windows-x64-setup.exe.sha256'),
  )
  assert.equal(paths.iconPath, join(ROOT, 'desktop-gpui', 'icons', 'icon.ico'))
  assert.equal(paths.scriptPath, join(ROOT, 'scripts', 'gpui-installer.nsi'))
})

test('非测试版本不会生成安装包路径', () => {
  assert.throws(() => installerPaths(ROOT, '2.20.0'), /X\.Y\.Z-test/)
})

test('正式渠道安装包路径使用正式目录与版本号原样', () => {
  const paths = installerPaths(ROOT, '2.20.0', 'release')
  assert.equal(
    paths.installerPath,
    join(ROOT, 'artifacts', 'gpui', 'OMP-Desktop-GPUI-2.20.0-windows-x64-setup.exe'),
  )
  assert.equal(
    paths.checksumPath,
    join(ROOT, 'artifacts', 'gpui', 'OMP-Desktop-GPUI-2.20.0-windows-x64-setup.exe.sha256'),
  )
  assert.throws(() => installerPaths(ROOT, '2.20.0-test', 'release'), /X\.Y\.Z/)
})

test('正式渠道 NSIS 定义使用正式标识与产品名', () => {
  const defines = nsisDefines({
    version: '2.20.0',
    sourceExe: 'G:/stage/desktop-gpui.exe',
    iconPath: 'F:/repo/desktop-gpui/icons/icon.ico',
    outFile: 'F:/repo/artifacts/gpui/setup.exe',
    channel: 'release',
  })
  assert.deepEqual(defines, [
    '/DAPP_ID=com.argustang.ompdesktop',
    '/DPRODUCT_NAME=OMP Desktop',
    '/DPRODUCT_VERSION=2.20.0',
    '/DAPP_ICON=F:/repo/desktop-gpui/icons/icon.ico',
    '/DSOURCE_EXE=G:/stage/desktop-gpui.exe',
    '/DOUT_FILE=F:/repo/artifacts/gpui/setup.exe',
  ])
})

test('NSIS 定义传递测试渠道标识、图标与输入输出路径', () => {
  const defines = nsisDefines({
    version: '2.20.0-test',
    sourceExe: 'G:/stage/desktop-gpui.exe',
    iconPath: 'F:/repo/desktop-gpui/icons/icon.ico',
    outFile: 'F:/repo/artifacts/gpui-test/setup.exe',
  })
  assert.deepEqual(defines, [
    '/DAPP_ID=com.argustang.ompdesktop.test',
    '/DPRODUCT_NAME=OMP Desktop Test',
    '/DPRODUCT_VERSION=2.20.0-test',
    '/DAPP_ICON=F:/repo/desktop-gpui/icons/icon.ico',
    '/DSOURCE_EXE=G:/stage/desktop-gpui.exe',
    '/DOUT_FILE=F:/repo/artifacts/gpui-test/setup.exe',
  ])
})
