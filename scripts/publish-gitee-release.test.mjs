import test from 'node:test'
import assert from 'node:assert/strict'
import { generateKeyPairSync, verify } from 'node:crypto'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import {
  assertInstallerName,
  buildChecksumText,
  normalizeVersion,
  signChecksums,
  signReleaseChecksums,
  signingPublicKeyB64,
} from './publish-gitee-release.mjs'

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

test('ed25519 签名可被公钥验证且公钥导出与客户端内置格式一致', () => {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const pem = privateKey.export({ type: 'pkcs8', format: 'pem' })
  const spki = publicKey.export({ type: 'spki', format: 'der' })
  assert.equal(signingPublicKeyB64(pem), Buffer.from(spki).subarray(-32).toString('base64'))
  const manifest = `${'a'.repeat(64)}  a-setup.exe\n`
  const signature = signChecksums(manifest, pem)
  assert.equal(
    verify(null, Buffer.from(manifest, 'utf8'), publicKey, Buffer.from(signature, 'base64')),
    true,
  )
  assert.equal(
    verify(null, Buffer.from(`${manifest}x`, 'utf8'), publicKey, Buffer.from(signature, 'base64')),
    false,
  )
})

test('signReleaseChecksums 校验私钥与内置公钥一致并输出签名行', () => {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const pem = privateKey.export({ type: 'pkcs8', format: 'pem' })
  const dir = mkdtempSync(join(tmpdir(), 'omp-sign-'))
  try {
    const pubkeyPath = join(dir, 'update_pubkey.txt')
    writeFileSync(pubkeyPath, `${signingPublicKeyB64(pem)}\n`)
    const manifest = `${'b'.repeat(64)}  a.zip\n`
    const signed = signReleaseChecksums(manifest, { privateKeyPem: pem, pubkeyPath })
    assert.ok(signed?.signature.endsWith('\n'))
    assert.equal(
      verify(
        null,
        Buffer.from(manifest, 'utf8'),
        publicKey,
        Buffer.from(signed.signature.trim(), 'base64'),
      ),
      true,
    )
    assert.throws(
      () => signReleaseChecksums(manifest, { privateKeyPem: pem }),
      /不匹配/,
      '默认公钥是仓库内置的生产公钥，临时密钥必须被拒绝',
    )
    assert.equal(signReleaseChecksums(manifest, { privateKeyPem: null }), null)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})
