// Unit tests for lib/listCursor.ts (keyboard cursor over search hits and chart days).
// Run: node --test src/lib/__tests__/listCursor.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { flatHits, keepIndexInList, moveCursor } from '../listCursor.ts'

test('empty list always gives -1', () => {
  for (const k of ['ArrowUp', 'ArrowDown', 'Home', 'End']) assert.equal(moveCursor(-1, 0, k), -1)
})

test('down enters at the first item and stops at the last', () => {
  assert.equal(moveCursor(-1, 3, 'ArrowDown'), 0)
  assert.equal(moveCursor(0, 3, 'ArrowDown'), 1)
  assert.equal(moveCursor(2, 3, 'ArrowDown'), 2)
})

test('up from the first item returns to the box; from the box stays there', () => {
  assert.equal(moveCursor(1, 3, 'ArrowUp'), 0)
  assert.equal(moveCursor(0, 3, 'ArrowUp'), -1)
  assert.equal(moveCursor(-1, 3, 'ArrowUp'), -1)
})

test('Home and End jump to the ends', () => {
  assert.equal(moveCursor(1, 4, 'Home'), 0)
  assert.equal(moveCursor(1, 4, 'End'), 3)
})

test('flatHits walks across group borders in order', () => {
  const groups = [{ hits: [{ offset: 5 }, { offset: 9 }] }, { hits: [] }, { hits: [{ offset: 2 }] }]
  assert.deepEqual(flatHits(groups), [
    { groupIndex: 0, offset: 5 },
    { groupIndex: 0, offset: 9 },
    { groupIndex: 2, offset: 2 },
  ])
  assert.deepEqual(flatHits([]), [])
})

test('an index past the end of a shrunk list falls back to the first item', () => {
  assert.equal(keepIndexInList(1, 3), 1)
  assert.equal(keepIndexInList(4, 2), 0)
  assert.equal(keepIndexInList(2, 2), 0)
  assert.equal(keepIndexInList(0, 0), 0)
})

// The `@` popup kept the old index when its list shrank while open (a file list
// refresh, a live init with fewer skills), so Enter / Tab passed undefined to
// selectMention and threw at `item.kind`.
test('the composer @ popup keeps its index inside the list and ignores a missing row', () => {
  const src = readFileSync(new URL('../../components/sessions/useComposerMention.ts', import.meta.url), 'utf8')
  assert.match(src, /watch\(\(\) => mentionItems\.value\.length, \(n\) => \{ mentionIndex\.value = keepIndexInList\(mentionIndex\.value, n\) \}\)/)
  assert.match(src, /function selectMention\(item: MentionItem \| undefined\) \{\n\s+if \(!item\) return\n/)
})

// Same hazard in the Controller's composer: its file list (props.projectFiles)
// can shrink while the `@` popup is open.
test('the Controller composer @ popup keeps its index inside the list and ignores a missing row', () => {
  const src = readFileSync(new URL('../../controller/components/SessionComposer.vue', import.meta.url), 'utf8')
  assert.match(src, /watch\(\(\) => mentionItems\.value\.length, \(n\) => \{ mentionIndex\.value = keepIndexInList\(mentionIndex\.value, n\) \}\)/)
  assert.match(src, /function selectMention\(path: string \| undefined\): void \{\n\s+if \(!path\) return\n/)
})
