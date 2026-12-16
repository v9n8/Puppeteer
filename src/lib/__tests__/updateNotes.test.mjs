// Unit tests for lib/updateNotes.ts (the notes of the offered release).
// Run: node --test src/lib/__tests__/updateNotes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { MAX_NOTE_ITEMS, notesView, releaseUrl, sortedNotes } from '../updateNotes.ts'
import { noteText } from '../whatsNew.ts'

// The notes of the canonical `available` wire example.
const WIRE_NOTES = JSON.parse(
  '{"date":"2026-12-20","items":[{"kind":"fixed","en":"A","vi":"B"}]}',
)

const item = (kind, n) => ({ kind, en: `${kind} ${n}`, vi: `${kind} ${n} vi` })

test('notesView: the canonical notes pass through unchanged', () => {
  assert.deepEqual(notesView(WIRE_NOTES), WIRE_NOTES)
})

test('notesView: anything but the expected shape is null', () => {
  const ok = { kind: 'added', en: 'a', vi: 'b' }
  for (const bad of [
    undefined,
    null,
    'notes',
    7,
    [],
    {},
    { date: '2026-12-20' },
    { date: 20261220, items: [ok] },
    { date: '2026-12-20', items: 'x' },
    { date: '2026-12-20', items: [] },
    { date: '2026-12-20', items: [null] },
    { date: '2026-12-20', items: [{ kind: 'removed', en: 'a', vi: 'b' }] },
    { date: '2026-12-20', items: [{ kind: 'added', en: 'a' }] },
    { date: '2026-12-20', items: [{ kind: 'added', en: 1, vi: 'b' }] },
    { date: '2026-12-20', items: [ok, { kind: 'toString', en: 'a', vi: 'b' }] },
  ]) {
    assert.equal(notesView(bad), null, JSON.stringify(bad))
  }
})

test('notesView: the item cap is 50', () => {
  const items = (n) => Array.from({ length: n }, (_, i) => item('added', i))
  assert.equal(notesView({ date: 'd', items: items(MAX_NOTE_ITEMS) }).items.length, 50)
  assert.equal(notesView({ date: 'd', items: items(MAX_NOTE_ITEMS + 1) }), null)
})

test('notesView: extra keys are dropped, and markup stays literal text', () => {
  const view = notesView({ date: 'd', extra: 1, items: [{ kind: 'fixed', en: '<b>x</b><script>', vi: 'v', more: true }] })
  assert.deepEqual(view, { date: 'd', items: [{ kind: 'fixed', en: '<b>x</b><script>', vi: 'v' }] })
})

test('sortedNotes: Added, Improved, Changed, Fixed, stable inside a kind', () => {
  const notes = {
    date: 'd',
    items: [item('fixed', 1), item('changed', 1), item('added', 1), item('fixed', 2), item('improved', 1), item('added', 2)],
  }
  assert.deepEqual(
    sortedNotes(notes).map((i) => i.en),
    ['added 1', 'added 2', 'improved 1', 'changed 1', 'fixed 1', 'fixed 2'],
  )
})

test('noteText: vi gets the vi text, any other locale the en text', () => {
  const [note] = sortedNotes(WIRE_NOTES)
  assert.equal(noteText(note, 'vi'), 'B')
  assert.equal(noteText(note, 'en'), 'A')
  assert.equal(noteText(note, 'ja'), 'A')
})

test('releaseUrl: the GitHub Release page of a valid version only', () => {
  assert.equal(releaseUrl('2.4.0'), 'https://github.com/v9n8/Puppeteer/releases/tag/v2.4.0')
  assert.equal(releaseUrl('2.4.0-beta.1'), 'https://github.com/v9n8/Puppeteer/releases/tag/v2.4.0-beta.1')
  assert.equal(releaseUrl(' 2.4.0 '), 'https://github.com/v9n8/Puppeteer/releases/tag/v2.4.0')
  for (const bad of ['', 'v2.4.0', '2.4', 'latest', '2.4.0/../x', '2.4.0?x=1', '2.4.0#frag', 'javascript:alert(1)', '2.4.0 evil']) {
    assert.equal(releaseUrl(bad), null, bad)
  }
})
