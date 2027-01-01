/**
 * 验证发版文档同步脚本（scripts/sync-release-docs.mjs）：
 *  1. 把 README/AGENTS/handoff 的「当前版本」引用同步到目标版本，不误伤基线版本与历史记录
 *  2. 刷新 docs/15-manual-qa.md 版本头（经 scripts/manual-qa.mjs render）
 *  3. 幂等：重跑无改动
 *  4. 无 staging 时旧版本取 CHANGELOG 顶部非目标小节
 *  5. 无 manual-qa 脚本时跳过 QA 刷新不报错
 *
 * 用法：node sync-release-docs.test.mjs
 */
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const SCRIPT = join(import.meta.dirname, 'sync-release-docs.mjs')

let failures = 0
function check(name, ok, detail = '') {
  console.log(`${ok ? '✓' : '✗'} ${name}${detail ? ` — ${detail}` : ''}`)
  if (!ok) failures++
}

function run(root, args = []) {
  try {
    const stdout = execFileSync(process.execPath, [SCRIPT, ...args, '--root', root], { encoding: 'utf8' })
    return { code: 0, out: stdout }
  } catch (error) {
    return { code: error.status ?? -1, out: (error.stdout ?? '') + (error.stderr ?? '') }
  }
}

/** 假 manual-qa.mjs：把 Cargo.toml 版本写进 docs/15-manual-qa.md 版本头。 */
const FAKE_MANUAL_QA = [
  "import { readFileSync, writeFileSync } from 'node:fs'",
  "const cargo = readFileSync('desktop-gpui/Cargo.toml', 'utf8')",
  "const version = /^version\\s*=\\s*\"([^\"]+)\"/m.exec(cargo)[1]",
  "writeFileSync('docs/15-manual-qa.md', `# 真机测试清单\\n\\n> 项目版本：${version}。\\n`)",
  '',
].join('\n')

function makeRepo({ staging = true, manualQa = true, changelog = true } = {}) {
  const root = mkdtempSync(join(tmpdir(), 'sync-docs-'))
  mkdirSync(join(root, 'desktop-gpui'), { recursive: true })
  mkdirSync(join(root, 'docs'), { recursive: true })
  mkdirSync(join(root, 'scripts'), { recursive: true })
  writeFileSync(join(root, 'desktop-gpui', 'Cargo.toml'), '[package]\nname = "desktop-gpui"\nversion = "2.24.0"\n')
  writeFileSync(join(root, 'README.md'), '- 当前版本 `2.23.0`（唯一来源 `desktop-gpui/Cargo.toml`），处于迁移收口阶段。\n')
  writeFileSync(join(root, 'AGENTS.md'), '- 交接：当前分支 `main`，版本 2.23.0；QA 统计见门禁。\n')
  writeFileSync(join(root, 'docs', 'gpui-session-handoff.md'), '> 当前版本：`desktop-gpui 2.23.0`（`desktop-gpui/Cargo.toml` 唯一来源）\n')
  writeFileSync(
    join(root, 'docs', '28-plan.md'),
    '> 评估基线版本：`desktop-gpui 2.21.1`（当前工作树版本以 handoff 为准，当前 2.23.0）\n',
  )
  writeFileSync(join(root, 'docs', 'history.md'), '- 2.23.0 是历史记录，不应改动。\n')
  writeFileSync(join(root, 'docs', '15-manual-qa.md'), '# 真机测试清单\n\n> 项目版本：2.23.0。\n')
  if (staging) writeFileSync(join(root, 'RELEASE_NOTES_STAGING.md'), '# 发布条目暂存\n\n## 待发布条目\n\nbaseline: v2.23.0\n')
  if (changelog) writeFileSync(join(root, 'CHANGELOG.md'), '# Changelog\n\n## 2.24.0 - 2026-01-02\n\n## 2.23.0 - 2026-01-01\n')
  if (manualQa) writeFileSync(join(root, 'scripts', 'manual-qa.mjs'), FAKE_MANUAL_QA)
  return root
}

