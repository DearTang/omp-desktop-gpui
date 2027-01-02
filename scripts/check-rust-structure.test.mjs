import test from 'node:test'
import assert from 'node:assert/strict'
import { analyzeRustSource, budgetFromReport, checkStructure } from './check-rust-structure.mjs'

const SOURCE = `fn prod() {
    let a = opt.a.unwrap();
    let b = opt.b.expect("boom");
    panic!("bad");
}

#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let x = something.unwrap();
        let y = something.expect("x");
        panic!("test only");
    }
}

fn after_test() {
    let c = comment_placeholder.unwrap();
}
`

test('analyzeRustSource 排除 #[cfg(test)] 修饰的 item，只统计生产段', () => {
  const info = analyzeRustSource(SOURCE)
  assert.equal(info.unwrap, 2)
  assert.equal(info.expect, 1)
  assert.equal(info.panic, 1)
  assert.equal(info.lines, SOURCE.split('\n').length - 1)
})

test('analyzeRustSource 忽略字符串与注释里的错误面文本', () => {
  const text = `// let x = foo.unwrap();
const S: &str = "bar.expect(\\"x\\")";
const C: &str = r#"panic!("no")"#;
fn f() { let _ = real.unwrap(); }
`
  const info = analyzeRustSource(text)
  assert.equal(info.unwrap, 1)
  assert.equal(info.expect, 0)
  assert.equal(info.panic, 0)
})

test('budgetFromReport 登记超限文件与错误面，checkStructure 抓超限与未登记', () => {
  const report = {
    'a.rs': { lines: 2500, prodLines: 900, unwrap: 1, expect: 0, panic: 0 },
    'b.rs': { lines: 100, prodLines: 100, unwrap: 0, expect: 0, panic: 0 },
  }
  const budget = budgetFromReport(report)
  assert.equal(budget.maxFileLines, 2000)
  assert.deepEqual(Object.keys(budget.grandfathered), ['a.rs'])
  assert.equal(budget.grandfathered['a.rs'], 2500)
  assert.deepEqual(Object.keys(budget.errorSurface), ['a.rs'])
  assert.deepEqual(checkStructure(report, budget), [])

  const grown = { ...report, 'a.rs': { ...report['a.rs'], lines: 2600 } }
  assert.ok(checkStructure(grown, budget).some((e) => e.includes('超过登记上限')))

  const newFile = {
    ...report,
    'c.rs': { lines: 100, prodLines: 100, unwrap: 1, expect: 0, panic: 0 },
  }
  assert.ok(checkStructure(newFile, budget).some((e) => e.includes('未登记生产段错误面')))

  const overBudget = { ...report, 'a.rs': { ...report['a.rs'], unwrap: 2 } }
  assert.ok(checkStructure(overBudget, budget).some((e) => e.includes('超过预算')))
})
