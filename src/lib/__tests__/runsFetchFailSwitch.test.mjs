// Runs store: when `list_runs` fails for a project other than the one whose rows
// are on screen, those rows are dropped (they are not this project's), the error
// still reaches the caller, and a failure of an older, overtaken call leaves the
// list alone. Static check: the repo has no store harness.
// Run: node --test src/lib/__tests__/runsFetchFailSwitch.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const STORE = new URL('../../stores/runs.ts', import.meta.url)

test('fetchRuns clears another project\'s rows when the load fails, and rethrows', () => {
  const src = readFileSync(STORE, 'utf8')
  const fn = src.match(/async function fetchRuns\(project_id: string[^)]*\) \{([\s\S]*?)\n  \}\n/)
  assert.ok(fn, 'fetchRuns not found')
  const body = fn[1]
  assert.match(body, /const mine = \+\+fetchTicket/)
  const caught = body.match(/\} catch \(e\) \{([\s\S]*?)\n    \} finally \{/)
  assert.ok(caught, 'fetchRuns has no catch')
  assert.match(caught[1], /if \(mine === fetchTicket && loadedProjectId\.value !== project_id\) \{[\s\S]*?runs\.value = \[\][\s\S]*?loadedProjectId\.value = null[\s\S]*?\}/)
  assert.match(caught[1], /\n\s+throw e$/)
})
