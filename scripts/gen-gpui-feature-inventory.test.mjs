import test from 'node:test'
import assert from 'node:assert/strict'
import {
  extractEvents,
  extractFunctions,
  extractVModels,
  findTemplateRange,
  parseAttrs,
  parseCommandsTs,
  parseI18nSource,
  parseImports,
  parseRegisteredCommands,
  scanTags,
  translateKey,
  validateStatus,
} from './gen-gpui-feature-inventory.mjs'

const DICT = {
  omp: {
    save: '保存',
    cancel: '取消',
    search: '搜索…',
    viewProject: '按项目',
    viewTime: '按时间',
  },
}

test('parseI18nSource 把 export default 转成可求值对象并支持嵌套取值', () => {
  const dict = parseI18nSource("export default {\n  omp: {\n    save: '保存',\n    nested: { x: 'y' },\n  },\n}\n")
  assert.equal(translateKey(dict, 'omp.save'), '保存')
  assert.equal(translateKey(dict, 'omp.nested.x'), 'y')
  assert.equal(translateKey(dict, 'omp.missing'), null)
  assert.equal(translateKey(dict, 'omp.save.deep'), null)
})

test('parseI18nSource 只解析字面量，不执行表达式', () => {
  assert.throws(() => parseI18nSource("export default { a: process.exit(1) }"))
  assert.equal(parseI18nSource("export default { a: 'x', b: [1, true, null], }").b[1], true)
})

test('validateStatus 拦住漏登记、非法状态、悬空落点与越界文件', () => {
  const inventory = { unclassified: [], files: { 'src/a.vue': {} } }
  const errors = validateStatus(
    {
      files: {
        'src/a.vue': { status: 'bogus', gpui: ['no/such/file'] },
        'src/extra.vue': { status: 'todo', gpui: [] },
      },
    },
    inventory,
  )
  assert.ok(errors.some((e) => e.includes('status 非法')))
  assert.ok(errors.some((e) => e.includes('GPUI 落点不存在')))
  assert.ok(errors.some((e) => e.includes('不在本轮主题范围内')))
  assert.ok(validateStatus({ files: {} }, inventory).some((e) => e.includes('缺少覆盖登记')))
})

test('findTemplateRange 取根模板，忽略嵌套 template', () => {
  const sfc = '<template>\n  <div><template v-if="x"><span>a</span></template></div>\n</template>\n<script setup lang="ts">\n</script>\n'
  const range = findTemplateRange(sfc)
  assert.ok(range)
  assert.equal(range.content.includes('<template v-if="x">'), true)
  assert.equal(range.content.includes('<script'), false)
})

test('scanTags / parseAttrs 处理引号里的 > 与多行属性', () => {
  const tags = scanTags('<button title="a > b" data-x=\'it\' @click="go">文案</button>')
  assert.equal(tags.length, 1)
  const attrs = parseAttrs(tags[0].attrsText)
  assert.deepEqual(
    attrs.map((a) => [a.name, a.value]),
    [
      ['title', 'a > b'],
      ['data-x', 'it'],
      ['@click', 'go'],
    ],
  )
})

test('extractEvents 抽取事件、行号、文案与 i18n 键', () => {
  const sfc = [
    '<template>',
    '  <div class="x">',
    '    <MyButton :title="$t(\'omp.save\')" @click="save">保存</MyButton>',
    '    <button @click="noLabel"><MyIcon name="x" /></button>',
    '    <input v-model="q" @keydown.enter.prevent="submit" :placeholder="t(\'omp.search\')" />',
    '    <MySegmented :options="[t(\'omp.viewProject\'), t(\'omp.viewTime\')]" @update:model-value="onView" />',
    '    <button v-on:click="close">{{ t(\'omp.cancel\') }}</button>',
    '  </div>',
    '</template>',
    '<script setup lang="ts">',
    '</script>',
  ].join('\n')
  const events = extractEvents(sfc, DICT)
  assert.equal(events.length, 5)

  assert.deepEqual(
    { line: events[0].line, tag: events[0].tag, event: events[0].event, handler: events[0].handler, label: events[0].label, key: events[0].key },
    { line: 3, tag: 'MyButton', event: 'click', handler: 'save', label: '保存', key: 'omp.save' },
  )

  const iconOnly = events[1]
  assert.equal(iconOnly.tag, 'button')
  assert.equal(iconOnly.handler, 'noLabel')
  assert.equal(iconOnly.label, '')

  const input = events[2]
  assert.equal(input.event, 'keydown')
  assert.equal(input.handler, 'submit')
  assert.equal(input.label, '搜索…')
  assert.equal(input.key, 'omp.search')

  // 列表组件不能把 options 里的文案当自己的标签，也不向后看串到兄弟节点
  const segmented = events[3]
  assert.equal(segmented.tag, 'MySegmented')
  assert.equal(segmented.event, 'update:model-value')
  assert.equal(segmented.handler, 'onView')
  assert.equal(segmented.label, '')
  assert.equal(segmented.key, '')

  const cancel = events[4]
  assert.equal(cancel.event, 'click')
  assert.equal(cancel.handler, 'close')
  assert.equal(cancel.label, '取消')
  assert.equal(cancel.key, 'omp.cancel')
})

