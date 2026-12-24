#!/usr/bin/env node
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFile, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_PATH = fileURLToPath(import.meta.url)
const ROOT = resolve(dirname(SCRIPT_PATH), '..')
const PACKAGE_PREFIX = 'OMP-Desktop-GPUI'

// 版本唯一来源：desktop-gpui/Cargo.toml（GPUI 独立项目，不再依赖 version-sync）
async function readCargoVersion(root = ROOT) {
  const cargo = await readFile(join(root, 'desktop-gpui', 'Cargo.toml'), 'utf8')
  const section = cargo.match(/\[package\]([\s\S]*?)(?=\n\[|$)/)?.[1] ?? ''
  const version = section.match(/^\s*version\s*=\s*"([^"]+)"/m)?.[1]
  if (!version) throw new Error('无法读取 desktop-gpui/Cargo.toml 项目版本')
  return version
}

export function packagePaths(root, version) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) {
    throw new Error(`GPUI 测试包只接受 X.Y.Z 版本号，收到：${version}`)
  }
  const testVersion = `${version}-test`
  const directoryName = `${PACKAGE_PREFIX}-${testVersion}`
  const outputDir = join(root, 'artifacts', 'gpui-test')
  return {
    version: testVersion,
    directoryName,
    outputDir,
    stagingDir: join(outputDir, directoryName),
    zipPath: join(outputDir, `${directoryName}-windows-x64.zip`),
    checksumPath: join(outputDir, `${directoryName}-windows-x64.zip.sha256`),
  }
}

export function archiveChecksum(paths, digest) {
  return `${digest}  ${paths.zipPath.split(/[\\/]/).pop()}\n`
}

export async function sha256File(path) {
  const hash = createHash('sha256')
  hash.update(await readFile(path))
  return hash.digest('hex')
}

export async function writePackageMetadata(stagingDir, version) {
  await writeFile(join(stagingDir, 'README.md'), [
    `# OMP Desktop GPUI ${version}`,
    '',
    'Windows x64 便携测试包，仅供真机验收，不是正式发布版。',
    '',
    '## 使用',
    '',
    '1. 将整个 ZIP 解压到同一个目录。',
    '2. 确保本机已安装并登录 omp。',
    '3. 双击 `desktop-gpui.exe` 启动。',
    '',
    '测试包使用 `com.argustang.ompdesktop.test` 数据目录，',
    '不会读取或覆盖正式版 `com.argustang.ompdesktop` 的配置与会话。',
    '',
    '本包不包含 omp、不提供安装器、开始菜单项或自动更新。',
    '',
  ].join('\n'), 'utf8')
  const files = ['desktop-gpui.exe', 'README.md']
  const lines = await Promise.all(files.map(async (name) => {
    const digest = await sha256File(join(stagingDir, name))
    return `${digest}  ${name}`
  }))
  await writeFile(join(stagingDir, 'SHA256SUMS.txt'), `${lines.join('\n')}\n`, 'utf8')
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: ROOT,
    encoding: 'utf8',
    stdio: 'inherit',
    ...options,
  })
  if (result.error) throw result.error
  if (result.status !== 0) {
    throw new Error(`${command} ${args.join(' ')} 失败，退出码 ${result.status}`)
  }
  return result
}

async function findExecutable(root) {
  const metadata = run('cargo', [
    'metadata',
    '--format-version', '1',
    '--no-deps',
    '--locked',
    '--offline',
  ], { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] })
  const parsed = JSON.parse(metadata.stdout)
  return join(parsed.target_directory, 'release', 'desktop-gpui.exe')
}

export async function packageGpuiTest(root = ROOT) {
  const version = await readCargoVersion(root)
  const paths = packagePaths(root, version)
  console.log(`[gpui-test] 目标版本：${paths.version}`)
  const executable = await findExecutable(root)
  console.log(`[gpui-test] 构建隔离测试渠道：OMP_BUILD_CHANNEL=test`)
  run('cargo', [
    'build',
    '--manifest-path', join(root, 'Cargo.toml'),
    '-p', 'desktop-gpui',
    '--bin', 'desktop-gpui',
    '--release',
    '--locked',
    '--offline',
  ], { cwd: root, env: { ...process.env, OMP_BUILD_CHANNEL: 'test' } })
  await readFile(executable).catch((error) => {
    throw new Error(`构建后未找到 ${executable}：${error.message}`)
  })

  await rm(paths.stagingDir, { recursive: true, force: true })
  await rm(paths.zipPath, { force: true })
  await rm(paths.checksumPath, { force: true })
  await mkdir(paths.stagingDir, { recursive: true })
  await copyFile(executable, join(paths.stagingDir, 'desktop-gpui.exe'))
  await writePackageMetadata(paths.stagingDir, paths.version)
  run('powershell', [
    '-NoProfile', '-ExecutionPolicy', 'Bypass',
    '-File', join(ROOT, 'scripts', 'package-gpui-archive.ps1'),
    '-Mode', 'create',
    '-Source', paths.stagingDir,
    '-Destination', paths.zipPath,
  ])
  const zipDigest = await sha256File(paths.zipPath)
  await writeFile(paths.checksumPath, archiveChecksum(paths, zipDigest), 'utf8')

  const listing = run('powershell', [
    '-NoProfile', '-ExecutionPolicy', 'Bypass',
    '-File', join(ROOT, 'scripts', 'package-gpui-archive.ps1'),
    '-Mode', 'check',
    '-Source', paths.stagingDir,
    '-Destination', paths.zipPath,
  ], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] })
  const expected = [
    `${paths.directoryName}/desktop-gpui.exe`,
    `${paths.directoryName}/README.md`,
    `${paths.directoryName}/SHA256SUMS.txt`,
  ]
  const entries = JSON.parse(listing.stdout)
  for (const entry of expected) {
    if (!entries.includes(entry)) throw new Error(`ZIP 缺少 ${entry}`)
  }
  console.log(`[gpui-test] 产物：${paths.zipPath}`)
  console.log(`[gpui-test] SHA256：${zipDigest}`)
  return paths
}

if (process.argv[1] && resolve(process.argv[1]) === SCRIPT_PATH) {
  packageGpuiTest().catch((error) => {
    console.error(`[gpui-test] ${error.message}`)
    process.exitCode = 1
  })
}
