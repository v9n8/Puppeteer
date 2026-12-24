// Every <Modal> has an accessible name, so a screen reader says which dialog
// opened. ui/Modal points aria-labelledby at its built-in header (the `title`
// prop or the #header slot); with `hide-header` there is no header, and only
// `aria-label` names it.
// Run: node --test src/lib/__tests__/modalName.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

const SRC = new URL('../../', import.meta.url).pathname
const MODAL = join(SRC, 'components/ui/Modal.vue')

function* vueFiles(dir) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name)
    if (statSync(p).isDirectory()) yield* vueFiles(p)
    else if (p.endsWith('.vue')) yield p
  }
}

// An opening <Modal …> tag: quoted attribute values may hold `>` (`=>`, comparisons).
const MODAL_TAG = /<Modal(?:\s+[^\s=/>"']+(?:="[^"]*"|='[^']*')?)*\s*\/?>/g
// Any tag, same tokenising; groups: closing slash, name, attributes, self-closing slash.
const ANY_TAG = /<(\/?)([A-Za-z][\w.:-]*)((?:\s+[^\s=/>"']+(?:="[^"]*"|='[^']*')?)*)\s*(\/?)>/g
const VOID = new Set(['area', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta', 'source', 'track', 'wbr'])
// A prop in kebab-case or camelCase, static or bound.
const attr = (tag, kebab) => {
  const camel = kebab.replace(/-(\w)/g, (_, c) => c.toUpperCase())
  return new RegExp(`\\s(?::|v-bind:)?(${kebab}|${camel})(?=[\\s=/>])`).test(tag)
}

/** Whether the Modal whose opening tag ends at `from` fills its own #header slot: a
 *  `<template #header>` among its direct children, not one of a nested component (Card, Drawer). */
function hasOwnHeaderSlot(src, from) {
  const tags = new RegExp(ANY_TAG.source, 'g')
  tags.lastIndex = from
  let depth = 0
  for (let m; (m = tags.exec(src));) {
    const [, closing, name, attrs, selfClosing] = m
    if (closing) {
      if (depth === 0) return false // this Modal's own </Modal>
      depth--
      continue
    }
    if (depth === 0 && name === 'template' && /\s(#header|v-slot:header)(?=[\s=/>]|$)/.test(attrs)) return true
    if (!selfClosing && !VOID.has(name.toLowerCase())) depth++
  }
  return false
}

/** `file:line` of each <Modal> without a name, in `source` (HTML comments ignored). */
function namelessModals(source, file) {
  const src = source.replace(/<!--[\s\S]*?-->/g, (c) => c.replace(/[^\n]/g, ' '))
  const out = []
  for (const m of src.matchAll(MODAL_TAG)) {
    const tag = m[0]
    const named = attr(tag, 'hide-header')
      ? attr(tag, 'aria-label')
      : attr(tag, 'title') || attr(tag, 'aria-label') || (!tag.endsWith('/>') && hasOwnHeaderSlot(src, m.index + tag.length))
    if (!named) out.push(`${file}:${src.slice(0, m.index).split('\n').length}`)
  }
  return out
}

test('the scanner wants aria-label on a hide-header Modal and title / aria-label / #header otherwise', () => {
  const src = [
    '<Modal :open="a > b" title="T" />',
    '<Modal :open="open" hide-header :title="t(\'x\')">x</Modal>',
    '<Modal :open="open" hide-header :aria-label="t(\'x\')">x</Modal>',
    '<Modal :open="open">',
    '  <template #header><h3>H</h3></template>',
    '</Modal>',
    '<Modal :open="open" @close="() => x > 1">y</Modal>',
    '<!-- <Modal :open="open">z</Modal> -->',
    '<Modal :open="open" hideHeader title="T">x</Modal>',
    '<Modal :open="open" :hideHeader="true" :ariaLabel="t(\'x\')">x</Modal>',
    '<Modal :open="open">',
    '  <Card><template #header>Card title</template></Card>',
    '</Modal>',
    '<Modal :open="open">',
    '  <input type="text"><Card>c</Card>',
    '  <template v-slot:header><h3>H</h3></template>',
    '</Modal>',
  ].join('\n')
  assert.deepEqual(namelessModals(src, 'f'), ['f:2', 'f:7', 'f:9', 'f:11'])
})

test('every <Modal> in the app has an accessible name', () => {
  const found = []
  let seen = 0
  for (const file of vueFiles(SRC)) {
    if (file === MODAL) continue
    const source = readFileSync(file, 'utf8')
    seen += source.match(MODAL_TAG)?.length ?? 0
    found.push(...namelessModals(source, relative(SRC, file)))
  }
  assert.ok(seen > 30, `found only ${seen} <Modal> tags: the scanner is broken`)
  assert.deepEqual(found, [])
})
