// The no-raw-form-chrome lint rule: forms keep one look after FormField /
// SectionLabel / Spinner landed, so a static class must not put typography on a
// native <label>, and a static class or :class must not make an uppercase +
// wide-tracking heading or spin a Loader2 / LoaderCircle icon. Covers the core helpers, the rule through ESLint's RuleTester,
// the baseline matching, the config scope and the CI step.
// Run: node --test src/lib/__tests__/noRawFormChrome.test.mjs
import { describe, it, test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { ESLint, RuleTester } from 'eslint'
import { KINDS, isFormChromeFile, loaderNamesOf } from '../../../eslint-rules/form-chrome-core.mjs'
import rule from '../../../eslint-rules/no-raw-form-chrome.mjs'
import plugin from '../../../eslint-rules/index.mjs'
import { vueParser } from '../../../eslint-rules/vue-parser.mjs'
import { buildBaseline, collectOffenders, compareToBaseline } from '../../../scripts/eslint-form-chrome-baseline.mjs'

const root = new URL('../../../', import.meta.url)

test('the kinds are the message ids, in a fixed order', () => {
  assert.deepEqual(KINDS, ['labelTypography', 'shoutingHeading', 'bareSpinner'])
  for (const kind of KINDS) assert.equal(typeof rule.meta.messages[kind], 'string', kind)
})

test('isFormChromeFile covers src .vue files outside the primitives and the phone UI', () => {
  assert.equal(isFormChromeFile('src/views/A.vue'), true)
  assert.equal(isFormChromeFile('src/components/settings/B.vue'), true)
  assert.equal(isFormChromeFile('src/controller/B.vue'), false)
  assert.equal(isFormChromeFile('src/components/ui/Button.vue'), false)
  assert.equal(isFormChromeFile('src/lib/x.ts'), false)
  assert.equal(isFormChromeFile('landing/a.vue'), false)
})

test('loaderNamesOf always knows the lucide loader names', () => {
  const names = loaderNamesOf('')
  for (const name of ['Loader2', 'Loader2Icon', 'LucideLoader2', 'LoaderCircle', 'LoaderCircleIcon', 'LucideLoaderCircle']) {
    assert.equal(names.has(name), true, name)
  }
  assert.equal(names.has('Loader'), false, 'Loader is another icon')
  assert.equal(names.has('LoaderPinwheel'), false, 'LoaderPinwheel is another icon')
})

test('loaderNamesOf adds aliases from lucide imports only', () => {
  const code = [
    "import { Check, Loader2 as Spin } from 'lucide-vue-next'",
    'import {',
    '  X,',
    '  LoaderCircle as Busy,',
    '} from "lucide-vue-next"',
    "import { Loader2 as NotLucide } from './icons'",
    "import { Loader as Wheel } from 'lucide-vue-next'",
  ].join('\n')
  const names = loaderNamesOf(code)
  assert.equal(names.has('Spin'), true, 'single-line alias')
  assert.equal(names.has('Busy'), true, 'multi-line alias')
  assert.equal(names.has('NotLucide'), false, 'alias from another module')
  assert.equal(names.has('Wheel'), false, 'alias of another icon')
  assert.equal(names.has('Check'), false)
})

RuleTester.describe = describe
RuleTester.it = it
RuleTester.itOnly = it.only
const ruleTester = new RuleTester({ languageOptions: { parser: vueParser } })
const tpl = (body) => `<template>${body}</template>`
// Absolute filenames: the rule keys the baseline from the repo root, not from the cwd.
const rel = 'src/x.vue'
const file = fileURLToPath(new URL(rel, root))
const empty = [{ baseline: { files: {} } }]
const label = (tokens) => ({ messageId: 'labelTypography', data: { tokens } })
const shouting = (tokens) => ({ messageId: 'shoutingHeading', data: { tokens } })
const spinner = (tag) => ({ messageId: 'bareSpinner', data: { tag } })
const valid = (body) => ({ filename: file, options: empty, code: tpl(body) })
const invalid = (body, errors) => ({ filename: file, options: empty, code: tpl(body), errors })

ruleTester.run('no-raw-form-chrome', rule, {
  valid: [
    valid('<label class="flex items-center gap-2"><Checkbox v-model="a" /><span class="text-xs">x</span></label>'),
    valid('<label class="text-left">x</label>'),
    // (a) reads the static class only: a label's :class is state, not a caption style.
    valid('<label :class="\'text-xs\'">x</label>'),
    valid('<label :class="{ \'font-medium\': active }">x</label>'),
    valid('<span class="text-xs font-medium">x</span>'),
    valid('<FormField label="x" class="text-xs"><Input v-model="a" /></FormField>'),
    valid('<Label class="text-xs">x</Label>'),
    valid('<div class="uppercase tracking-wide">x</div>'),
    valid('<div class="uppercase">x</div>'),
    valid('<div class="tracking-widest">x</div>'),
    valid('<div :class="x ? \'uppercase tracking-wide\' : \'\'">x</div>'),
    valid('<div :class="{ uppercase: x }">x</div>'),
    valid('<Loader2 class="h-4 w-4" />'),
    valid('<Loader class="animate-spin" />'),
    valid('<LoaderPinwheel class="animate-spin" />'),
    valid('<Spinner />'),
    valid('<RefreshCw class="h-4 w-4 animate-spin" />'),
    valid('<component :is="Check" class="animate-spin" />'),
    valid('<component :is="Loader2Fake" class="animate-spin" />'),
    valid('<component :is="busy ? Loader2 : Check" class="h-4 w-4" />'),
    valid('<RefreshCw :class="{ \'animate-spin\': busy }" />'),
    valid('<component :is="busy ? Loader2 : Check" :class="{ \'text-primary\': busy }" />'),
    valid('<component :is="Check" :class="busy && \'animate-spin\'" />'),
    {
      // A baselined offender is allowed, wherever it sits in the file.
      filename: file,
      options: [{ baseline: { files: { [rel]: { labelTypography: { count: 1 } } } } }],
      code: tpl('\n\n\n<label class="text-xs">x</label>'),
    },
  ],
  invalid: [
    invalid('<label class="text-xs">x</label>', [{ ...label('text-xs'), line: 1 }]),
    invalid('<label class="font-medium">x</label>', [label('font-medium')]),
    invalid('<label class="uppercase">x</label>', [label('uppercase')]),
    invalid('<label class="tracking-wide">x</label>', [label('tracking-wide')]),
    invalid('<label class="flex text-muted-foreground">x</label>', [label('text-muted-foreground')]),
    invalid('<label class="md:text-sm">x</label>', [label('md:text-sm')]),
    invalid('<label class="!text-[13px]">x</label>', [label('!text-[13px]')]),
    // One report per element and kind, with every token in it.
    invalid('<label class="flex text-xs font-medium">x</label>', [label('text-xs font-medium')]),
    invalid('<h3 class="text-2xs uppercase tracking-wider">x</h3>', [shouting('uppercase tracking-wider')]),
    invalid('<SectionLabel class="uppercase tracking-widest">x</SectionLabel>', [shouting('uppercase tracking-widest')]),
    invalid('<div class="md:uppercase md:tracking-wider">x</div>', [shouting('md:uppercase md:tracking-wider')]),
    // A shouting label is both kinds.
    invalid('<label class="uppercase tracking-wider">x</label>', [
      label('uppercase tracking-wider'),
      shouting('uppercase tracking-wider'),
    ]),
    // (b) and (c) also read :class: string literals, template parts and object keys.
    invalid('<div class="uppercase" :class="\'tracking-wider\'">x</div>', [shouting('uppercase tracking-wider')]),
    invalid('<div :class="x ? \'uppercase tracking-wider\' : \'\'">x</div>', [shouting('uppercase tracking-wider')]),
    invalid('<h4 v-bind:class="[`uppercase`, { \'tracking-widest\': x }]">x</h4>', [shouting('uppercase tracking-widest')]),
    invalid('<div :class="{ uppercase: x, \'tracking-wider\': x }">x</div>', [shouting('uppercase tracking-wider')]),
    // A dynamic label class still counts for (b), not for (a).
    invalid('<label :class="\'uppercase tracking-wider\'">x</label>', [shouting('uppercase tracking-wider')]),
    invalid('<Loader2 class="h-4 w-4 animate-spin" />', [spinner('Loader2')]),
    invalid('<Loader2 :class="\'animate-spin\'" />', [spinner('Loader2')]),
    invalid('<Loader2 :class="busy && \'animate-spin\'" />', [spinner('Loader2')]),
    invalid('<component :is="saving ? Loader2 : Save" class="h-3.5 w-3.5" :class="{ \'animate-spin\': saving }" />', [
      // Reported at the :class that holds the spin, not at the static class.
      { ...spinner('component'), column: 72 },
    ]),
    invalid('<LoaderCircle class="animate-spin" />', [spinner('LoaderCircle')]),
    invalid('<Loader2Icon class="motion-safe:animate-spin" />', [spinner('Loader2Icon')]),
    {
      filename: file,
      options: empty,
      code: `<script setup>\nimport { Loader2 as Spin } from 'lucide-vue-next'\n</script>\n${tpl('<Spin class="animate-spin" />')}`,
      errors: [{ ...spinner('Spin'), line: 4 }],
    },
    invalid('<component :is="busy ? Loader2 : Check" class="h-4 w-4 animate-spin" />', [spinner('component')]),
    {
      // Same count as the baseline is fine, one more is reported at its position.
      filename: file,
      options: [{ baseline: { files: { [rel]: { labelTypography: { count: 1 } } } } }],
      code: tpl('<label class="text-xs">a</label>\n<label class="text-sm">b</label>'),
      errors: [{ ...label('text-sm'), line: 2 }],
    },
    {
      // A kind that is not in the baseline is a new offender.
      filename: file,
      options: [{ baseline: { files: { [rel]: { labelTypography: { count: 3 } } } } }],
      code: tpl('<Loader2 class="animate-spin" />'),
      errors: [spinner('Loader2')],
    },
    {
      // The baseline is per file.
      filename: fileURLToPath(new URL('src/other.vue', root)),
      options: [{ baseline: { files: { [rel]: { labelTypography: { count: 3 } } } } }],
      code: tpl('<label class="text-xs">a</label>'),
      errors: [label('text-xs')],
    },
  ],
})

test('each message names its replacement and the design system', () => {
  const { labelTypography, shoutingHeading, bareSpinner } = rule.meta.messages
  assert.match(labelTypography, /\{\{tokens\}\}/)
  assert.match(labelTypography, /FormField/)
  assert.match(labelTypography, /<span>/)
  assert.match(shoutingHeading, /\{\{tokens\}\}/)
  assert.match(shoutingHeading, /SectionLabel/)
  assert.match(bareSpinner, /\{\{tag\}\}/)
  assert.match(bareSpinner, /Spinner/)
  for (const text of [labelTypography, shoutingHeading, bareSpinner]) assert.match(text, /DESIGN_SYSTEM\.md/)
})

test('the local plugin exposes the rule under its name', () => {
  assert.equal(plugin.rules['no-raw-form-chrome'], rule)
})

test('the config turns the rule on where isFormChromeFile says, as an error', async () => {
  const eslint = new ESLint({ cwd: fileURLToPath(root) })
  const level = async (relPath) => {
    const config = await eslint.calculateConfigForFile(fileURLToPath(new URL(relPath, root)))
    const entry = config?.rules?.['puppeteer/no-raw-form-chrome']
    return Array.isArray(entry) ? entry[0] : entry
  }
  for (const relPath of ['src/views/A.vue', 'src/components/settings/A.vue']) {
    assert.equal(isFormChromeFile(relPath), true, relPath)
    assert.equal(await level(relPath), 2, relPath)
  }
  for (const relPath of ['src/controller/A.vue', 'src/components/ui/A.vue']) {
    assert.equal(isFormChromeFile(relPath), false, relPath)
    assert.equal(await level(relPath), undefined, relPath)
  }
})

describe('baseline script', () => {
  it('counts a TypeScript :class like the rule does', async () => {
    // `!` / `as` only parse with the TS parser; without it the binding has no
    // expression and the script would count 0 where lint:check reports.
    const code = [
      '<script setup lang="ts">',
      "import { Loader2 } from 'lucide-vue-next'",
      'defineProps<{ state?: { busy: boolean } }>()',
      '</script>',
      '<template>',
      '  <Loader2 :class="state!.busy && \'animate-spin\'" />',
      '  <h3 :class="(state ? \'uppercase tracking-wider\' : \'\') as string">x</h3>',
      '</template>',
      '',
    ].join('\n')
    const [result] = await new ESLint({ cwd: fileURLToPath(root) }).lintText(code, {
      filePath: fileURLToPath(new URL('src/components/FormChromeProbe.vue', root)),
    })
    const byRule = result.messages
      .filter((m) => m.ruleId === 'puppeteer/no-raw-form-chrome')
      .map((m) => `${m.line} ${m.messageId}`)
    assert.deepEqual(byRule, ['6 bareSpinner', '7 shoutingHeading'])
    const tmp = mkdtempSync(join(tmpdir(), 'form-chrome-'))
    try {
      mkdirSync(join(tmp, 'src/components'), { recursive: true })
      writeFileSync(join(tmp, 'src/components/FormChromeProbe.vue'), code)
      const offenders = collectOffenders(new URL(`file://${tmp}/`))
      assert.deepEqual(offenders.map((o) => `${o.line} ${o.token}`), byRule)
    } finally {
      rmSync(tmp, { recursive: true, force: true })
    }
  })

  it('re-exports the restyle baseline functions, keyed by kind', () => {
    const offenders = [
      { file: 'src/b.vue', token: 'labelTypography', line: 9 },
      { file: 'src/a.vue', token: 'bareSpinner', line: 3 },
      { file: 'src/a.vue', token: 'labelTypography', line: 4 },
    ]
    const baseline = buildBaseline(offenders)
    assert.deepEqual(Object.keys(baseline.files), ['src/a.vue', 'src/b.vue'])
    assert.deepEqual(compareToBaseline(offenders, baseline), { added: [], stale: [] })
    const { added, stale } = compareToBaseline(offenders.slice(1), baseline)
    assert.deepEqual(added, [])
    assert.deepEqual(stale, [{ file: 'src/b.vue', token: 'labelTypography', count: 0, allowed: 1 }])
  })

  it('the committed baseline lists only known kinds of checked files', () => {
    const url = new URL('eslint-rules/no-raw-form-chrome.baseline.json', root)
    const baseline = JSON.parse(readFileSync(url, 'utf8'))
    assert.equal(baseline.version, 1)
    for (const [relPath, kinds] of Object.entries(baseline.files)) {
      assert.equal(isFormChromeFile(relPath), true, relPath)
      for (const [kind, entry] of Object.entries(kinds)) {
        assert.ok(KINDS.includes(kind), `${relPath}: ${kind}`)
        assert.deepEqual(Object.keys(entry), ['count'], `${relPath}: ${kind} keeps counts only`)
      }
    }
  })
})

test('the frontend CI job checks the form chrome baseline right after the restyle one', () => {
  const ci = readFileSync(new URL('.github/workflows/ci.yml', root), 'utf8')
  const restyle = ci.indexOf('- name: Check primitive restyle baseline\n')
  const formChrome = ci.indexOf('- name: Check form chrome baseline\n')
  assert.ok(restyle >= 0, 'restyle baseline step not found')
  assert.ok(formChrome > restyle, 'no "Check form chrome baseline" step after the restyle one')
  const between = ci.slice(restyle, formChrome)
  assert.equal((between.match(/- name:/g) ?? []).length, 1, 'no other step in between')
  const tail = ci.slice(formChrome)
  const end = tail.slice(1).search(/\n\s*\n|\n {6}[-#]/)
  const step = end < 0 ? tail : tail.slice(0, end + 1)
  assert.match(step, /^\s*run: node scripts\/eslint-form-chrome-baseline\.mjs --check$/m)
  assert.doesNotMatch(step, /continue-on-error/)
  assert.doesNotMatch(step, /^\s*if:/m)
})
