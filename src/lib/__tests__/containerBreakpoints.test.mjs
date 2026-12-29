import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// The info bar and the Notes header fold by their own width, not the window's:
// a split view or an open sidebar makes them narrow on a wide window.
const read = (p) => readFileSync(new URL(`../../components/${p}`, import.meta.url), 'utf8')
const statusBar = read('sessions/RunStatusBar.vue')
const contextChip = read('sessions/SessionContextChip.vue')
const connections = read('sessions/SessionConnectionsMenu.vue')
const links = read('sessions/SessionLinksMenu.vue')
const notes = read('notes/NotesWorkspace.vue')
const reminder = read('notes/NotesOptionsPopover.vue')

test('info bar is a named container and the context number folds by it', () => {
  assert.match(statusBar, /<footer\s+class="[^"]*@container\/infobar[^"]*"/)
  assert.match(contextChip, /percent !== null && '@max-\[22rem\]\/infobar:hidden'/)
})

test('the context number folds for Codex too, but only while a percent bar shows', () => {
  assert.doesNotMatch(contextChip, /!codexReading && '@max-/)
  // Without a percent there is no bar: the number is the only reading and stays.
  assert.match(contextChip, /<span v-if="percent !== null" class="relative h-1 w-12/)
})

test('connections and links fold their counts at a second, narrower info bar step', () => {
  const folded = /<span[^>]*class="tabular-nums @max-\[13rem\]\/infobar:hidden"[^>]*>\{\{ summary\.total \}\}<\/span>/
  assert.match(connections, folded)
  assert.match(links, folded)
  // The count is also in the chip title / aria-label, so folding loses nothing.
  assert.match(connections, /:aria-label="title"/)
  assert.match(links, /:aria-label="title"/)
  assert.ok(13 < 22, 'the count step sits below the context step')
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
