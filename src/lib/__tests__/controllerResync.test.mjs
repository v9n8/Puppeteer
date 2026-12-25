// Unit tests for lib/controllerResync.ts: what the phone does after every
// accepted gate (first pairing and each reconnect, where the Host resets its
// subscriptions to the link's run) and which run a stream gap backfills.
// Run: node --test src/lib/__tests__/controllerResync.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { gapBackfillRun, planReauth } from '../controllerResync.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8').replace(/\r\n/g, '\n')
const slice = (src, from, end) => {
  const at = src.indexOf(from)
  assert.ok(at >= 0, `missing: ${from}`)
  const rest = src.slice(at)
  return rest.slice(0, rest.indexOf(end))
}

test('a scanned link with nothing on screen shows the link run', () => {
  assert.deepEqual(planReauth({ activeRunId: null, linkRunId: 'L', landOnLinkRun: true }),
    { show: 'L', reopen: null, release: null })
})

test('a stored token or the run list lets go of the link run and opens nothing', () => {
  assert.deepEqual(planReauth({ activeRunId: null, linkRunId: 'L', landOnLinkRun: false }),
    { show: null, reopen: null, release: 'L' })
})

test('the link run on screen needs nothing: the gate already replays it', () => {
  for (const landOnLinkRun of [true, false]) {
    assert.deepEqual(planReauth({ activeRunId: 'L', linkRunId: 'L', landOnLinkRun }),
      { show: null, reopen: null, release: null })
  }
})

test('another run on screen is re-opened and the link run let go', () => {
  for (const landOnLinkRun of [true, false]) {
    assert.deepEqual(planReauth({ activeRunId: 'R', linkRunId: 'L', landOnLinkRun }),
      { show: null, reopen: 'R', release: 'L' }, `landOnLinkRun=${landOnLinkRun}`)
  }
})

test('a stream gap backfills the run on screen, else the link run', () => {
  assert.equal(gapBackfillRun('R', 'L'), 'R')
  assert.equal(gapBackfillRun(null, 'L'), 'L')
})

test('the connection counts accepted gates of a phone and stream gaps', () => {
  const src = read('../../controller/connection.ts')
  assert.match(src, /authEpoch: ref<number>\(0\)/)
  assert.match(src, /streamGaps: ref<number>\(0\)/)
  const token = slice(src, 'private onSessionToken(', '\n  }\n')
  assert.match(token, /this\.state\.authEpoch\.value \+= 1/)
  const gap = slice(src, 'private requestHistoryBackfill(', '\n  }\n')
  assert.match(gap, /this\.gapBackfill\.notice\(\)/)
  assert.doesNotMatch(gap, /requestHistoryCmd\(/)
  assert.match(src, /gapBackfill = gapThrottle\(\(\) => \{ this\.state\.streamGaps\.value \+= 1 \}, GAP_BACKFILL_THROTTLE_MS\)/)
  assert.match(slice(src, '  close(): void {', '\n  }\n'), /this\.gapBackfill\.cancel\(\)/)
})

test('the app re-opens the run on screen after every gate and backfills it on a gap', () => {
  const src = read('../../controller/App.vue')
  const reauth = slice(src, 'state.authEpoch.value', '\n  },\n)')
  assert.match(reauth, /planReauth\(/)
  assert.match(reauth, /c\.openRun\(plan\.reopen\)\n\s+if \(plan\.release\) c\.closeRun\(plan\.release\)/)
  assert.match(reauth, /syncInbox\(\)/)
  assert.doesNotMatch(src, /watch\(\n {2}\(\) => auth\.value,/)
  assert.doesNotMatch(src, /status\.value === 'connected' && auth\.value === 'authenticated',\n/)
  const gaps = slice(src, 'state.streamGaps.value', '\n  },\n)')
  assert.match(gaps, /requestHistoryCmd\(gapBackfillRun\(store\.state\.activeRunId, link\.value\.run_id\)\)/)
})
