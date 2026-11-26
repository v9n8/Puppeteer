// The "files changed" list of a persisted run is filled by a fire-and-forget
// scan. Its answer, success or failure, may arrive after the user opened another
// run, and must then leave that run's list alone.
// Static check: the composable needs the app's stores, so it is not mounted here.
// Run: node --test src/lib/__tests__/historyToolEntries.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const src = readFileSync(new URL('../../components/sessions/useRunLog.ts', import.meta.url), 'utf8')
const GUARD = 'if (viewingLogRunId.value !== runId) return'
const WRITE = 'historyToolEntries.value ='

function loadHistoryToolEntriesBody() {
  const fn = src.match(/async function loadHistoryToolEntries\(runId: string\) \{([\s\S]*?)\n {2}\}/)
  assert.ok(fn, 'loadHistoryToolEntries not found')
  return fn[1]
}

test('a late tool-record answer only writes the list of the run still on screen', () => {
  const body = loadHistoryToolEntriesBody()
  const at = body.search(/\} catch \(\w+\) \{/)
  assert.notEqual(at, -1, 'no catch block')
  for (const [name, block] of [['success path', body.slice(0, at)], ['catch', body.slice(at)]]) {
    const write = block.indexOf(WRITE)
    assert.notEqual(write, -1, `${name}: no write to historyToolEntries`)
    const guard = block.indexOf(GUARD)
    assert.ok(guard !== -1 && guard < write, `${name}: the run-id check must come before the write`)
  }
})
