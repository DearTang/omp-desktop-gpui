import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { archiveChecksum, packagePaths, sha256File, writePackageMetadata } from './package-gpui-test.mjs'

const ARCHIVE_SCRIPT = join(dirname(fileURLToPath(import.meta.url)), 'package-gpui-archive.ps1')

test('测试包路径使用完整测试版本与独立产物目录', () => {
  const root = join(tmpdir(), 'gpui-package-root')
  const paths = packagePaths(root, '2.15.3')
  assert.equal(paths.version, '2.15.3-test')
  assert.equal(paths.directoryName, 'OMP-Desktop-GPUI-2.15.3-test')
  assert.equal(paths.outputDir, join(root, 'artifacts', 'gpui-test'))
  assert.equal(paths.zipPath, join(paths.outputDir, `${paths.directoryName}-windows-x64.zip`))
})

test('非法版本号不会产生测试包路径', () => {
  assert.throws(() => packagePaths(tmpdir(), '2.15.3-test'), /X\.Y\.Z/)
  assert.throws(() => packagePaths(tmpdir(), '../../release'), /X\.Y\.Z/)
})

test('正式渠道便携包路径使用正式目录且不带测试后缀', () => {
  const root = join(tmpdir(), 'gpui-package-root')
  const paths = packagePaths(root, '2.15.3', 'release')
  assert.equal(paths.version, '2.15.3')
  assert.equal(paths.directoryName, 'OMP-Desktop-GPUI-2.15.3')
  assert.equal(paths.outputDir, join(root, 'artifacts', 'gpui'))
  assert.equal(paths.zipPath, join(paths.outputDir, 'OMP-Desktop-GPUI-2.15.3-windows-x64.zip'))
})

test('正式渠道便携包说明指向正式数据目录', async () => {
  const stagingDir = await mkdtemp(join(tmpdir(), 'gpui-package-release-'))
  try {
    await writeFile(join(stagingDir, 'desktop-gpui.exe'), 'fixture executable')
    await writePackageMetadata(stagingDir, '2.15.3', 'release')
    const readme = await readFile(join(stagingDir, 'README.md'), 'utf8')
    assert.match(readme, /OMP Desktop GPUI 2\.15\.3/)
    assert.match(readme, /com\.argustang\.ompdesktop/)
    assert.doesNotMatch(readme, /ompdesktop\.test/)
    assert.match(readme, /不包含 omp/)
  } finally {
    await rm(stagingDir, { recursive: true, force: true })
  }
})

test('外部哈希清单使用可在产物目录直接校验的相对文件名', async () => {
  const paths = packagePaths(tmpdir(), '2.15.3')
  assert.equal(
    archiveChecksum(paths, 'a'.repeat(64)),
    `${'a'.repeat(64)}  OMP-Desktop-GPUI-2.15.3-test-windows-x64.zip\n`,
  )
})

test('便携包说明与哈希清单覆盖可执行文件和说明文件', async () => {
  const stagingDir = await mkdtemp(join(tmpdir(), 'gpui-package-'))
  try {
    await writeFile(join(stagingDir, 'desktop-gpui.exe'), 'fixture executable')
    await writePackageMetadata(stagingDir, '2.15.3-test')
    const readme = await readFile(join(stagingDir, 'README.md'), 'utf8')
    assert.match(readme, /OMP Desktop GPUI 2\.15\.3-test/)
    assert.match(readme, /com\.argustang\.ompdesktop\.test/)
    assert.match(readme, /不包含 omp/)
    const executableHash = await sha256File(join(stagingDir, 'desktop-gpui.exe'))
    const readmeHash = await sha256File(join(stagingDir, 'README.md'))
    const sums = await readFile(join(stagingDir, 'SHA256SUMS.txt'), 'utf8')
    assert.match(sums, new RegExp(`^${executableHash}  desktop-gpui\\.exe$`, 'm'))
    assert.match(sums, new RegExp(`^${readmeHash}  README\\.md$`, 'm'))
    const zipPath = join(dirname(stagingDir), 'package.zip')
    const created = spawnSync('powershell', [
      '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ARCHIVE_SCRIPT,
      '-Mode', 'create', '-Source', stagingDir, '-Destination', zipPath,
    ], { encoding: 'utf8' })
    assert.equal(created.status, 0, created.stderr)
    const checked = spawnSync('powershell', [
      '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ARCHIVE_SCRIPT,
      '-Mode', 'check', '-Source', stagingDir, '-Destination', zipPath,
    ], { encoding: 'utf8' })
    assert.equal(checked.status, 0, checked.stderr)
    const entries = JSON.parse(checked.stdout)
    const base = stagingDir.split(/[\\/]/).pop()
    for (const name of ['desktop-gpui.exe', 'README.md', 'SHA256SUMS.txt']) {
      assert.ok(entries.includes(`${base}/${name}`))
    }
    const extracted = await mkdtemp(join(tmpdir(), 'gpui-package-extracted-'))
    try {
      const result = spawnSync('powershell', [
        '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ARCHIVE_SCRIPT,
        '-Mode', 'extract', '-Source', extracted, '-Destination', zipPath,
      ], { encoding: 'utf8' })
      assert.equal(result.status, 0, result.stderr)
      for (const name of ['desktop-gpui.exe', 'README.md', 'SHA256SUMS.txt']) {
        assert.equal(await readFile(join(extracted, base, name), 'utf8'), await readFile(join(stagingDir, name), 'utf8'))
      }
    } finally {
      await rm(extracted, { recursive: true, force: true })
    }
    await rm(zipPath, { force: true })
  } finally {
    await rm(stagingDir, { recursive: true, force: true })
  }
})

