// A quote's note is required (UX-176): the pure blank-note rule, then source-level
// checks of the two places that ask before a blank note goes through (the Quote
// popover on create, the composer card on edit), in the style of reviewUiV3ds3.test.mjs.
// Run: node --test src/lib/__tests__/quoteNoteRequired.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { entryOrTextQuote, fileQuote, isBlankNote } from '../quote.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))

test('isBlankNote: missing, empty and whitespace-only notes are blank', () => {
  for (const note of [undefined, null, '', '   ', '\t\n ']) assert.equal(isBlankNote(note), true, JSON.stringify(note))
})

test('isBlankNote: any visible character makes a note', () => {
  assert.equal(isBlankNote('a'), false)
  assert.equal(isBlankNote('  a  '), false)
})

test('a whitespace-only note is never stored on a new quote', () => {
  assert.equal('note' in fileQuote('q1', 'x', { path: 'a.ts' }, '  \n'), false)
  assert.equal('note' in entryOrTextQuote('q2', 'x', null, null, '  '), false)
  assert.equal(entryOrTextQuote('q3', 'x', null, null, ' why? ').note, ' why? ')
})

test('the Quote popover asks before saving a blank note, hidden and deaf to Esc while it asks', () => {
  const src = read('../../components/QuoteNotePopover.vue')
  assert.match(src, /async function save\(\) \{\s*if \(asking\.value\) return\s*if \(!isBlankNote\(note\.value\)\)/)
  assert.match(src, /cancelLabel: t\('selection\.quoteNote\.keepTyping'\)/)
  assert.match(src, /confirmLabel: t\('selection\.quoteNote\.discard'\)/)
  assert.match(src, /focusCancel: true/)
  assert.match(src, /function onKeydown\(e: KeyboardEvent\) \{\s*if \(asking\.value \|\|/)
  // Both teleported layers, the click-catcher and the dialog, hide while the confirm is open.
  assert.equal(src.match(/v-show="!asking"/g)?.length, 2)
})

test('the composer card asks before a cleared note goes through, and leaves a legacy blank note alone', () => {
  const src = read('../../components/sessions/ComposerQuoteBlock.vue')
  assert.match(src, /if \(isBlankNote\(editText\.value\)\) \{\s*if \(!isBlankNote\(current\.note\)\) void confirmClearNote\(id\)\s*return\s*\}/)
  assert.match(src, /async function confirmClearNote\(id: string\) \{[\s\S]*?cancelLabel: t\('run\.quotes\.keepNote'\)[\s\S]*?focusCancel: true[\s\S]*?emit\('remove', id\)/)
  // The pencil reads a whitespace-only note as no note.
  assert.equal(src.match(/isBlankNote\(q\.note\) \? t\('run\.quotes\.addNote'\) : t\('run\.quotes\.editNote'\)/g)?.length, 2)
})

test('the blank-note confirms are translated, and the note placeholders no longer say optional', () => {
  for (const lang of ['en', 'vi']) {
    const sel = json(`../../i18n/locales/${lang}/selection.json`).quoteNote
    const run = json(`../../i18n/locales/${lang}/run.json`).quotes
    for (const key of ['blankTitle', 'blankMessage', 'keepTyping', 'discard']) assert.ok(sel[key], `${lang} selection.quoteNote.${key}`)
    for (const key of ['clearNoteTitle', 'clearNoteMessage', 'keepNote']) assert.ok(run[key], `${lang} run.quotes.${key}`)
    for (const text of [sel.notePlaceholder, sel.notePlaceholderKeys, run.notePlaceholder]) {
      assert.doesNotMatch(text, /optional|không bắt buộc/i, `${lang}: ${text}`)
    }
  }
})
