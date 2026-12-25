// AF-05: a second Run click while the first Start is still in its budget /
// settings checks does nothing, and the button shows disabled meanwhile
// (before, the second start was refused by the backend and its catch marked
// the running run failed). Run: node --test src/lib/__tests__/composerStartGuard.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const src = readFileSync(new URL('../../components/sessions/useRunComposer.ts', import.meta.url), 'utf8')
const bodyOf = (head) => {
  const start = src.indexOf(head)
  assert.ok(start > 0, `${head} not found`)
  return src.slice(start, src.indexOf('\n  }\n', start))
}

test('handleStartRun returns early while a start is in flight', () => {
  assert.match(src, /const starting = ref\(false\)/)
  const guard = bodyOf('async function handleStartRun()')
  assert.match(guard, /^async function handleStartRun\(\) \{\n\s+if \(starting\.value\) return\n\s+starting\.value = true\n/)
  assert.match(guard, /try \{ await startRunOnce\(\) \} finally \{ starting\.value = false \}/)
})

test('the start body runs only through the guard', () => {
  const once = bodyOf('async function startRunOnce()')
  assert.equal(src.match(/preflightBudget\(engine\)/g).length, 1)
  assert.match(once, /preflightBudget\(engine\)/)
  assert.match(once, /runsStore\.startRun\(/)
  assert.equal(src.match(/startRunOnce\(\)/g).length, 2) // definition + the guarded call
})

test('the primary button is disabled while a start is in flight', () => {
  const disabled = src.slice(src.indexOf('const primaryDisabled = computed('))
  assert.match(disabled.split('\n')[1], /if \(starting\.value \|\| !selection\.value\?\.ready/)
})
