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
