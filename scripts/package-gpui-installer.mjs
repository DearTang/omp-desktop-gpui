#!/usr/bin/env node
import { spawnSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdir, readdir, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { channelSpec, packageGpuiPortable, sha256File } from './package-gpui-test.mjs'

const SCRIPT_PATH = fileURLToPath(import.meta.url)
const ROOT = resolve(dirname(SCRIPT_PATH), '..')

export function installerPaths(root, version, channel = 'test') {
  const spec = channelSpec(channel)
  const expected = channel === 'test' ? /^\d+\.\d+\.\d+-test$/ : /^\d+\.\d+\.\d+$/
  if (!expected.test(version)) {
    throw new Error(
      channel === 'test'
        ? `安装包只接受 X.Y.Z-test 测试版本，收到：${version}`
        : `正式安装包只接受 X.Y.Z 版本，收到：${version}`,
    )
  }
  const outputDir = join(root, 'artifacts', spec.outputSubdir)
  const baseName = `OMP-Desktop-GPUI-${version}-windows-x64-setup`
  return {
    installerPath: join(outputDir, `${baseName}.exe`),
    checksumPath: join(outputDir, `${baseName}.exe.sha256`),
    scriptPath: join(root, 'scripts', 'gpui-installer.nsi'),
    iconPath: join(root, 'desktop-gpui', 'icons', 'icon.ico'),
  }
}

export function nsisDefines({ version, sourceExe, iconPath, outFile, channel = 'test' }) {
  const spec = channelSpec(channel)
  return [
    `/DAPP_ID=${spec.appId}`,
    `/DPRODUCT_NAME=${spec.productName}`,
    `/DPRODUCT_VERSION=${version}`,
    `/DAPP_ICON=${iconPath}`,
    `/DSOURCE_EXE=${sourceExe}`,
    `/DOUT_FILE=${outFile}`,
  ]
}

function parseNsisVersion(name) {
  return name
    .replace(/^NSIS-/i, '')
    .split('.')
    .map((part) => parseInt(part, 10) || 0)
}

export async function findMakensis() {
  if (process.env.MAKENSIS) return process.env.MAKENSIS
  const localAppData = process.env.LOCALAPPDATA
  if (localAppData) {
    const tauriDir = join(localAppData, 'tauri')
    // 未版本化的旧缓存目录（NSIS/Bin）优先于 NSIS-* 版本目录
    const plain = join(tauriDir, 'NSIS', 'Bin', 'makensis.exe')
    if (existsSync(plain)) return plain
    try {
      const names = (await readdir(tauriDir, { withFileTypes: true }))
        .filter((entry) => entry.isDirectory() && /^NSIS-/i.test(entry.name))
        .map((entry) => entry.name)
        // 按版本号数字段比较（NSIS-3.13 新于 NSIS-3.9），字典序会选错
        .sort((a, b) => {
          const va = parseNsisVersion(a)
          const vb = parseNsisVersion(b)
          for (let i = 0; i < Math.max(va.length, vb.length); i += 1) {
            const diff = (va[i] ?? 0) - (vb[i] ?? 0)
            if (diff !== 0) return diff
          }
          return 0
        })
        .reverse()
      for (const name of names) {
        const candidate = join(tauriDir, name, 'Bin', 'makensis.exe')
        if (existsSync(candidate)) return candidate
      }
    } catch {
      // 没有 tauri 自带的 NSIS 时回落到 PATH 上的 makensis
    }
  }
  return 'makensis'
}

function run(command, args) {
  const result = spawnSync(command, args, { cwd: ROOT, encoding: 'utf8', stdio: 'inherit' })
  if (result.error) throw result.error
  if (result.status !== 0) {
    throw new Error(`${command} ${args.join(' ')} 失败，退出码 ${result.status}`)
  }
}

export async function packageGpuiInstaller(root = ROOT, channel = 'test') {
  const tag = channel === 'test' ? 'gpui-installer' : 'gpui-release'
  const pkg = await packageGpuiPortable(root, channel)
  const paths = installerPaths(root, pkg.version, channel)
  const makensis = await findMakensis()
  await mkdir(dirname(paths.installerPath), { recursive: true })
  const defines = nsisDefines({
    version: pkg.version,
    sourceExe: join(pkg.stagingDir, 'desktop-gpui.exe'),
    iconPath: paths.iconPath,
    outFile: paths.installerPath,
    channel,
  })
  run(makensis, [...defines, paths.scriptPath])
  const digest = await sha256File(paths.installerPath)
  await writeFile(
    paths.checksumPath,
    `${digest}  ${paths.installerPath.split(/[\\/]/).pop()}\n`,
    'utf8',
  )
  console.log(`[${tag}] 产物：${paths.installerPath}`)
  console.log(`[${tag}] SHA256：${digest}`)
  return { ...paths, version: pkg.version, digest }
}

const cliChannel = process.argv.includes('--release') ? 'release' : 'test'

if (process.argv[1] && resolve(process.argv[1]) === SCRIPT_PATH) {
  packageGpuiInstaller(ROOT, cliChannel).catch((error) => {
    console.error(`[gpui-installer] ${error.message}`)
    process.exitCode = 1
  })
}
