// The Status / Priority / Deadline captions of NoteFieldRow are FormField labels: the field
// context hands the label's id to the AppSelect trigger, and Deadline (a date + a time) is a
// `group` whose controls keep their own names. No hand-written <label> can be orphaned. Source check.
// Run: node --test src/lib/__tests__/noteFieldCaptions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const raw = readFileSync(new URL('../../components/notes/NoteFieldRow.vue', import.meta.url), 'utf8')
const src = raw.replace(/<!--[\s\S]*?-->/g, '')

test('NoteFieldRow has no <label> element', () => {
  assert.doesNotMatch(src, /<label[\s>]/)
})

test('the three field captions are FormField labels, Deadline a group', () => {
  assert.match(src, /<FormField :label="t\('noteFields\.status'\)">\s*<AppSelect\b/)
  assert.match(src, /<FormField :label="t\('noteFields\.priority'\)">\s*<AppSelect\b/)
  assert.match(src, /<FormField :label="t\('noteFields\.deadline'\)" group>\s*<DeadlineField\b/)
})
