#!/usr/bin/env node
/**
 * 由 Cargo.lock 生成 CycloneDX 1.5 SBOM（docs/sbom/sbom.cdx.json），不引第三方依赖。
 * 用法：node scripts/gen-sbom.mjs [--check]
 */
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_PATH = fileURLToPath(import.meta.url)
const ROOT = resolve(dirname(SCRIPT_PATH), '..')
const LOCK_PATH = join(ROOT, 'Cargo.lock')
const OUT_PATH = join(ROOT, 'docs', 'sbom', 'sbom.cdx.json')
const CARGO_PATH = join(ROOT, 'desktop-gpui', 'Cargo.toml')

/** 解析 Cargo.lock 的 [[package]] 块。 */
export function parseCargoLock(text) {
  const packages = []
  for (const block of text.split(/^\[\[package\]\]\s*$/m).slice(1)) {
    const name = /^name\s*=\s*"([^"]+)"/m.exec(block)?.[1]
    const version = /^version\s*=\s*"([^"]+)"/m.exec(block)?.[1]
    const source = /^source\s*=\s*"([^"]+)"/m.exec(block)?.[1] ?? ''
    const checksum = /^checksum\s*=\s*"([^"]+)"/m.exec(block)?.[1] ?? ''
    if (name && version) packages.push({ name, version, source, checksum })
  }
  return packages
}

/** 由包清单构造 CycloneDX 1.5 JSON（按 name@version 排序，输出确定）。 */
export function buildSbom(packages, rootVersion) {
  const sorted = [...packages].sort(
    (a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version),
  )
  const components = sorted.map((pkg) => {
    const properties = [{ name: 'source', value: pkg.source || 'local' }]
    if (pkg.checksum) properties.push({ name: 'checksum:sha256', value: pkg.checksum })
    return {
      type: 'library',
      'bom-ref': `${pkg.name}@${pkg.version}`,
      name: pkg.name,
      version: pkg.version,
      purl: `pkg:cargo/${encodeURIComponent(pkg.name)}@${pkg.version}`,
      properties,
    }
  })
  return {
    bomFormat: 'CycloneDX',
    specVersion: '1.5',
    version: 1,
    metadata: {
      tools: [{ vendor: 'ompdesktop-gpui', name: 'scripts/gen-sbom.mjs' }],
      component: { type: 'application', name: 'ompdesktop-gpui', version: rootVersion },
    },
    components,
  }
}

function rootVersion() {
  const cargo = readFileSync(CARGO_PATH, 'utf8')
  return /^version\s*=\s*"([^"]+)"/m.exec(cargo)?.[1] ?? '0.0.0'
}

if (process.argv[1] && resolve(process.argv[1]) === SCRIPT_PATH) {
  try {
    const lock = readFileSync(LOCK_PATH, 'utf8')
    const sbom = buildSbom(parseCargoLock(lock), rootVersion())
    const text = `${JSON.stringify(sbom, null, 2)}\n`
    if (process.argv.includes('--check')) {
      let existing = ''
      try {
        existing = readFileSync(OUT_PATH, 'utf8')
      } catch {
        existing = ''
      }
      if (existing !== text) {
        console.error('SBOM 与 Cargo.lock 不一致：运行 node scripts/gen-sbom.mjs 重新生成')
        process.exitCode = 1
      } else {
        console.log(`SBOM 检查通过：${sbom.components.length} 个依赖组件`)
      }
    } else {
      mkdirSync(dirname(OUT_PATH), { recursive: true })
      writeFileSync(OUT_PATH, text, 'utf8')
      console.log(`SBOM 已生成：${sbom.components.length} 个依赖组件 → docs/sbom/sbom.cdx.json`)
    }
  } catch (error) {
    console.error(error.message || error)
    process.exitCode = 1
  }
}