test('extractEvents 无模板时返回空数组', () => {
  assert.deepEqual(extractEvents('export const a = 1', DICT), [])
})

test('extractFunctions 找到函数声明与箭头函数常量', () => {
  const script = [
    'export async function saveDraft() {}',
    'function inner() {}',
    'export const send = async () => {}',
    'const plain = (x: number) => x',
    'const notFn = ref(0)',
  ].join('\n')
  assert.deepEqual(extractFunctions(script), ['saveDraft', 'inner', 'send', 'plain'])
})

test('parseImports 解析具名/别名/默认/type 导入', () => {
  const imports = parseImports([
    "import { ref, computed as c } from 'vue'",
    "import type { Foo } from './foo'",
    "import { agentStart, type AgentOptions as Opts } from '@/api/omp/commands'",
    "import X from './x.vue'",
    "import {",
    '  a,',
    '  b,',
    "} from './multi'",
  ].join('\n'))
  assert.equal(imports.length, 5)
  assert.deepEqual(imports[0].names, [
    { imported: 'ref', local: 'ref' },
    { imported: 'computed', local: 'c' },
  ])
  assert.equal(imports[1].typeOnly, true)
  assert.deepEqual(imports[2].names, [
    { imported: 'agentStart', local: 'agentStart' },
    { imported: 'AgentOptions', local: 'Opts' },
  ])
  assert.deepEqual(imports[3].names, [{ imported: 'default', local: 'X' }])
  assert.deepEqual(imports[4].names, [
    { imported: 'a', local: 'a' },
    { imported: 'b', local: 'b' },
  ])
})

test('parseCommandsTs 支持泛型 invokeCommand 并沿同文件函数调用闭包', () => {
  const text = [
    'export function a(): Promise<void> {',
    "  return invokeCommand<{ x: number }>('cmd_a')",
    '}',
    'export function b() {',
    '  return a()',
    '}',
    'export function c() {',
    "  return invokeCommand('cmd_c')",
    '}',
    'export function d() {',
    '  return otherModuleFn()',
    '}',
  ].join('\n')
  const { functions } = parseCommandsTs(text)
  assert.deepEqual([...functions.get('a')], ['cmd_a'])
  assert.deepEqual([...functions.get('b')], ['cmd_a'])
  assert.deepEqual([...functions.get('c')], ['cmd_c'])
  assert.deepEqual([...functions.get('d')], [])
})

test('parseRegisteredCommands 解析模块归属与根命令', () => {
  const lib = [
    'tauri::Builder::default().invoke_handler(',
    '  tauri::generate_handler![',
    '    agent::agent_start,',
    '    app_state::app_state_load, // 注释',
    '    root_cmd,',
    '  ],',
    ')',
  ].join('\n')
  assert.deepEqual(parseRegisteredCommands(lib), [
    { name: 'agent_start', module: 'agent' },
    { name: 'app_state_load', module: 'app_state' },
    { name: 'root_cmd', module: '_root' },
  ])
})

test('extractVModels 抽取 v-model 及其修饰符，忽略单向绑定', () => {
  const sfc = [
    '<template>',
    '  <input v-model="query" />',
    '  <Dialog v-model:open.trim="open" />',
    '  <Input :model-value="query" />',
    '</template>',
  ].join('\n')
  assert.deepEqual(
    extractVModels(sfc).map((m) => [m.line, m.tag, m.attr, m.expression]),
    [
      [2, 'input', 'v-model', 'query'],
      [3, 'Dialog', 'v-model:open.trim', 'open'],
    ],
  )
})

test('extractVModels 无模板时返回空数组', () => {
  assert.deepEqual(extractVModels('export const a = 1'), [])
})
