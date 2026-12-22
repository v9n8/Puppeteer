// PR Inbox re-review: once the prompt is sent, the card reads "Reviewing" at
// once in both windows, even while the live status still holds the previous
// turn's `done` (run:activated may come later, or not at all for a warm turn).
// Run: node --test src/lib/__tests__/prInboxRereviewStatus.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { useRunStatusEvents } from '../../composables/useRunStatusEvents.ts'

test('PR Inbox window: noteRunning wins over a heard or snapshot status, for tracked runs only', () => {
  const runs = useRunStatusEvents(() => [{ id: 'review', status: 'done' }])
  assert.equal(runs.status('review'), undefined)
  runs.noteRunning('review')
  assert.equal(runs.status('review'), 'running')
  runs.noteRunning('other')
  assert.equal(runs.status('other'), undefined)
})

test('both windows mark the resumed run running when the prompt was sent', () => {
  const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
  const view = read('../../views/PrInboxView.vue')
  assert.match(
    view,
    /usePrInboxRereview\(runStatus, \(id\) => \{\s*if \(windowRuns\) windowRuns\.noteRunning\(id\)\s*else live\.setStatus\(id, 'running'\)\s*\}\)/,
  )
  const composable = read('../../composables/usePrInboxRereview.ts')
  assert.match(composable, /onStarted: \(id\) => \{\s*store\.markRereviewStarted\(key\)\s*noteRunning\(id\)\s*\}/)
})
