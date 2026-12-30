// The no-primitive-restyle lint rule: a UI primitive (src/components/ui) must not
// be restyled with formal classes at the call site; layout classes stay allowed.
// Covers the token table, the rule through ESLint's RuleTester, the baseline
// matching and the baseline script's pure functions.
// Run: node --test src/lib/__tests__/noPrimitiveRestyle.test.mjs
import { describe, it, test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { RuleTester } from 'eslint'
import {
  isCheckedFile,
  isFormalToken,
  isPrimitiveTag,
  loadPrimitives,
  repoRelative,
  splitClass,
} from '../../../eslint-rules/restyle-core.mjs'
import rule from '../../../eslint-rules/no-primitive-restyle.mjs'
import plugin from '../../../eslint-rules/index.mjs'
import { vueParser } from '../../../eslint-rules/vue-parser.mjs'
import { buildBaseline, compareToBaseline, toCountsOnly } from '../../../scripts/eslint-restyle-baseline.mjs'

const root = new URL('../../../', import.meta.url)

test('splitClass splits on any whitespace, including CRLF and multi-line values', () => {
  assert.deepEqual(splitClass('  a\r\n  b\tc  '), ['a', 'b', 'c'])
  assert.deepEqual(splitClass(''), [])
})

test('isFormalToken flags visual classes, with variants, negation and important', () => {
  const formal = [
    'bg-red-500', 'bg-[url(a:b)]', 'text-red-500', 'text-sm', 'text-[13px]', 'border', 'border-2',
    'border-red-500', 'rounded', 'rounded-lg', 'shadow', 'shadow-md', 'ring', 'ring-2', 'p-2',
    'px-3', 'py-1', 'pt-1', 'pb-1', 'pl-1', 'pr-1', 'ps-1', 'pe-1', 'h-8', 'min-h-0', 'font-semibold',
    'hover:bg-red-500', 'focus:ring-2', 'dark:text-white', 'md:p-4', '!bg-red-500', 'bg-red-500!',
    'bg-(color:--x)', 'md:bg-(--brand)', 'md:hover:rounded-lg', '[&>*]:p-2', 'group-hover:shadow-lg',
  ]
  for (const token of formal) assert.equal(isFormalToken(token), true, token)
})

test('isFormalToken leaves layout and unknown classes alone', () => {
  const allowed = [
    'ml-2', 'w-full', 'mx-auto', '-mt-1', 'm-0', 'ms-2', 'flex', 'inline-flex', 'flex-col', 'flex-1',
    'grow', 'shrink-0', 'basis-1/2', 'self-center', 'justify-between', 'items-center', 'content-start',
    'gap-2', 'gap-x-1', 'order-2', 'col-span-2', 'row-span-2', 'hidden', 'sr-only', 'truncate',
    'min-w-0', 'max-w-sm', 'md:w-1/2', 'hover:ml-2', 'text-left', 'text-center', 'text-right',
    'text-start', 'text-end', 'text-wrap', 'text-nowrap', 'text-ellipsis', 'text-clip', 'text-balance',
    'md:text-center', 'cursor-pointer', 'animate-spin', 'z-10', 'relative', 'pointer-events-none',
    'hover:underline', 'my-custom-class', 'transition', 'opacity-50', 'max-h-40', 'size-4',
  ]
  for (const token of allowed) assert.equal(isFormalToken(token), false, token)
})

test('loadPrimitives reads the barrel plus every ui/*.vue file', () => {
  const primitives = loadPrimitives(root)
  for (const name of ['Button', 'Input', 'AppSelect', 'Spinner', 'DatePicker', 'DateRangePicker']) {
    assert.equal(primitives.has(name), true, name)
  }
  assert.equal(primitives.has('div'), false)
  assert.equal(primitives.has('CalendarMonth'), true, 'a ui/*.vue file counts even when not exported')
})

test('isPrimitiveTag matches PascalCase and kebab-case, never native elements', () => {
  const primitives = new Set(['Button', 'AppSelect', 'Input'])
  assert.equal(isPrimitiveTag('Button', primitives), true)
  assert.equal(isPrimitiveTag('AppSelect', primitives), true)
  assert.equal(isPrimitiveTag('app-select', primitives), true)
  assert.equal(isPrimitiveTag('button', primitives), false, 'native <button>')
  assert.equal(isPrimitiveTag('input', primitives), false, 'native <input>')
  assert.equal(isPrimitiveTag('div', primitives), false)
  assert.equal(isPrimitiveTag('component', primitives), false)
  assert.equal(isPrimitiveTag('Other', primitives), false)
})

test('isCheckedFile covers src .vue files outside the primitives themselves', () => {
  assert.equal(isCheckedFile('src/views/A.vue'), true)
  assert.equal(isCheckedFile('src/controller/B.vue'), true)
  assert.equal(isCheckedFile('src/components/ui/Button.vue'), false)
  assert.equal(isCheckedFile('src/lib/x.ts'), false)
  assert.equal(isCheckedFile('landing/a.vue'), false)
})

test('repoRelative gives a /-separated path, also for Windows-style input', () => {
  assert.equal(repoRelative('/repo/src/a/B.vue', '/repo'), 'src/a/B.vue')
  assert.equal(repoRelative('C:\\repo\\src\\a\\B.vue', 'C:\\repo', 'win32'), 'src/a/B.vue')
})

RuleTester.describe = describe
RuleTester.it = it
RuleTester.itOnly = it.only
const ruleTester = new RuleTester({ languageOptions: { parser: vueParser } })
const tpl = (body) => `<template>${body}</template>`
// Absolute filenames: the rule keys the baseline from the repo root, not from the cwd.
const rel = 'src/x.vue'
const file = fileURLToPath(new URL(rel, root))
const msg = (tag, token) => ({ messageId: 'restyle', data: { tag, token } })

ruleTester.run('no-primitive-restyle', rule, {
  valid: [
    { filename: file, code: tpl('<Button class="ml-2 w-full">x</Button>') },
    { filename: file, code: tpl('<Button class="flex-1 gap-2 hidden md:w-1/2 hover:ml-2 text-left">x</Button>') },
    { filename: file, code: tpl('<div class="bg-red-500 rounded p-2">x</div>') },
    { filename: file, code: tpl('<button class="bg-red-500">x</button>') },
    { filename: file, code: tpl('<component :is="Button" class="bg-red-500" />') },
    { filename: file, code: tpl('<Unrelated class="bg-red-500" />') },
    { filename: file, code: tpl('<Button :class="\'bg-red-500\'">x</Button>') },
    { filename: file, code: tpl('<Button v-bind:class="[\'bg-red-500\']">x</Button>') },
    { filename: file, code: tpl('<Button class="cursor-pointer z-10">x</Button>') },
    // Size and rounding are Skeleton's API, not a restyle.
    { filename: file, code: tpl('<Skeleton class="h-28 w-full rounded-lg" />') },
    { filename: file, code: tpl('<Skeleton class="min-h-4 rounded-full" />') },
    { filename: file, code: tpl('<Skeleton class="h-2.5 w-24 rounded" />') },
    // How tall a Textarea opens is its host's call (like `rows`), not a restyle.
    { filename: file, code: tpl('<Textarea class="min-h-[3.25rem] max-h-40" />') },
    { filename: file, code: tpl('<Textarea class="min-h-0 flex-1 resize-none" />') },
    // A DropdownLabel has no padding of its own: the host menu sets it.
    { filename: file, code: tpl('<DropdownLabel class="px-2.5 pb-0.5 pt-1">x</DropdownLabel>') },
    {
      // A baselined offender is allowed, wherever it sits in the file.
      filename: file,
      options: [{ baseline: { files: { [rel]: { 'bg-red-500': { count: 1, lines: [1] } } } } }],
      code: tpl('<Button class="bg-red-500">x</Button>'),
    },
    {
      filename: file,
      options: [{ baseline: { files: { [rel]: { 'bg-red-500': { count: 1, lines: [1] } } } } }],
      code: tpl('\n\n\n\n<Button class="bg-red-500">x</Button>'),
    },
  ],
  invalid: [
    {
      filename: file,
      code: tpl('<Button class="bg-red-500">x</Button>'),
      errors: [{ ...msg('Button', 'bg-red-500'), line: 1 }],
    },
    {
      filename: file,
      code: tpl('<Button class="ml-2 rounded-lg px-3 w-full">x</Button>'),
      errors: [msg('Button', 'rounded-lg'), msg('Button', 'px-3')],
    },
    {
      filename: file,
      code: tpl('<app-select class="rounded-lg" />'),
      errors: [msg('app-select', 'rounded-lg')],
    },
    {
      filename: file,
      code: tpl('<AppSelect class="hover:bg-red-500" />'),
      errors: [msg('AppSelect', 'hover:bg-red-500')],
    },
    {
      filename: file,
      code: tpl('<Input class="text-sm" :class="dyn" />'),
      errors: [msg('Input', 'text-sm')],
    },
    {
      filename: file,
      code: tpl('<Card class="p-2">\n<Badge class="font-bold">x</Badge>\n</Card>'),
      errors: [msg('Card', 'p-2'), { ...msg('Badge', 'font-bold'), line: 2 }],
    },
    {
      filename: file,
      code: tpl('<Button class="bg-(color:--x)">x</Button>'),
      errors: [msg('Button', 'bg-(color:--x)')],
    },
    {
      filename: file,
      code: tpl('<DatePicker class="shadow-md" />'),
      errors: [msg('DatePicker', 'shadow-md')],
    },
    {
      // Only size and rounding are Skeleton's API: its colour stays fixed.
      filename: file,
      code: tpl('<Skeleton class="bg-card" />'),
      errors: [msg('Skeleton', 'bg-card')],
    },
    {
      filename: file,
      code: tpl('<Skeleton class="h-4 border rounded" />'),
      errors: [msg('Skeleton', 'border')],
    },
    {
      // The Skeleton exception does not leak to other primitives.
      filename: file,
      code: tpl('<Button class="h-8 rounded-lg">x</Button>'),
      errors: [msg('Button', 'h-8'), msg('Button', 'rounded-lg')],
    },
    {
      // Only padding is DropdownLabel's API: its text size stays fixed.
      filename: file,
      code: tpl('<DropdownLabel class="text-xs">x</DropdownLabel>'),
      errors: [msg('DropdownLabel', 'text-xs')],
    },
    {
      // Only min-h-* is Textarea's API: a fixed height or a font is still a restyle.
      filename: file,
      code: tpl('<Textarea class="h-20 font-mono" />'),
      errors: [msg('Textarea', 'h-20'), msg('Textarea', 'font-mono')],
    },
    {
      // The Textarea and DropdownLabel exceptions do not leak to other primitives.
      filename: file,
      code: tpl('<Input class="min-h-0 pl-8" />'),
      errors: [msg('Input', 'min-h-0'), msg('Input', 'pl-8')],
    },
    {
      // Same count as the baseline is fine, one more is reported.
      filename: file,
      options: [{ baseline: { files: { [rel]: { 'bg-red-500': { count: 1, lines: [1] } } } } }],
      code: tpl('<Button class="bg-red-500">a</Button>\n<Button class="bg-red-500">b</Button>'),
      errors: [{ ...msg('Button', 'bg-red-500'), line: 2 }],
    },
    {
      // A token that is not in the baseline is a new offender.
      filename: file,
      options: [{ baseline: { files: { [rel]: { 'bg-red-500': { count: 3, lines: [] } } } } }],
      code: tpl('<Button class="bg-blue-500">a</Button>'),
      errors: [msg('Button', 'bg-blue-500')],
    },
    {
      // The baseline is per file.
      filename: fileURLToPath(new URL('src/other.vue', root)),
      options: [{ baseline: { files: { [rel]: { 'bg-red-500': { count: 3, lines: [] } } } } }],
      code: tpl('<Button class="bg-red-500">a</Button>'),
      errors: [msg('Button', 'bg-red-500')],
    },
  ],
})

test('the message says what to do instead', () => {
  const text = rule.meta.messages.restyle
  assert.match(text, /\{\{tag\}\}/)
  assert.match(text, /\{\{token\}\}/)
  assert.match(text, /variant/)
  assert.match(text, /layout/)
})

test('the local plugin exposes the rule under its name', () => {
  assert.equal(plugin.rules['no-primitive-restyle'], rule)
})

describe('baseline script functions', () => {
  const offenders = [
    { file: 'src/b.vue', token: 'p-2', line: 9 },
    { file: 'src/a.vue', token: 'rounded', line: 30 },
    { file: 'src/a.vue', token: 'bg-red-500', line: 12 },
    { file: 'src/a.vue', token: 'rounded', line: 4 },
  ]

  it('buildBaseline is sorted and deterministic, with sorted lines', () => {
    const baseline = buildBaseline(offenders)
    assert.deepEqual(Object.keys(baseline.files), ['src/a.vue', 'src/b.vue'])
    assert.deepEqual(Object.keys(baseline.files['src/a.vue']), ['bg-red-500', 'rounded'])
    assert.deepEqual(baseline.files['src/a.vue'].rounded, { count: 2, lines: [4, 30] })
    assert.equal(JSON.stringify(buildBaseline([...offenders].reverse())), JSON.stringify(baseline))
    assert.equal(baseline.version, 1)
  })

  it('toCountsOnly drops the lines and keeps the counts, order and version', () => {
    const written = toCountsOnly(buildBaseline(offenders))
    assert.deepEqual(written.files['src/a.vue'].rounded, { count: 2 })
    assert.deepEqual(written, {
      version: 1,
      files: {
        'src/a.vue': { 'bg-red-500': { count: 1 }, rounded: { count: 2 } },
        'src/b.vue': { 'p-2': { count: 1 } },
      },
    })
    assert.equal(JSON.stringify(written).includes('lines'), false)
    assert.deepEqual(toCountsOnly(buildBaseline([])), { version: 1, files: {} })
  })

  it('buildBaseline of nothing is an empty file map', () => {
    assert.deepEqual(buildBaseline([]), { version: 1, files: {} })
  })

  it('compareToBaseline accepts an equal baseline', () => {
    const result = compareToBaseline(offenders, buildBaseline(offenders))
    assert.deepEqual(result, { added: [], stale: [] })
  })

  it('compareToBaseline reports a new token, a new file and an extra occurrence', () => {
    const baseline = buildBaseline(offenders)
    const more = [
      ...offenders,
      { file: 'src/a.vue', token: 'rounded', line: 50 },
      { file: 'src/a.vue', token: 'shadow', line: 51 },
      { file: 'src/c.vue', token: 'p-2', line: 1 },
    ]
    const { added, stale } = compareToBaseline(more, baseline)
    assert.deepEqual(stale, [])
    assert.deepEqual(added, [
      { file: 'src/a.vue', token: 'rounded', count: 3, allowed: 2, lines: [4, 30, 50] },
      { file: 'src/a.vue', token: 'shadow', count: 1, allowed: 0, lines: [51] },
      { file: 'src/c.vue', token: 'p-2', count: 1, allowed: 0, lines: [1] },
    ])
  })

  it('compareToBaseline reports a stale entry so it cannot hide a later offender', () => {
    const baseline = buildBaseline(offenders)
    const { added, stale } = compareToBaseline(offenders.slice(1), baseline)
    assert.deepEqual(added, [])
    assert.deepEqual(stale, [{ file: 'src/b.vue', token: 'p-2', count: 0, allowed: 1 }])
  })
})
