// A FormField names, describes and marks its control for screen readers: the control injects the
// field's context and puts the label / hint / error ids and the invalid / required state on the
// element that takes focus. Outside a field nothing changes. Pure helper + source checks on the
// wiring of FormField, SectionLabel and the six controls (the repo has no component-mount tests).
// Run: node --test src/lib/__tests__/formFieldContext.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fieldControlAttrs, fieldLabelledBy, fieldMessageId } from '../formFieldContext.ts'
import { rowLabelledBy } from '../settingsRowLabel.ts'

// Comments removed, so a commented-out line cannot satisfy a check.
function source(rel) {
  return readFileSync(new URL(rel, import.meta.url), 'utf8')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
}

const UI = '../../components/ui/'
const state = (over = {}) => ({
  controlId: 'c1', labelId: 'l1', messageId: undefined, invalid: false, required: false, group: false, ...over,
})

// ── Pure helper ──────────────────────────────────────────────────────────────

test('a control outside a field gets nothing', () => {
  assert.deepEqual(fieldControlAttrs(null, {}), {})
  assert.deepEqual(fieldControlAttrs(undefined, { id: 'x', ariaDescribedby: 'd' }), {})
  assert.equal(fieldLabelledBy(null, {}), undefined)
  assert.equal(fieldLabelledBy(undefined, {}), undefined)
})

test('the only control of a field takes the field id unless it has its own', () => {
  assert.deepEqual(fieldControlAttrs(state(), {}), { id: 'c1' })
  assert.deepEqual(fieldControlAttrs(state(), { id: 'mine' }), {})
  assert.deepEqual(fieldControlAttrs(state({ group: true }), {}), {})
})

test('the hint or error id is added to the description, after the caller one', () => {
  assert.deepEqual(fieldControlAttrs(state({ messageId: 'm1' }), {}), { id: 'c1', 'aria-describedby': 'm1' })
  assert.equal(fieldControlAttrs(state({ messageId: 'm1' }), { ariaDescribedby: 'own msg' })['aria-describedby'], 'own msg m1')
  // No message: no key, so the caller's own aria-describedby (bound before) survives.
  assert.equal('aria-describedby' in fieldControlAttrs(state(), { ariaDescribedby: 'own' }), false)
})

test('invalid and required are only ever set to "true"', () => {
  assert.equal(fieldControlAttrs(state({ invalid: true }), {})['aria-invalid'], 'true')
  assert.equal('aria-invalid' in fieldControlAttrs(state(), {}), false)
  assert.equal(fieldControlAttrs(state({ required: true }), {})['aria-required'], 'true')
  assert.equal('aria-required' in fieldControlAttrs(state(), {}), false)
})

test('the controls of a group field are described and marked, but get no id', () => {
  const attrs = fieldControlAttrs(state({ group: true, messageId: 'm1', invalid: true, required: true }), {})
  assert.deepEqual(attrs, { 'aria-describedby': 'm1', 'aria-invalid': 'true', 'aria-required': 'true' })
})

test('the field never names the control through its attrs, so a Settings row name wins', () => {
  for (const s of [state(), state({ group: true, messageId: 'm', invalid: true, required: true })]) {
    for (const own of [{}, { id: 'x' }, { ariaDescribedby: 'd' }]) {
      assert.equal('aria-labelledby' in fieldControlAttrs(s, own), false)
    }
  }
  // AppSelect asks the row first, then the field.
  assert.equal(rowLabelledBy('row', {}) ?? fieldLabelledBy(state(), {}), 'row')
})

test('the error replaces the hint as the description, and the hint comes back when it clears', () => {
  const ids = { hintId: 'h1', errorId: 'e1' }
  assert.equal(fieldMessageId(ids, { hint: 'Short', error: 'Wrong' }), 'e1')
  assert.equal(fieldMessageId(ids, { error: 'Wrong' }), 'e1')
  assert.equal(fieldMessageId(ids, { hint: 'Short', error: '' }), 'h1')
  assert.equal(fieldMessageId(ids, { hint: 'Short', error: null }), 'h1')
  assert.equal(fieldMessageId(ids, {}), undefined)
})

test('a button control is named by the field label unless it has its own name or sits in a group', () => {
  assert.equal(fieldLabelledBy(state(), {}), 'l1')
  // An empty aria-label is no name.
  assert.equal(fieldLabelledBy(state(), { ariaLabel: '' }), 'l1')
  assert.equal(fieldLabelledBy(state(), { ariaLabel: 'Account' }), undefined)
  assert.equal(fieldLabelledBy(state(), { ariaLabelledby: 'other' }), undefined)
  assert.equal(fieldLabelledBy(state({ group: true }), {}), undefined)
})

