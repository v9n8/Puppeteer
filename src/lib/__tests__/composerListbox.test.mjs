// The composer's `/` palette and `@` / `#` list are listboxes driven from the
// textarea: which list and row the textarea points screen readers at, and when
// a mousemove may take the highlight from the keyboard row (lib/composerListbox),
// plus each composer's wiring of both (side chat, main, Controller).
// Run: node --test src/lib/__tests__/composerListbox.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { composerListAria, listboxOptionId, pointerMoved, pointerTracker } from '../composerListbox.ts'

const list = (id, open, count, index) => ({ id, open, count, index })
const none = { controls: undefined, activeDescendant: undefined }

test('the open slash palette is the textarea\'s list, its highlighted row the active one', () => {
  assert.deepEqual(composerListAria(list('s', true, 5, 2), list('m', false, 0, 0)), {
    controls: 's', activeDescendant: listboxOptionId('s', 2),
  })
})

test('the mention list is used when the slash palette is closed', () => {
  assert.deepEqual(composerListAria(list('s', false, 5, 0), list('m', true, 3, 1)), {
    controls: 'm', activeDescendant: listboxOptionId('m', 1),
  })
})

test('both open: the slash palette wins, as the keyboard handler', () => {
  assert.deepEqual(composerListAria(list('s', true, 2, 0), list('m', true, 3, 1)), {
    controls: 's', activeDescendant: listboxOptionId('s', 0),
  })
})

test('an open slash palette without rows is not rendered: the mention list is used', () => {
  assert.deepEqual(composerListAria(list('s', true, 0, 0), list('m', true, 3, 2)), {
    controls: 'm', activeDescendant: listboxOptionId('m', 2),
  })
})

test('no list with rows (closed, or the # off / empty notice): no attributes', () => {
  assert.deepEqual(composerListAria(list('s', false, 0, 0), list('m', false, 0, 0)), none)
  assert.deepEqual(composerListAria(list('s', false, 4, 1), list('m', false, 3, 0)), none)
  assert.deepEqual(composerListAria(list('s', false, 0, 0), list('m', true, 0, 0)), none)
})

test('an index outside the rows names the list but no row', () => {
  assert.deepEqual(composerListAria(list('s', true, 3, -1), list('m', false, 0, 0)), { controls: 's', activeDescendant: undefined })
  assert.deepEqual(composerListAria(list('s', true, 3, 3), list('m', false, 0, 0)), { controls: 's', activeDescendant: undefined })
  assert.deepEqual(composerListAria(list('s', false, 0, 0), list('m', true, 2, 2)), { controls: 'm', activeDescendant: undefined })
})

test('row ids differ across lists and across rows', () => {
  assert.notEqual(listboxOptionId('a', 1), listboxOptionId('b', 1))
  assert.notEqual(listboxOptionId('a', 1), listboxOptionId('a', 2))
  assert.equal(listboxOptionId('a', 1), listboxOptionId('a', 1))
})

test('row ids never look like a useId() id (v-<n> or v-<k>-<n> under an async boundary)', () => {
  assert.notEqual(listboxOptionId('v-5', 3), 'v-5-3')
  assert.match(listboxOptionId('v-5', 3), /^v-5-opt3$/)
  assert.doesNotMatch(listboxOptionId('v-0-2', 0), /^v-\d+(-\d+)?$/)
})

test('a mousemove at the last seen point is a list scrolling under a still pointer', () => {
  assert.equal(pointerMoved(null, { x: 10, y: 20 }), true)
  assert.equal(pointerMoved({ x: 10, y: 20 }, { x: 10, y: 20 }), false)
  assert.equal(pointerMoved({ x: 10, y: 20 }, { x: 11, y: 20 }), true)
  assert.equal(pointerMoved({ x: 10, y: 20 }, { x: 10, y: 21 }), true)
})

test('pointer tracker: a pointer resting off the rows, then a row scrolls under it', () => {
  // The composer records every move (window listener) and asks `moved` on a row:
  // hover a row at P, rest on the hint row at Q, then a row scrolls under Q.
  const pointer = pointerTracker()
  assert.equal(pointer.moved({ x: 5, y: 5 }), true, 'the first move counts')
  assert.equal(pointer.moved({ x: 5, y: 5 }), false, 'a row move stores its point')
  pointer.record({ x: 5, y: 40 })
  assert.equal(pointer.moved({ x: 5, y: 40 }), false, 'the fake move at the resting point')
  assert.equal(pointer.moved({ x: 6, y: 40 }), true, 'a real move')
})

