// Unit tests for lib/runGeneration.ts (an older sidecar's `run:done` must not
// end the session that replaced it).
// Run: node --test src/lib/__tests__/runGeneration.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { isStaleDone, noteActivated } from '../runGeneration.ts'

test('a run:done from an older generation than the one activated is stale', () => {
  const seen = new Map()
  noteActivated(seen, 'r1', 7)
  assert.equal(isStaleDone(seen, 'r1', 6), true)
})

test('a run:done of the activated generation, or newer, is applied', () => {
  const seen = new Map()
  noteActivated(seen, 'r1', 7)
  assert.equal(isStaleDone(seen, 'r1', 7), false)
  assert.equal(isStaleDone(seen, 'r1', 8), false)
})

test('a run:done with no or no numeric generation is applied as before', () => {
  const seen = new Map()
  noteActivated(seen, 'r1', 7)
  for (const g of [undefined, null, '6', 6.5, -1, Number.NaN]) {
    assert.equal(isStaleDone(seen, 'r1', g), false, String(g))
  }
})

test('a run with no activation seen applies its run:done', () => {
  const seen = new Map()
  assert.equal(isStaleDone(seen, 'r1', 1), false)
  noteActivated(seen, 'r2', 9)
  assert.equal(isStaleDone(seen, 'r1', 1), false, 'per run')
})

test('a late activation of an older generation keeps the newest', () => {
  const seen = new Map()
  noteActivated(seen, 'r1', 8)
  noteActivated(seen, 'r1', 7)
  noteActivated(seen, 'r1', 'x')
  assert.equal(seen.get('r1'), 8)
  assert.equal(isStaleDone(seen, 'r1', 7), true)
})

test('the store drops a stale run:done before touching the session', () => {
  const src = readFileSync(new URL('../../stores/liveRuns.ts', import.meta.url), 'utf8').replace(/\r\n/g, '\n')
  const at = src.indexOf('(`run:done:${runId}`, (event) => {')
  assert.ok(at > 0, 'run:done listener')
  const first = src.slice(at).split('\n')[1].trim()
  assert.equal(first, 'if (isStaleDone(activatedGenerations, runId, event.payload.generation)) return')
  assert.match(src, /async function activate\(runId: string, projectId: string, generation\?: unknown\) \{\n\s+noteActivated\(activatedGenerations, runId, generation\)/)
})

test('the main window passes run:activated generation to the store', () => {
  const src = readFileSync(new URL('../../composables/useMainWindowEvents.ts', import.meta.url), 'utf8')
  assert.ok(src.includes('live.activate(run_id, project_id, generation)'))
})