const roots = []
function repo(...args) {
  const root = makeRepo(...args)
  roots.push(root)
  return root
}

try {
  // ---- 1. 首次同步：版本引用 + QA 版本头 --------------------------------
  {
    const root = repo()
    const res = run(root)
    check('脚本成功退出', res.code === 0, res.out.slice(0, 200))
    check('README 同步到 2.24.0', readFileSync(join(root, 'README.md'), 'utf8').includes('`2.24.0`'))
    check('AGENTS 同步到 2.24.0', readFileSync(join(root, 'AGENTS.md'), 'utf8').includes('版本 2.24.0'))
    check('handoff 同步到 2.24.0', readFileSync(join(root, 'docs', 'gpui-session-handoff.md'), 'utf8').includes('`desktop-gpui 2.24.0`'))
    const plan = readFileSync(join(root, 'docs', '28-plan.md'), 'utf8')
    check('docs/28 当前版本同步且基线 2.21.1 不动', plan.includes('当前 2.24.0') && plan.includes('`desktop-gpui 2.21.1`'), plan.trim())
    check('历史文档不改', readFileSync(join(root, 'docs', 'history.md'), 'utf8').includes('2.23.0'))
    check('CHANGELOG 不改', readFileSync(join(root, 'CHANGELOG.md'), 'utf8').includes('## 2.23.0'))
    check('docs/15 版本头刷新为 2.24.0', readFileSync(join(root, 'docs', '15-manual-qa.md'), 'utf8').includes('项目版本：2.24.0'))
    check('输出含 QA 清单已重新生成', res.out.includes('真机 QA 清单已重新生成'))

    // ---- 2. 幂等：重跑无改动 -------------------------------------------
    const before = readFileSync(join(root, 'docs', 'gpui-session-handoff.md'), 'utf8')
    const again = run(root)
    check('重跑成功且幂等', again.code === 0 && readFileSync(join(root, 'docs', 'gpui-session-handoff.md'), 'utf8') === before)
    check('重跑输出无匹配', again.out.includes('无匹配'))
  }

  // ---- 3. 无 staging：旧版本取 CHANGELOG 顶部非目标小节 ------------------
  {
    const root = repo({ staging: false })
    const res = run(root)
    check('无 staging 时成功', res.code === 0, res.out.slice(0, 200))
    check('无 staging 时用 CHANGELOG 旧版本同步', readFileSync(join(root, 'docs', 'gpui-session-handoff.md'), 'utf8').includes('`desktop-gpui 2.24.0`'))
  }

  // ---- 4. 无 manual-qa 脚本：跳过 QA 刷新不报错 --------------------------
  {
    const root = repo({ manualQa: false })
    const res = run(root)
    check('无 manual-qa 脚本时成功', res.code === 0, res.out.slice(0, 200))
    check('输出含跳过 QA 刷新', res.out.includes('跳过 QA 清单刷新'))
    check('docs/15 保持原样', readFileSync(join(root, 'docs', '15-manual-qa.md'), 'utf8').includes('项目版本：2.23.0'))
  }

  // ---- 5. 显式目标版本参数优先于 Cargo.toml ------------------------------
  {
    const root = repo()
    const res = run(root, ['2.25.0'])
    check('显式目标版本生效', res.code === 0 && readFileSync(join(root, 'docs', 'gpui-session-handoff.md'), 'utf8').includes('`desktop-gpui 2.25.0`'), res.out.slice(0, 200))
  }
} finally {
  for (const root of roots) {
    try {
      rmSync(root, { recursive: true, force: true })
    } catch {
      // 临时目录清理失败不影响测试结果
    }
  }
}

console.log(failures === 0 ? '\n全部通过' : `\n${failures} 项失败`)
process.exit(failures === 0 ? 0 : 1)
