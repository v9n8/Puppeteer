// What the run log's live region says (lib/runAnnounce): one short line per
// change of the run on screen, nothing on opening or switching runs, and the
// same line at most once per 2 s.
// Run: node --test src/lib/__tests__/runAnnounce.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { runPhase, announceFor, createAnnounceGate } from '../runAnnounce.ts'

const snap = (phase, queued = 0, runId = 'r1') => ({ runId, phase, queued })

test('the phase comes from the run status and the pending permission', () => {
  assert.equal(runPhase({ runStatus: 'running', pendingTool: null }), 'running')
  assert.equal(runPhase({ runStatus: 'running', pendingTool: 'Bash' }), 'permission')
  // Claude and Codex both ask through AskUserQuestion.
  assert.equal(runPhase({ runStatus: 'running', pendingTool: 'AskUserQuestion' }), 'question')
  assert.equal(runPhase({ runStatus: 'done', pendingTool: null }), 'done')
  assert.equal(runPhase({ runStatus: 'failed', pendingTool: null }), 'failed')
  assert.equal(runPhase({ runStatus: 'cancelled', pendingTool: null }), 'cancelled')
  assert.equal(runPhase({ runStatus: 'fetched', pendingTool: null }), 'idle')
  assert.equal(runPhase({ runStatus: null, pendingTool: null }), 'idle')
})

test('opening or switching to a run says nothing', () => {
  assert.equal(announceFor(null, snap('running')), null)
  assert.equal(announceFor(snap('running'), snap('done', 0, 'r2')), null)
  assert.equal(announceFor(snap('idle', 0, null), snap('permission')), null)
})

test('each transition of the run says its line', () => {
  assert.equal(announceFor(snap('idle'), snap('running')), 'started')
  assert.equal(announceFor(snap('done'), snap('running')), 'started')
  assert.equal(announceFor(snap('running'), snap('permission')), 'permission')
  assert.equal(announceFor(snap('running'), snap('question')), 'question')
  assert.equal(announceFor(snap('running'), snap('done')), 'finished')
  assert.equal(announceFor(snap('permission'), snap('failed')), 'failed')
  assert.equal(announceFor(snap('question'), snap('cancelled')), 'stopped')
})

test('an answered permission and a steady state say nothing', () => {
  assert.equal(announceFor(snap('permission'), snap('running')), null)
  assert.equal(announceFor(snap('running'), snap('running')), null)
  assert.equal(announceFor(snap('done'), snap('done')), null)
  assert.equal(announceFor(snap('idle'), snap('done')), null)
})

test('a message joining an empty queue says queued; more in the queue say nothing', () => {
  assert.equal(announceFor(snap('running', 0), snap('running', 1)), 'queued')
  assert.equal(announceFor(snap('running', 1), snap('running', 2)), null)
  assert.equal(announceFor(snap('running', 1), snap('running', 0)), null)
})

test('the same line is dropped within 2 s; another line is not', () => {
  const pass = createAnnounceGate()
  assert.equal(pass('permission', 1000), true)
  assert.equal(pass('permission', 2999), false)
  assert.equal(pass('finished', 3000), true)
  assert.equal(pass('permission', 3000), true)
  assert.equal(pass('permission', 4999), false)
  assert.equal(pass('permission', 5000), true)
})
