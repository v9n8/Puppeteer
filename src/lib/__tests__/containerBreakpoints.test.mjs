import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// The info bar and the Notes header fold by their own width, not the window's:
// a split view or an open sidebar makes them narrow on a wide window.
const read = (p) => readFileSync(new URL(`../../components/${p}`, import.meta.url), 'utf8')
const statusBar = read('sessions/RunStatusBar.vue')
const contextChip = read('sessions/SessionContextChip.vue')
const notes = read('notes/NotesWorkspace.vue')
const reminder = read('notes/NotesOptionsPopover.vue')

test('info bar is a named container and the context number folds by it', () => {
  assert.match(statusBar, /<footer\s+class="[^"]*@container\/infobar[^"]*"/)
  assert.match(contextChip, /percent !== null && !codexReading && '@max-\[22rem\]\/infobar:hidden'/)
})

test('Notes header is a named container and its labels fold by it', () => {
  assert.match(notes, /<PageHeader v-if="mode === 'main'"[^>]*class="@container\/notesheader"/)
  assert.match(notes, /<span class="@max-\[50rem\]\/notesheader:hidden">\{\{ t\('secretNotes\.lockNow'\) \}\}<\/span>/)
  assert.match(reminder, /<span class="@max-\[50rem\]\/notesheader:hidden">\{\{ t\(labels\.full\) \}\}<\/span>/)
  assert.match(reminder, /<span class="hidden @max-\[50rem\]\/notesheader:inline">\{\{ t\(labels\.short\) \}\}<\/span>/)
})

test('no window breakpoint left on the folded labels', () => {
  for (const src of [contextChip, notes, reminder]) assert.doesNotMatch(src, /max-\[901px\]/)
})