// ── FormField and SectionLabel ───────────────────────────────────────────────

test('FormField links its label, hint and error to the control', () => {
  const src = source(`${UI}FormField.vue`)
  assert.match(src, /useId\(\)/)
  assert.match(src, /provide\(FORM_FIELD,/)
  // The provided state follows the props (computed in a reactive object), not a snapshot taken at setup.
  assert.match(src, /reactive\(\{/)
  assert.match(src, /messageId: computed\(/)
  assert.match(src, /invalid: computed\(\(\) => !!props\.error\)/)
  assert.match(src, /labelFor = computed\(\(\) => claimed\.value \?\? controlId\)/)
  assert.match(src, /<label v-if="!group" :id="labelId" :for="labelFor" class="text-xs font-medium text-foreground"/)
  assert.match(src, /<span v-else :id="labelId" class="text-xs font-medium text-foreground"/)
  assert.match(src, /:role="group \? 'group' : undefined"/)
  assert.match(src, /:aria-labelledby="group \? labelId : undefined"/)
  assert.match(src, /<span v-if="required" aria-hidden="true" class="[^"]*text-destructive"/)
  assert.doesNotMatch(src, /sr-only/, 'no spoken duplicate of the required marker')
  assert.doesNotMatch(src, /:id="controlId"/, 'the control renders the id, never the frame')
  assert.match(src, /<InfoTip v-if="tip" :text="tip"/)
  assert.match(src, /name="aside"/)
  assert.match(src, /<p v-if="hint && !error" :id="hintId" class="mt-1 text-2xs text-muted-foreground"/)
  // The live region is always there, so the first error is announced.
  const error = src.match(/<p\b[^>]*:id="errorId"[^>]*>/)?.[0] ?? ''
  assert.match(error, /aria-live="polite"/)
  assert.match(error, /text-2xs text-destructive/)
  assert.doesNotMatch(error, /v-if|v-show/)
})

test('FormField shows an optional decorative icon before its label, outside the accessible name', () => {
  const src = source(`${UI}FormField.vue`)
  const row = src.slice(src.indexOf('<div class="flex min-w-0 items-center gap-1.5">'), src.indexOf('<InfoTip'))
  // Rendered only when the caller fills the slot, so a field without it keeps its old markup.
  const prefix = row.match(/<span v-if="\$slots\['label-prefix'\]"[^>]*><slot name="label-prefix" \/><\/span>/)?.[0]
  assert.ok(prefix, 'a #label-prefix slot wrapped in a v-if span')
  assert.match(prefix, /aria-hidden="true"/)
  // No colour of its own: the caller's icon keeps its colour.
  assert.doesNotMatch(prefix, /text-/)
  // Before the label (and the group's span), never inside it, so `for` / id and the name are unchanged.
  assert.ok(row.indexOf(prefix) < row.indexOf('<label v-if="!group"'))
  const label = row.slice(row.indexOf('<label v-if="!group"'), row.indexOf('</label>'))
  // The group's span is the last element of the row (the row ends at InfoTip).
  const groupLabel = row.slice(row.indexOf('<span v-else :id="labelId"'))
  for (const cut of [label, groupLabel]) {
    assert.match(cut, /:id="labelId"/, 'the cut holds the label element')
    assert.match(cut, /\{\{ label \}\}/)
    assert.doesNotMatch(cut, /label-prefix/)
  }
})

test('the project session defaults show the shield icon before the permission mode label', () => {
  const tpl = source('../../components/ProjectSessionDefaults.vue')
  assert.match(tpl, /import \{[^}]*\bShieldAlert\b[^}]*\} from 'lucide-vue-next'/)
  assert.match(tpl, /<FormField :label="t\('settings\.ai\.defaultPermissionMode'\)">\s*<template #label-prefix><ShieldAlert class="h-3 w-3" \/><\/template>/)
})

test('a control with its own id reports it to the field once, and takes it back on unmount', () => {
  const src = source('../../composables/useFormFieldControl.ts')
  assert.match(src, /inject\(FORM_FIELD, null\)/)
  assert.match(src, /field\.claimId\(ownId\)/)
  assert.match(src, /onBeforeUnmount\(\(\) => field\.claimId\(undefined\)\)/)
  assert.match(src, /fieldControlAttrs\(field\?\.state,/)
})

test('SectionLabel is a sentence-case heading with an actions slot', () => {
  const src = source(`${UI}SectionLabel.vue`)
  assert.doesNotMatch(src, /uppercase|tracking-/)
  assert.match(src, /as: 'h3'/)
  assert.match(src, /<component :is="as" class="text-2xs font-semibold text-muted-foreground"/)
  assert.match(src, /name="actions"/)
})

test('the barrel exports both and they pull in nothing desktop-only (the phone controller imports it)', () => {
  const index = source(`${UI}index.ts`)
  assert.match(index, /export \{ default as FormField \} from '\.\/FormField\.vue'/)
  assert.match(index, /export \{ default as SectionLabel \} from '\.\/SectionLabel\.vue'/)
  // Allow-list: InfoTip is already in the barrel, so FormField adds no new module to the phone chunk.
  const imports = (rel) => [...source(rel).matchAll(/^import\b[^'"]*['"]([^'"]+)['"]/gm)].map((m) => m[1]).sort()
  assert.deepEqual(imports(`${UI}FormField.vue`), ['./InfoTip.vue', '@/lib/formFieldContext', 'vue'])
  assert.deepEqual(imports(`${UI}SectionLabel.vue`), [])
  assert.deepEqual(imports('../../composables/useFormFieldControl.ts'), ['@/lib/formFieldContext', 'vue'])
  assert.deepEqual(imports('../formFieldContext.ts'), ['./settingsRowLabel.ts', 'vue'])
})

// ── The six controls ─────────────────────────────────────────────────────────

const CONTROLS = {
  Input: `${UI}Input.vue`,
  Textarea: `${UI}Textarea.vue`,
  TimePicker: `${UI}TimePicker.vue`,
  DatePicker: `${UI}DatePicker.vue`,
  DateRangePicker: `${UI}DateRangePicker.vue`,
}

test('every control takes the field attrs after the caller attrs, so the merged description wins', () => {
  for (const [name, rel] of Object.entries(CONTROLS)) {
    const src = source(rel)
    assert.match(src, /useFormFieldControl\(attrs\)/, name)
    assert.match(src, /v-bind="\{ \.\.\.attrs, class: undefined, \.\.\.fieldAttrs \}"/, name)
  }
  const select = source('../../components/AppSelect.vue')
  assert.match(select, /useFormFieldControl\(attrs\)/)
  assert.match(select, /return \{ \.\.\.own, \.\.\.fieldAttrs\.value \}/)
})

test('Input keeps the row label before the caller and field attrs', () => {
  const input = source(CONTROLS.Input)
  const at = input.indexOf(':aria-labelledby="labelledBy"')
  const spread = input.indexOf('v-bind="{ ...attrs')
  assert.ok(at !== -1 && spread !== -1 && at < spread)
})

test('the pickers stay invalid while either their own parse error or the field error is on', () => {
  for (const rel of [CONTROLS.DatePicker, CONTROLS.TimePicker]) {
    assert.match(source(rel), /:aria-invalid="invalid \|\| fieldInvalid \|\| undefined"/, rel)
  }
  // AppSelect: the field's aria-invalid comes with controlAttrs, bound after the `invalid` prop's.
  const trigger = source('../../components/AppSelect.vue').match(/<button\s+ref="triggerRef"[\s\S]*?>/)?.[0] ?? ''
  assert.ok(trigger.indexOf(':aria-invalid="invalid || undefined"') < trigger.indexOf('v-bind="controlAttrs()"'))
})

test('AppSelect puts id and aria-* on its trigger and every other attr on its wrapper', () => {
  const src = source('../../components/AppSelect.vue')
  assert.match(src, /defineOptions\(\{ inheritAttrs: false \}\)/)
  assert.match(src, /const isControlAttr = \(key: string\) => key === 'id' \|\| key\.startsWith\('aria-'\)/)
  assert.match(src, /<div ref="containerRef" class="relative min-w-0" v-bind="rootAttrs\(\)">/)
  const trigger = src.match(/<button\s+ref="triggerRef"[\s\S]*?>/)?.[0] ?? ''
  const labelled = trigger.indexOf(':aria-labelledby="labelledBy"')
  const spread = trigger.indexOf('v-bind="controlAttrs()"')
  assert.ok(labelled !== -1 && spread > labelled, 'caller and field attrs bound after the computed name')
  // Named by the row first, else by the field; then the current value.
  assert.match(src, /rowLabelledBy\(rowLabel, own\) \?\? fieldLabelledBy\(field\?\.state, own\)/)
  assert.match(src, /:aria-labelledby="rowLabelledBy\(rowLabel, \{ ariaLabel \}\) \?\? fieldLabelledBy\(field\?\.state, \{ ariaLabel \}\)"/)
})

test('no AppSelect caller relies on id, aria-* or a native listener landing on the wrapper', async () => {
  const { readdirSync } = await import('node:fs')
  const root = new URL('../../', import.meta.url)
  const files = readdirSync(root, { recursive: true }).filter((f) => f.endsWith('.vue'))
  const found = []
  for (const f of files) {
    const src = readFileSync(new URL(f, root), 'utf8')
    for (const [tag] of src.matchAll(/<AppSelect\b[^>]*?\/?>/g)) {
      for (const [, attr] of tag.matchAll(/\s([:@]?[\w.:-]+)(?==)/g)) {
        // aria-describedby is the trigger's: AppSelect merges it with the field's message (fieldControlAttrs).
        if (/^:?(id|aria-(?!label$|describedby$)[\w-]+)$/.test(attr) || /^@(?!update:)/.test(attr)) found.push(`${f}: ${attr}`)
      }
    }
  }
  assert.deepEqual(found, [])
})

test('DateRangePicker binds the caller attrs on its trigger and names it "label value" only inside a field', () => {
  const src = source(CONTROLS.DateRangePicker)
  const trigger = src.match(/<button\b[\s\S]*?>/)?.[0] ?? ''
  assert.match(trigger, /:aria-labelledby="labelledBy"/)
  assert.match(src, /fieldLabelledBy\(field\?\.state,/)
  assert.match(src, /<span :id="labelledBy \? valueId : undefined" class="truncate">/)
})

test('DatePicker is named by the field label when it is the only control of a field', () => {
  assert.match(
    source(CONTROLS.DatePicker),
    /:aria-label="\(attrs\['aria-label'\] as string \| undefined\) \?\? \(formField && !formField\.state\.group \? undefined : placeholder \?\? t\('common\.date\.pick'\)\)"/,
  )
})

// ── Invalid look and Reduce Motion ───────────────────────────────────────────

test('an invalid control shows a destructive border and focus ring', () => {
  const field = source(`${UI}controlStyles.ts`)
  for (const cls of ['aria-[invalid=true]:border-destructive', 'aria-[invalid=true]:focus:border-destructive', 'aria-[invalid=true]:focus:ring-destructive/15']) {
    assert.ok(field.includes(cls), `fieldBase has ${cls}`)
  }
  for (const rel of [`${UI}calendarStyles.ts`, '../../components/AppSelect.vue']) {
    const src = source(rel)
    assert.ok(src.includes('aria-[invalid=true]:border-destructive'), rel)
    assert.ok(src.includes('aria-[invalid=true]:focus-visible:ring-destructive'), rel)
  }
  assert.match(source(CONTROLS.DateRangePicker), /s\.pickerTrigger\(size\)/)
})

test('Reduce Motion stops pulse and ping but keeps the spinner turning', () => {
  const css = source('../../assets/main.css')
  const blocks = []
  for (const m of css.matchAll(/@media \(prefers-reduced-motion: reduce\) \{/g)) {
    let depth = 0
    let end = m.index
    for (let i = m.index; i < css.length; i++) {
      if (css[i] === '{') depth++
      else if (css[i] === '}' && --depth === 0) { end = i; break }
    }
    // Unlayered: Tailwind's utilities sit in a layer, so only an unlayered rule beats them.
    const before = css.slice(0, m.index)
    const topLevel = (before.match(/\{/g)?.length ?? 0) === (before.match(/\}/g)?.length ?? 0)
    blocks.push({ text: css.slice(m.index, end + 1), topLevel })
  }
  const motion = blocks.find((b) => /\.animate-pulse/.test(b.text))
  assert.ok(motion, 'a reduced-motion block names .animate-pulse')
  assert.ok(motion.topLevel, 'the block is not inside an @layer')
  assert.match(motion.text, /\.animate-pulse,\s*\.animate-ping\s*\{\s*animation: none;\s*\}/)
  for (const b of blocks) assert.doesNotMatch(b.text, /animate-spin/)
  assert.match(source(`${UI}Spinner.vue`), /animate-spin/)
})

test('the design system documents forms and group headings', () => {
  const doc = readFileSync(new URL(`${UI}DESIGN_SYSTEM.md`, import.meta.url), 'utf8')
  assert.match(doc, /^### Forms \(FormField\)/m)
  assert.match(doc, /^### Group headings \(SectionLabel\)/m)
})
