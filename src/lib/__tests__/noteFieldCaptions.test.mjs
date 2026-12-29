// The Status / Priority / Deadline captions of NoteFieldRow name controls that are components
// (AppSelect, DeadlineField), so a <label> cannot target them and would be an orphan. The
// controls carry their own accessible names; the captions are plain spans. Source check.
// Run: node --test src/lib/__tests__/noteFieldCaptions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const raw = readFileSync(new URL('../../components/notes/NoteFieldRow.vue', import.meta.url), 'utf8')
const src = raw.replace(/<!--[\s\S]*?-->/g, '')

test('NoteFieldRow has no <label> element', () => {
  assert.doesNotMatch(src, /<label[\s>]/)
})

test('the three field captions are spans', () => {
  for (const key of ['status', 'priority', 'deadline']) {
    assert.match(src, new RegExp(`<span class="block text-2xs[^"]*">\\{\\{ t\\('noteFields\\.${key}'\\) \\}\\}</span>`))
  }
})
