import test from 'node:test'
import assert from 'node:assert/strict'
import { scanSource } from './check-ui-scroll.mjs'

test('普通组件禁止裸 overflow_y_scroll', () => {
  const issues = scanSource('foo.rs', 'div().overflow_y_scroll()')
  assert.equal(issues.length, 1)
  assert.equal(issues[0].rule, 'bare-scroll')
})

test('overflow_y_scrollbar 合规', () => {
  const issues = scanSource('foo.rs', 'div().overflow_y_scrollbar()')
  assert.deepEqual(issues, [])
})

test('豁免文件允许裸 overflow_y_scroll（手动挂 thin_scrollbar）', () => {
  const issues = scanSource('task_hud.rs', 'div().overflow_y_scroll()')
  assert.deepEqual(issues, [])
})

test('禁止 MyDialog 固定像素 body_max_height', () => {
  const issues = scanSource('foo.rs', 'MyDialog::new("a", "b").body_max_height(640.0)')
  assert.equal(issues.length, 1)
  assert.equal(issues[0].rule, 'fixed-dialog-height')
})

test('视口自适应表达式不触发固定高度规则', () => {
  const issues = scanSource('foo.rs', 'MyDialog::new("a", "b").body_max_height(viewport * 0.7)')
  assert.deepEqual(issues, [])
})
