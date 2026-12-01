// Switching engine on a running session asks about the budget first: if the
// user cancels that dialog, the running run must keep going. So the budget
// check has to come before the run is stopped. Static check: the repo has no
// component-mount tests.
// Run: node --test src/lib/__tests__/handoffBudgetOrder.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const COMPOSER = new URL('../../components/sessions/useRunComposer.ts', import.meta.url)

test('doHandoff checks the budget before it stops the running run', () => {
  const src = readFileSync(COMPOSER, 'utf8')
  const body = src.match(/async function doHandoff\(targetEngine: string\) \{([\s\S]*?)\n  \}\n/)
  assert.ok(body, 'doHandoff not found')
  const budget = body[1].indexOf('preflightBudget(')
  const cancel = body[1].indexOf('cancelRun(')
  assert.ok(budget >= 0, 'preflightBudget( not found in doHandoff')
  assert.ok(cancel >= 0, 'cancelRun( not found in doHandoff')
  assert.ok(budget < cancel, 'preflightBudget( must come before cancelRun(')
})

// The run keeps writing while the budget dialog is open, so the transcript is
// copied once the dialog closes, still before the run is stopped.
test('doHandoff copies the transcript after the budget check, before stopping the run', () => {
  const src = readFileSync(COMPOSER, 'utf8')
  const body = src.match(/async function doHandoff\(targetEngine: string\) \{([\s\S]*?)\n  \}\n/)
  assert.ok(body, 'doHandoff not found')
  const budget = body[1].indexOf('preflightBudget(')
  const snapshot = body[1].indexOf('const transcript = sourceText.value')
  const cancel = body[1].indexOf('cancelRun(')
  assert.ok(snapshot >= 0, 'transcript snapshot not found in doHandoff')
  assert.ok(budget < snapshot, 'the transcript must be copied after preflightBudget(')
  assert.ok(snapshot < cancel, 'the transcript must be copied before cancelRun(')
})