test('pointer tracker: each tracker has its own last point', () => {
  const a = pointerTracker()
  const b = pointerTracker()
  a.record({ x: 1, y: 1 })
  assert.equal(b.moved({ x: 1, y: 1 }), true)
  assert.equal(a.moved({ x: 1, y: 1 }), false)
})

const src = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
// The opening tag that starts at `from`.
const openTag = (text, from) => text.slice(from, text.indexOf('>', from) + 1)

// The three composers (side chat, main, Controller) share the wiring and its names.
const hasAll = (tag, attrs, what) => {
  for (const attr of attrs) assert.ok(tag.includes(attr), `${what} has ${attr}`)
}
const optionAttrs = (list, index) => [
  `:id="listboxOptionId(${list}ListId, i)"`, 'role="option"', 'tabindex="-1"', `:aria-selected="i === ${index}"`,
]
const listAriaBindings = [':aria-controls="listAria.controls"', ':aria-activedescendant="listAria.activeDescendant"']
// A right, middle or Ctrl press (a secondary click on macOS, button 0 + ctrlKey) inserts nothing: every
// press handler takes a plain primary press only (`.prevent` first, so any press still keeps focus in the
// textarea; a touch tap is button 0 without modifiers). Bare focus-keepers stay.
function assertPrimaryPressOnly(c, what, handlers) {
  assert.doesNotMatch(c, /@mousedown\.prevent(\.left)?="/, `${what}: a press handler without .left.exact`)
  for (const h of handlers) assert.ok(c.includes(`@mousedown.prevent.left.exact="${h}"`), `${what}: ${h} on a primary press`)
}

function assertPointerWiring(c, teardown, mentionWrapper) {
  assert.match(c, /const pointer = pointerTracker\(\)/)
  assert.match(c, /const pointerAt = \(e: MouseEvent\): PointerPoint => \(\{ x: e\.clientX, y: e\.clientY \}\)/)
  assert.match(c, /function pointerMovedOn\(e: MouseEvent\): boolean \{\s*return pointer\.moved\(pointerAt\(e\)\)\s*\}/)
  // Every real move is recorded, not only those over rows; bubble phase, so a row's handler compares first.
  assert.match(c, /function recordPointer\(e: MouseEvent\) \{\s*pointer\.record\(pointerAt\(e\)\)\s*\}/)
  // Whole lines, so a commented-out listener does not pass.
  assert.match(c, /^onMounted\(\(\) => window\.addEventListener\('mousemove', recordPointer, \{ passive: true \}\)\)$/m)
  assert.match(c, new RegExp(`^${teardown}\\(\\(\\) => window\\.removeEventListener\\('mousemove', recordPointer\\)\\)$`, 'm'))
  assert.doesNotMatch(c, /addEventListener\('mousemove', recordPointer, \{[^}]*capture/)
  assert.match(c, /function hoverSlash\(e: MouseEvent, i: number\) \{\s*if \(pointerMovedOn\(e\)\) slashIndex\.value = i\s*\}/)
  assert.match(c, /function hoverMention\(e: MouseEvent, i: number\) \{\s*if \(pointerMovedOn\(e\)\) mentionIndex\.value = i\s*\}/)
  const at = c.indexOf(mentionWrapper)
  assert.ok(at >= 0 && openTag(c, at).includes('ref="mentionListEl"'), 'mention wrapper ref')
  assert.match(c, /watch\(mentionIndex, async \(i\) => \{\s*await nextTick\(\)\s*mentionListEl\.value\?\.querySelector<HTMLElement>\(`\[data-mention-row="\$\{i\}"\]`\)\?\.scrollIntoView\(\{ block: 'nearest' \}\)/)
}

test('wiring: the side chat composer\'s lists are named listboxes the textarea points at', () => {
  const c = src('../../components/sessions/SideChatComposer.vue')
  assert.match(c, /import \{[^}]*\buseId\b[^}]*\} from 'vue'/)
  assert.match(c, /import \{ composerListAria, listboxOptionId, pointerTracker, type PointerPoint \} from '@\/lib\/composerListbox'/)
  assert.match(c, /const slashListId = useId\(\)/)
  assert.match(c, /const mentionListId = useId\(\)/)
  assert.match(c, /const listAria = computed\(\(\) => composerListAria\(\s*\{ id: slashListId, open: slashOpen\.value, count: slashItems\.value\.length, index: slashIndex\.value \},\s*\{ id: mentionListId, open: mentionPopup\.value === 'rows', count: mentionItems\.value\.length, index: mentionIndex\.value \},/)

  assert.match(c, /<ul :id="slashListId" role="listbox" :aria-label="t\('run\.slashListLabel'\)"/)
  const slashRow = openTag(c, c.lastIndexOf('<li', c.indexOf('v-for="(row, i) in slashRows"')))
  for (const attr of [
    ':id="listboxOptionId(slashListId, i)"', 'role="option"', 'tabindex="-1"', ':aria-selected="i === slashIndex"',
    '@mousemove="hoverSlash($event, i)"', '@mousedown.prevent.left.exact="selectSlash(row.name)"',
  ]) assert.ok(slashRow.includes(attr), `slash row has ${attr}`)

  assert.match(c, /<ul v-else :id="mentionListId" role="listbox" :aria-label="t\('run\.mentionListLabel'\)"/)
  const mentionRow = openTag(c, c.lastIndexOf('<li', c.indexOf('@mousedown.prevent.left.exact="selectMention(item)"')))
  for (const attr of [
    ':id="listboxOptionId(mentionListId, i)"', 'role="option"', 'tabindex="-1"', ':aria-selected="i === mentionIndex"',
    ':data-mention-row="i"', '@mousemove="hoverMention($event, i)"',
  ]) assert.ok(mentionRow.includes(attr), `mention row has ${attr}`)

  // Hint and session group headers stay outside the options.
  const headers = [...c.matchAll(/role="presentation"/g)].map((m) => openTag(c, c.lastIndexOf('<li', m.index)))
  assert.equal(headers.length, 2)
  for (const h of headers) assert.ok(!h.includes(':id=') && !h.includes('aria-selected'), h)

  const textarea = openTag(c, c.indexOf('<textarea'))
  assert.ok(textarea.includes(':aria-controls="listAria.controls"'), 'textarea aria-controls')
  assert.ok(textarea.includes(':aria-activedescendant="listAria.activeDescendant"'), 'textarea aria-activedescendant')
  assert.doesNotMatch(c, /@mouseenter/)
  assertPrimaryPressOnly(c, 'side chat', ['selectSlash(row.name)', 'openPrInbox', 'selectMention(item)'])
})

test('wiring: only a real pointer move takes the highlight; the mention list keeps its keyboard row in view', () => {
  const c = src('../../components/sessions/SideChatComposer.vue')
  assertPointerWiring(c, 'onBeforeUnmount', '<div\n        v-if="mentionPopup"')
  assert.doesNotMatch(c, /lastPointer/)
})

test('wiring: the main composer\'s lists are named listboxes its textarea points at', () => {
  const c = src('../../components/sessions/RunComposer.vue')
  assert.match(c, /import \{[^}]*\buseId\b[^}]*\} from 'vue'/)
  assert.match(c, /import \{ composerListAria, listboxOptionId, pointerTracker, type PointerPoint \} from '@\/lib\/composerListbox'/)
  assert.match(c, /const slashListId = useId\(\)/)
  assert.match(c, /const mentionListId = useId\(\)/)
  assert.match(c, /const listAria = computed\(\(\) => composerListAria\(\s*\{ id: slashListId, open: slashOpen\.value, count: slashItems\.value\.length, index: slashIndex\.value \},\s*\{ id: mentionListId, open: mentionPopup\.value === 'rows', count: mentionItems\.value\.length, index: mentionIndex\.value \},/)

  assert.match(c, /<ul :id="slashListId" role="listbox" :aria-label="t\('run\.slashListLabel'\)"/)
  const slashRow = openTag(c, c.lastIndexOf('<li', c.indexOf('v-for="(row, i) in paletteRows"')))
  hasAll(slashRow, [
    ...optionAttrs('slash', 'slashIndex'), ':data-slash-row="i"',
    '@mousemove="hoverSlash($event, i)"', '@mousedown.prevent.left.exact="selectSlash(row.name)"',
  ], 'slash row')

  assert.match(c, /<ul v-else :id="mentionListId" role="listbox" :aria-label="t\('run\.mentionListLabel'\)"/)
  const mentionRow = openTag(c, c.lastIndexOf('<li', c.indexOf('@mousedown.prevent.left.exact="selectMention(item)"')))
  hasAll(mentionRow, [
    ...optionAttrs('mention', 'mentionIndex'), ':data-mention-row="i"', '@mousemove="hoverMention($event, i)"',
  ], 'mention row')

  // The hint and session group headers stay outside the options.
  const headers = [...c.matchAll(/role="presentation"/g)].map((m) => openTag(c, c.lastIndexOf('<li', m.index)))
  assert.equal(headers.length, 2)
  for (const h of headers) assert.ok(!h.includes(':id=') && !h.includes('aria-selected'), h)

  // Only the main textarea drives the lists; the queued-message editor comes first in the file.
  const main = openTag(c, c.lastIndexOf('<textarea', c.indexOf('ref="composerEl"')))
  hasAll(main, listAriaBindings, 'main textarea')
  const queued = openTag(c, c.lastIndexOf('<textarea', c.indexOf('v-model="queuedEditText"')))
  assert.ok(!queued.includes('aria-controls') && !queued.includes('aria-activedescendant'), queued)
  assert.doesNotMatch(c, /@mouseenter/)
  assertPrimaryPressOnly(c, 'main composer', ['selectSlash(row.name)', 'openPrInbox', 'selectMention(item)'])
})

test('wiring: the main composer: only a real pointer move takes the highlight; the mention list keeps its keyboard row in view', () => {
  assertPointerWiring(src('../../components/sessions/RunComposer.vue'), 'onBeforeUnmount', '<div\n        v-if="mentionPopup"')
})

test('wiring: the Controller composer\'s lists are named listboxes its textarea points at', () => {
  const c = src('../../controller/components/SessionComposer.vue')
  assert.match(c, /import \{[^}]*\buseId\b[^}]*\} from 'vue'/)
  assert.match(c, /import \{ composerListAria, listboxOptionId, pointerTracker, type PointerPoint \} from '@\/lib\/composerListbox'/)
  assert.match(c, /const slashListId = useId\(\)/)
  assert.match(c, /const mentionListId = useId\(\)/)
  assert.match(c, /const listAria = computed\(\(\) => composerListAria\(\s*\{ id: slashListId, open: slashOpen\.value, count: slashItems\.value\.length, index: slashIndex\.value \},\s*\{ id: mentionListId, open: mentionOpen\.value, count: mentionItems\.value\.length, index: mentionIndex\.value \},/)

  assert.match(c, /<ul :id="slashListId" role="listbox" :aria-label="t\('run\.slashListLabel'\)"/)
  const slashRow = openTag(c, c.lastIndexOf('<li', c.indexOf('v-for="(cmd, i) in slashItems"')))
  hasAll(slashRow, [
    ...optionAttrs('slash', 'slashIndex'), ':data-slash-row="i"',
    '@mousemove="hoverSlash($event, i)"', '@mousedown.prevent.left.exact="selectSlash(cmd)"',
  ], 'slash row')

  assert.match(c, /<ul :id="mentionListId" role="listbox" :aria-label="t\('run\.mentionListLabel'\)"/)
  const mentionRow = openTag(c, c.lastIndexOf('<li', c.indexOf('v-for="(item, i) in mentionItems"')))
  hasAll(mentionRow, [
    ...optionAttrs('mention', 'mentionIndex'), ':data-mention-row="i"',
    '@mousemove="hoverMention($event, i)"', '@mousedown.prevent.left.exact="selectMention(item)"',
  ], 'mention row')
  assert.doesNotMatch(c, /role="presentation"/)

  assert.equal([...c.matchAll(/<textarea/g)].length, 1)
  hasAll(openTag(c, c.indexOf('<textarea')), listAriaBindings, 'textarea')
  assert.doesNotMatch(c, /@mouseenter/)
  assertPrimaryPressOnly(c, 'Controller composer', ['selectSlash(cmd)', 'selectMention(item)'])
})

test('wiring: the Controller composer: only a real pointer move takes the highlight; the mention list keeps its keyboard row in view', () => {
  assertPointerWiring(
    src('../../controller/components/SessionComposer.vue'), 'onUnmounted', '<div\n        v-if="mentionOpen && mentionItems.length"',
  )
})

test('the list names exist in both locales', () => {
  for (const locale of ['en', 'vi']) {
    const run = JSON.parse(src(`../../i18n/locales/${locale}/run.json`))
    assert.ok(run.slashListLabel?.trim(), `${locale} slashListLabel`)
    assert.ok(run.mentionListLabel?.trim(), `${locale} mentionListLabel`)
  }
})
