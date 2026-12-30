// AppSelect keeps focus on its trigger while open, so the trigger must name the list and the
// highlighted row for screen readers (active-descendant combobox), and the option rows must
// satisfy the a11y lint without a suppression. Source checks on the template and script (the
// wiring, not the rendered tree) plus a real lint run; the pinned lines below name the exact conditions.
// Run: node --test src/lib/__tests__/appSelectA11y.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { ESLint } from 'eslint'

const root = resolve(fileURLToPath(new URL('.', import.meta.url)), '../../..')
const raw = readFileSync(new URL('../../components/AppSelect.vue', import.meta.url), 'utf8')
// Comments removed, so a commented-out line cannot satisfy a check.
const src = raw
  .replace(/<!--[\s\S]*?-->/g, '')
  .replace(/\/\*[\s\S]*?\*\//g, '')
  .replace(/^\s*\/\/.*$/gm, '')
const split = src.indexOf('\n<template>')
const script = src.slice(0, split)
const template = src.slice(split)

// The opening tag that starts at `from`; a `>` inside a quoted value does not end it.
function openTag(text, from) {
  let quoted = false
  for (let i = from; i < text.length; i++) {
    if (text[i] === '"') quoted = !quoted
    else if (text[i] === '>' && !quoted) return text.slice(from, i + 1)
  }
  return ''
}
const tagOf = (attr) => openTag(template, template.lastIndexOf('<', template.indexOf(attr)))
const bodyOf = (re) => (script.match(re) ?? [])[1] ?? ''

test('AC-002 the trigger is a combobox pointing at the list and the highlighted row', () => {
  const tag = tagOf('aria-haspopup')
  assert.ok(tag.startsWith('<button'), tag)
  for (const attr of [
    'role="combobox"',
    ':aria-haspopup="\'listbox\'"',
    ':aria-expanded="isOpen"',
    ':aria-controls="listId"',
    ':aria-activedescendant="activeDescendant"',
    ':aria-label="triggerName"',
  ]) assert.ok(tag.includes(attr), `${attr} in ${tag}`)
})

test('AH-33 the trigger name joins the field label and the chosen value', () => {
  // Label only when nothing is chosen (no placeholder appended); no label: the value as before.
  assert.match(
    script,
    /const triggerName = computed\(\(\) =>\s+props\.ariaLabel\s+\? \(selectedOption\.value \? `\$\{props\.ariaLabel\}: \$\{displayLabel\.value\}` : props\.ariaLabel\)\s+: displayLabel\.value,?\s+\)/,
  )
})

test('AH-33 the four Stats usage filters carry a translated field label in en and vi', () => {
  const view = readFileSync(new URL('../../views/StatsView.vue', import.meta.url), 'utf8')
  const filters = view.match(/<AppSelect\b[^>]*>/g) ?? []
  assert.equal(filters.length, 4, filters.join('\n'))
  const keys = filters.map((tag) => (tag.match(/:aria-label="t\('stats\.filterLabel\.(range|engine|project|account)'\)"/) ?? [])[1])
  assert.deepEqual(keys.sort(), ['account', 'engine', 'project', 'range'])
  for (const lang of ['en', 'vi']) {
    const json = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/stats.json`, import.meta.url), 'utf8'))
    assert.deepEqual(Object.keys(json.filterLabel ?? {}).sort(), ['account', 'engine', 'project', 'range'], lang)
    for (const v of Object.values(json.filterLabel)) assert.ok(typeof v === 'string' && v.trim(), lang)
  }
})

test('AC-002 activeDescendant is set only while open on a selectable highlighted row', () => {
  assert.match(script, /import \{[^}]*\buseId\b[^}]*\} from 'vue'/)
  assert.match(script, /const listId = useId\(\)/)
  const body = bodyOf(/const activeDescendant = computed\(([\s\S]*?)\n\}?\)\n/)
  for (const part of ['isOpen.value', 'highlightedIndex.value', 'isSelectable(', 'listboxOptionId(listId, ', ': undefined']) {
    assert.ok(body.includes(part), `${part} in ${body}`)
  }
  // The condition itself: closed, -1, out of range and header rows must give no descendant.
  assert.match(script, /^  return isOpen\.value && i >= 0 && i < props\.options\.length && isSelectable\(i\) \? listboxOptionId\(listId, i\) : undefined$/m)
})

test('AC-003 the list has an id and a name', () => {
  const tag = tagOf('role="listbox"')
  assert.ok(tag.startsWith('<ul'), tag)
  for (const attr of [':id="listId"', ':aria-label="listName"', 'role="listbox"', 'data-app-select-dropdown']) {
    assert.ok(tag.includes(attr), `${attr} in ${tag}`)
  }
  assert.match(script, /const listName = computed\(\(\) => props\.ariaLabel \?\? props\.placeholder \?\? t\('common\.select'\)\)/)
  // Inside a Settings row or a FormField the open list reads that label, not the placeholder;
  // a caller's own ariaLabel still names it (both helpers return undefined then).
  assert.ok(tag.includes(':aria-labelledby="rowLabelledBy(rowLabel, { ariaLabel }) ?? fieldLabelledBy(field?.state, { ariaLabel })"'), tag)
})

test('AC-003 every option has an id from listboxOptionId and tabindex -1', () => {
  const tag = tagOf('role="option"')
  assert.ok(tag.startsWith('<li'), tag)
  for (const attr of [
    ':id="listboxOptionId(listId, i)"',
    'tabindex="-1"',
    ':aria-selected="option.value === modelValue"',
    '@mousedown.prevent.left.exact="select(option.value)"',
  ]) assert.ok(tag.includes(attr), `${attr} in ${tag}`)
  assert.doesNotMatch(src, /-opt/)
})

test('AC-005/006 rows hover through the pointer tracker, recorded on window', () => {
  assert.ok(tagOf('role="option"').includes('@mousemove="hoverRow($event, i)"'))
  assert.doesNotMatch(src, /@mouseenter|@mouseleave/)
  assert.match(script, /import \{[^}]*\bpointerTracker\b[^}]*\} from '@\/lib\/composerListbox'/)
  assert.doesNotMatch(script, /function pointerMoved/)
  const hover = bodyOf(/function hoverRow\([^)]*\) \{([\s\S]*?)\n\}/)
  assert.ok(hover.includes('pointer.moved(') && hover.includes('highlightedIndex.value = i'), hover)
  // The move decides: a row takes the highlight only on a real pointer move.
  assert.match(script, /^  if \(pointer\.moved\(pointerAt\(e\)\)\) highlightedIndex\.value = i$/m)
  assert.match(script, /^function recordPointer\(e: MouseEvent\) \{\n  pointer\.record\(pointerAt\(e\)\)\n\}$/m)
  const mounted = bodyOf(/onMounted\(\(\) => \{([\s\S]*?)\n\}\)/)
  const unmount = bodyOf(/onBeforeUnmount\(\(\) => \{([\s\S]*?)\n\}\)/)
  assert.ok(mounted.includes("window.addEventListener('mousemove', recordPointer, { passive: true })"), mounted)
  assert.ok(unmount.includes("window.removeEventListener('mousemove', recordPointer)"), unmount)
})

test('AC-004 the keyboard handler still steps over headers and closes on Tab', () => {
  const key = bodyOf(/function onKeydown\([^)]*\) \{([\s\S]*?)\n\}\n/)
  for (const part of ["case 'ArrowDown'", "case 'ArrowUp'", "case 'Tab'", 'moveHighlight(1)', 'moveHighlight(-1)']) {
    assert.ok(key.includes(part), part)
  }
  assert.ok(bodyOf(/function moveHighlight\([^)]*\) \{([\s\S]*?)\n\}\n/).includes('isSelectable(i)'))
})

test('AC-011 the highlighted row is scrolled into view by id, not by child position', () => {
  const body = bodyOf(/function scrollHighlightedIntoView\(\) \{([\s\S]*?)\n\}\n/)
  assert.ok(body.includes('querySelector'), body)
  assert.ok(body.includes('listboxOptionId(listId, highlightedIndex.value)'), body)
  assert.ok(body.includes('CSS.escape('), body)
  assert.doesNotMatch(body, /\.children\[/)
})

test('AC-001 no eslint-disable in the file', () => {
  assert.doesNotMatch(raw, /eslint-disable/)
})

test('AC-001 the a11y lint reports nothing on AppSelect.vue', async () => {
  const eslint = new ESLint({ cwd: root })
  const [r] = await eslint.lintFiles(['src/components/AppSelect.vue'])
  assert.deepEqual(r.messages.map((m) => `${m.ruleId}:${m.line}`), [])
})
