// Unit tests for lib/controllerResync.ts: what the phone does after every
// accepted gate (first pairing and each reconnect, where the Host resets its
// subscriptions to the link's run), what the gate frame asks for, and which run
// a stream gap backfills.
// Run: node --test src/lib/__tests__/controllerResync.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { gapBackfillRun, gateAction, planReauth } from '../controllerResync.ts'
import { gateFrameCmd } from '../../controller/gateFrame.ts'
import { CLIENT_FEATURES } from '../../controller/protocol.ts'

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

test('a list gate replayed nothing: the link run, on screen by now, is opened', () => {
  // Tapped during the re-dial: its open_run went nowhere (the connection was not active).
  assert.deepEqual(planReauth({ activeRunId: 'L', linkRunId: 'L', landOnLinkRun: false, gate: 'list' }),
    { show: null, reopen: 'L', release: null })
  assert.deepEqual(planReauth({ activeRunId: null, linkRunId: 'L', landOnLinkRun: true, gate: 'list' }),
    { show: 'L', reopen: 'L', release: null })
  assert.deepEqual(planReauth({ activeRunId: 'L', linkRunId: 'L', landOnLinkRun: false, gate: 'history' }),
    { show: null, reopen: null, release: null })
  assert.deepEqual(planReauth({ activeRunId: null, linkRunId: 'L', landOnLinkRun: false, gate: 'list' }),
    { show: null, reopen: null, release: 'L' })
})

const GATES = [
  [{ activeRunId: 'L', linkRunId: 'L', landOnLinkRun: false }, 'history'],
  [{ activeRunId: 'L', linkRunId: 'L', landOnLinkRun: true }, 'history'],
  [{ activeRunId: null, linkRunId: 'L', landOnLinkRun: true }, 'history'],
  [{ activeRunId: 'R', linkRunId: 'L', landOnLinkRun: false }, 'list'],
  [{ activeRunId: 'R', linkRunId: 'L', landOnLinkRun: true }, 'list'],
  [{ activeRunId: null, linkRunId: 'L', landOnLinkRun: false }, 'list'],
]

test('the gate replays the link run only when it will be on screen', () => {
  for (const [input, action] of GATES) assert.equal(gateAction(input), action, JSON.stringify(input))
})

test('the gate replays exactly the link run that planReauth keeps or shows', () => {
  for (const [input] of GATES) {
    const plan = planReauth(input)
    const onScreen = plan.show === input.linkRunId || input.activeRunId === input.linkRunId
    assert.equal(gateAction(input) === 'history', onScreen, JSON.stringify(input))
  }
})

test('every gate frame carries the auth mode and the client features', () => {
  assert.deepEqual(gateFrameCmd('list', 'L', 'session'),
    { kind: 'cmd', action: 'list_runs', auth_mode: 'session', client_features: CLIENT_FEATURES })
  assert.deepEqual(gateFrameCmd('history', 'L', 'otp'),
    { kind: 'cmd', action: 'request_history', run_id: 'L', auth_mode: 'otp', client_features: CLIENT_FEATURES })
})

test('the connection asks the app what the gate replays and arms the silent-host watchdog', () => {
  const src = read('../../controller/connection.ts')
  const gate = slice(src, 'private sendGateFrame(', '\n  }\n')
  assert.match(gate, /this\.sentGate = this\.gatePlan\?\.\(\) \?\? 'history'/)
  assert.match(gate, /gateFrameCmd\(this\.sentGate, this\.link\.run_id, this\.authMode\)/)
  assert.match(gate, /if \(sent\) this\.awaitingHostSince = Date\.now\(\)/)
  const app = slice(read('../../controller/App.vue'), 'function startConnection(', '\n}\n')
  const wired = app.indexOf('c.gatePlan = () => gateAction(')
  assert.ok(wired >= 0 && wired < app.indexOf('\n  void c.connect()'), 'gatePlan is set before connect')
  const reauth = slice(read('../../controller/App.vue'), 'state.authEpoch.value', '\n  },\n)')
  assert.match(reauth, /planReauth\(\{[^}]*gate: c\.sentGate \}\)/)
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
