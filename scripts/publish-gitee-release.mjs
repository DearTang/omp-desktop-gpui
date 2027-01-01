#!/usr/bin/env node
/**
 * 为 OMP Desktop GPUI 创建 Gitee release 并上传发布产物。
 *
 * 用法：
 *   node scripts/publish-gitee-release.mjs <version> <notes-file> <installer-path>
 *
 *   version         不带 "v" 前缀的版本号，如 "2.21.0"（tag 为 v2.21.0）
 *   notes-file      Markdown 文件，内容作为 release 正文
 *   installer-path  本次构建的 *-setup.exe；同目录必须有对应便携 ZIP
 *
 * Token 解析（取第一个非空者）：
 *   1. $GITEE_TOKEN 环境变量
 *   2. 仓库根 .gitee-token 文件
 *   3. 仓库根 .gitee-token.json 的 access_token 字段
 * 任何路径都不得把 token 值打印或写进报错。
 */
import { createHash, createPrivateKey, createPublicKey, sign as signEd25519 } from 'node:crypto'
import { existsSync, readFileSync } from 'node:fs'
import { readFile, stat } from 'node:fs/promises'
import { homedir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'

const SCRIPT_PATH = fileURLToPath(import.meta.url)
const ROOT = resolve(dirname(SCRIPT_PATH), '..')
const OWNER = 'argustang'
const REPO = 'omp-desktop-gpui'
const API = `https://gitee.com/api/v5/repos/${OWNER}/${REPO}`
const MAX_ATTEMPTS = 4
const SEMVER_PATTERN = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/
/** 安装器体积下限：正式安装包在 10 MB 量级，低于 1 MiB 一定是构建被截断。 */
const MIN_INSTALLER_BYTES = 1024 * 1024

export function normalizeVersion(rawVersion) {
  const version = String(rawVersion ?? '').trim().replace(/^v/i, '')
  if (!version) throw new Error('发布版本号不能为空')
  if (!SEMVER_PATTERN.test(version)) throw new Error(`发布版本号不是有效 semver：${version}`)
  return version
}

export function installerFileName(version) {
  return `OMP-Desktop-GPUI-${version}-windows-x64-setup.exe`
}

export function zipFileName(version) {
  return `OMP-Desktop-GPUI-${version}-windows-x64.zip`
}

export function assertInstallerName(fileName, version) {
  const expected = installerFileName(version)
  if (fileName !== expected) {
    throw new Error(`安装包文件名 ${fileName} 与版本不匹配，应为 ${expected}`)
  }
  return fileName
}

/** sha256sum 兼容清单：`<64 位十六进制>  <文件名>` 每行一条。 */
export function buildChecksumText(entries) {
  return `${entries.map(({ name, sha256 }) => `${sha256}  ${name}`).join('\n')}\n`
}

function sha256(buffer) {
  return createHash('sha256').update(buffer).digest('hex')
}

/** 从私钥导出与客户端内置格式相同的 32 字节 ed25519 公钥（base64）。 */
export function signingPublicKeyB64(privateKeyPem) {
  const der = createPublicKey(createPrivateKey(privateKeyPem)).export({ type: 'spki', format: 'der' })
  return Buffer.from(der).subarray(-32).toString('base64')
}

/** 用 ed25519 私钥对清单原文签名，返回 base64（签名对象是清单 UTF-8 字节）。 */
export function signChecksums(manifestText, privateKeyPemOrKey) {
  const key =
    typeof privateKeyPemOrKey === 'string' ? createPrivateKey(privateKeyPemOrKey) : privateKeyPemOrKey
  return signEd25519(null, Buffer.from(manifestText, 'utf8'), key).toString('base64')
}

/**
 * 签名私钥来源：`$OMP_UPDATE_SIGNING_KEY`（PEM 内容）> `$OMP_UPDATE_SIGNING_KEY_FILE`
 * > `~/.omp-update-key.pem`。都没有时返回 null，由调用方告警。
 */
export function resolveSigningKey() {
  const inline = process.env.OMP_UPDATE_SIGNING_KEY?.trim()
  if (inline) return inline
  const filePath =
    process.env.OMP_UPDATE_SIGNING_KEY_FILE?.trim() || join(homedir(), '.omp-update-key.pem')
  if (!existsSync(filePath)) return null
  return readFileSync(filePath, 'utf8')
}

/**
 * 生成 `SHA256SUMS.sig` 内容；无私钥返回 null。
 * 私钥导出的公钥必须与 `omp-core/update_pubkey.txt` 一致，否则签发后客户端会拒绝整个 release。
 */
export function signReleaseChecksums(
  checksumText,
  { privateKeyPem = resolveSigningKey(), pubkeyPath = join(ROOT, 'omp-core', 'update_pubkey.txt') } = {},
) {
  if (!privateKeyPem) return null
  const publicKeyB64 = signingPublicKeyB64(privateKeyPem)
  const pinned = existsSync(pubkeyPath) ? readFileSync(pubkeyPath, 'utf8').trim() : ''
  if (publicKeyB64 !== pinned) {
    throw new Error('更新签名私钥与 omp-core/update_pubkey.txt 不匹配：签发后客户端会拒绝整个 release')
  }
  return { signature: `${signChecksums(checksumText, privateKeyPem)}\n` }
}

function resolveToken() {
  if (process.env.GITEE_TOKEN?.trim()) return process.env.GITEE_TOKEN.trim()
  const plain = join(ROOT, '.gitee-token')
  if (existsSync(plain)) {
    const value = readFileSync(plain, 'utf8').trim()
    if (value) return value
  }
  const json = join(ROOT, '.gitee-token.json')
  if (existsSync(json)) {
    try {
      const parsed = JSON.parse(readFileSync(json, 'utf8'))
      if (typeof parsed?.access_token === 'string' && parsed.access_token.trim()) {
        return parsed.access_token.trim()
      }
    } catch {
      // 不把 JSON.parse 的报错往外抛：它的 message 会带源文件片段，可能正好是 access_token。
    }
  }
  return ''
}

async function fetchWithRetry(url, init, label) {
  let lastError
  for (let attempt = 1; attempt <= MAX_ATTEMPTS; attempt += 1) {
    try {
      return await fetch(url, init)
    } catch (error) {
      lastError = error
      if (attempt < MAX_ATTEMPTS) {
        const waitMs = 2000 * attempt
        console.error(`  [${label}] 网络错误(${attempt}/${MAX_ATTEMPTS})，${waitMs}ms 后重试: ${error.message || error}`)
        await sleep(waitMs)
      }
    }
  }
  throw lastError
}

/** 按 tag 查已存在的 release（查不到返回 null，不抛）。GET 用 Authorization 头，token 不进 URL。 */
async function findReleaseByTag(token, tag) {
  try {
    const response = await fetchWithRetry(
      `${API}/releases/tags/${encodeURIComponent(tag)}`,
      { method: 'GET', headers: { Authorization: `token ${token}` } },
      'find-release',
    )
    if (!response.ok) return null
    const body = await response.json().catch(() => ({}))
    return body?.id ? body : null
  } catch (error) {
    console.error(`  [find-release] 查询既有 release 失败，按新建处理: ${error.message || error}`)
    return null
  }
}

async function listAttachments(token, releaseId) {
  try {
    const response = await fetchWithRetry(
      `${API}/releases/${releaseId}/attach_files`,
      { method: 'GET', headers: { Authorization: `token ${token}` } },
      'list-attach',
    )
    if (!response.ok) return null
    const list = await response.json().catch(() => [])
    return Array.isArray(list) ? list : null
  } catch (error) {
    console.error(`  [list-attach] 列出附件失败，继续尝试上传: ${error.message || error}`)
    return null
  }
}

async function findAttachment(token, releaseId, fileName) {
  const list = await listAttachments(token, releaseId)
  return list?.find((item) => item?.name === fileName) ?? null
}

/** 上传一个附件；同名且体积一致视为上次已上传成功，跳过（幂等）。 */
export async function uploadAttachment(token, releaseId, { name, data }) {
  const size = data.length
  console.log(`=== 上传资产 ${name}（${size} 字节）===`)
  const existing = await findAttachment(token, releaseId, name)
  if (existing && Number(existing.size) === size) {
    console.log(`附件 ${name} 已存在且体积一致（${existing.size} 字节），跳过上传`)
    return
  }
  if (existing) {
    console.error(
      `  [upload] release 下已存在同名附件 ${name}（${existing.size} 字节，本地 ${size} 字节），继续上传；` +
        '若 Gitee 拒绝覆盖请手动处理',
    )
  }
  for (let attempt = 1; attempt <= MAX_ATTEMPTS; attempt += 1) {
    const form = new FormData()
    form.append('access_token', token)
    form.append('file', new Blob([data]), name)
    try {
      const response = await fetch(`${API}/releases/${releaseId}/attach_files`, {
        method: 'POST',
        body: form,
      })
      const result = await response.json().catch(() => ({}))
      if (!response.ok) {
        throw new Error(`上传资产失败：${JSON.stringify(result)}`)
      }
      console.log(`${name} 上传完成`)
      return
    } catch (error) {
      // 网络错误 ≠ 上传失败：POST 可能已在服务端成功，先确认同名同体积再决定是否重试。
      const confirmed = await findAttachment(token, releaseId, name)
      if (confirmed && Number(confirmed.size) === size) {
        console.log(`  [upload] 响应丢失但附件已到达服务器（${confirmed.size} 字节），视为上传成功`)
        return
      }
      if (attempt === MAX_ATTEMPTS) throw error
      const waitMs = 2000 * attempt
      console.error(`  [upload] 网络错误(${attempt}/${MAX_ATTEMPTS})，${waitMs}ms 后重试: ${error.message || error}`)
      await sleep(waitMs)
    }
  }
}

async function main(argv = process.argv.slice(2)) {
  const [rawVersion, notesFile, installerPath, ...extra] = argv
  if (!rawVersion || !notesFile || !installerPath || extra.length) {
    throw new Error('usage: node scripts/publish-gitee-release.mjs <version> <notes-file> <installer-path>')
  }
  const version = normalizeVersion(rawVersion)
  const notes = await readFile(resolve(notesFile), 'utf8')
  const installer = resolve(installerPath)
  const installerStats = await stat(installer).catch(() => null)
  if (!installerStats?.isFile()) throw new Error(`安装器路径不存在：${installer}`)
  assertInstallerName(basename(installer), version)
  if (installerStats.size < MIN_INSTALLER_BYTES) {
    throw new Error(`安装器 ${basename(installer)} 体积异常（${installerStats.size} 字节）`)
  }
  const zipPath = join(dirname(installer), zipFileName(version))
  const zipStats = await stat(zipPath).catch(() => null)
  if (!zipStats?.isFile()) throw new Error(`找不到便携包：${zipPath}`)

  const token = resolveToken()
  if (!token) {
    throw new Error('未找到 Gitee token。设置 $GITEE_TOKEN，或在仓库根创建 .gitee-token / .gitee-token.json。')
  }

  const tag = `v${version}`
  console.log(`=== 创建 Gitee release ${tag} ===`)
  let release = await findReleaseByTag(token, tag)
  if (release) {
    console.log(`  release 已存在（id=${release.id}），复用它继续上传附件`)
  } else {
    const createResponse = await fetchWithRetry(
      `${API}/releases`,
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json;charset=UTF-8' },
        body: JSON.stringify({
          access_token: token,
          tag_name: tag,
          name: tag,
          body: notes,
          target_commitish: 'main',
          prerelease: false,
        }),
      },
      'create-release',
    )
    release = await createResponse.json().catch(() => ({}))
    if (!createResponse.ok || !release.id) {
      // POST 响应丢失时 release 可能已建好：先按 tag 查一次再决定失败。
      const existing = await findReleaseByTag(token, tag)
      if (existing?.id) {
        console.log(`  release 已存在（id=${existing.id}），复用它继续上传附件`)
        release = existing
      } else {
        throw new Error(`创建 release 失败：${JSON.stringify(release)}`)
      }
    }
  }

  const releaseId = release.id
  console.log(`release id = ${releaseId}`)
  const exeData = await readFile(installer)
  const zipData = await readFile(zipPath)
  const checksumText = buildChecksumText([
    { name: basename(installer), sha256: sha256(exeData) },
    { name: basename(zipPath), sha256: sha256(zipData) },
  ])
  const signed = signReleaseChecksums(checksumText)
  if (!signed) {
    console.warn(
      '[publish] 未找到更新签名私钥（$OMP_UPDATE_SIGNING_KEY / $OMP_UPDATE_SIGNING_KEY_FILE / ~/.omp-update-key.pem）',
    )
    console.warn('[publish] 本次不生成 SHA256SUMS.sig：客户端会拒绝自动更新（手动下载安装包不受影响）')
  }
  await uploadAttachment(token, releaseId, { name: basename(installer), data: exeData })
  await uploadAttachment(token, releaseId, { name: basename(zipPath), data: zipData })
  // 清单最后传：中途失败时不会出现「清单指向不存在的包」。
  await uploadAttachment(token, releaseId, { name: 'SHA256SUMS', data: Buffer.from(checksumText, 'utf8') })
  if (signed) {
    await uploadAttachment(token, releaseId, {
      name: 'SHA256SUMS.sig',
      data: Buffer.from(signed.signature, 'utf8'),
    })
  }
  console.log(`=== 完成: https://gitee.com/${OWNER}/${REPO}/releases/tag/${tag} ===`)
}

if (process.argv[1] && resolve(process.argv[1]) === SCRIPT_PATH) {
  main().catch((error) => {
    console.error('发布异常:', error.message || error)
    process.exitCode = 1
  })
}
