// A regular note's unsaved text must survive a refused clipboard copy: one localStorage
// slot, newest wins, never a vault note. Storage is read inside try, so a missing or
// blocked localStorage degrades to "not kept" instead of throwing.
// Run: node --test src/lib/__tests__/noteDraftRescue.test.mjs
import { test, afterEach } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  saveRescuedDraft,
  readRescuedDraft,
  clearRescuedDraft,
  splitDraftText,
} from '../noteDraftRescue.ts'

const realDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')

function install(storage) {
  Object.defineProperty(globalThis, 'localStorage', { value: storage, configurable: true, writable: true })
}

function fakeStorage(overrides = {}) {
  const m = new Map()
  return {
    m,
    getItem: (k) => (m.has(k) ? m.get(k) : null),
    setItem: (k, v) => void m.set(k, String(v)),
    removeItem: (k) => void m.delete(k),
    ...overrides,
  }
}

afterEach(() => {
  if (realDescriptor) Object.defineProperty(globalThis, 'localStorage', realDescriptor)
  else delete globalThis.localStorage
})

test('a saved draft reads back with its text and reason; clear empties the slot', () => {
  install(fakeStorage())
  assert.equal(saveRescuedDraft('# T\n\nbody', 'deleted'), true)
  const got = readRescuedDraft()
  assert.equal(got.text, '# T\n\nbody')
  assert.equal(got.why, 'deleted')
  assert.equal(typeof got.at, 'number')
  clearRescuedDraft()
  assert.equal(readRescuedDraft(), null)
})

test('only the newest draft is kept', () => {
  install(fakeStorage())
  saveRescuedDraft('first', 'deleted')
  saveRescuedDraft('second', 'locked')
  const got = readRescuedDraft()
  assert.equal(got.text, 'second')
  assert.equal(got.why, 'locked')
})

test('a storage that throws on write returns false and does not throw', () => {
  install(fakeStorage({ setItem: () => { throw new Error('quota') } }))
  assert.equal(saveRescuedDraft('text', 'locked'), false)
})

test('no localStorage at all: save is false, read is null, clear does not throw', () => {
  delete globalThis.localStorage
  assert.equal(saveRescuedDraft('text', 'deleted'), false)
  assert.equal(readRescuedDraft(), null)
  assert.doesNotThrow(() => clearRescuedDraft())
})

test('an unreadable, corrupt or malformed slot reads as null', () => {
  install(fakeStorage({ getItem: () => { throw new Error('blocked') } }))
  assert.equal(readRescuedDraft(), null)
  const bad = ['not json', '{}', '{"text":"","why":"deleted","at":1}', '{"text":"x","why":"other","at":1}', '{"text":"x","why":"deleted","at":"1"}']
  for (const raw of bad) {
    install(fakeStorage({ getItem: () => raw }))
    assert.equal(readRescuedDraft(), null, raw)
  }
})

test('a storage that throws on remove does not throw', () => {
  install(fakeStorage({ removeItem: () => { throw new Error('blocked') } }))
  assert.doesNotThrow(() => clearRescuedDraft())
})

test('splitDraftText is the inverse of the "# title" draft format', () => {
  assert.deepEqual(splitDraftText('# T\n\nbody'), { title: 'T', content: 'body' })
  assert.deepEqual(splitDraftText('# T\n\n'), { title: 'T', content: '' })
  assert.deepEqual(splitDraftText('plain'), { title: '', content: 'plain' })
})

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')

test('both regular-note rescue paths keep the draft; the vault pane never touches the module', () => {
  const detail = read('../../components/items/RegularNoteDetail.vue')
  const create = read('../../components/notes/RegularNoteCreate.vue')
  const vault = read('../../components/secretNotes/SecretNotesPane.vue')
  // Anchored to the catch block: a save moved before the try would also match a bare call.
  assert.match(detail, /catch \{[^}]*saveRescuedDraft\(text, why\)/)
  assert.match(create, /catch \{[^}]*saveRescuedDraft\(draftText\(\), 'locked'\)/)
  assert.match(create, /readRescuedDraft\(/)
  assert.match(create, /clearRescuedDraft\(/)
  assert.doesNotMatch(vault, /saveRescuedDraft|noteDraftRescue/)
})

test('the New note project picker is named "Project" for screen readers', () => {
  const create = read('../../components/notes/RegularNoteCreate.vue')
  // The FormField's <label> names the picker (it reaches the select through the field context).
  assert.match(create, /<FormField :label="t\('item\.fieldProject'\)">\s*<ProjectSelect\b/)
})
