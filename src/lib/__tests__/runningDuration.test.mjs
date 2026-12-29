// Unit tests for lib/runningDuration.ts: how a running counter shows a duration,
// and when a running tool card counts its own time up.
// Run: node --test src/lib/__tests__/runningDuration.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { formatRunningDuration, subtitleShowsDuration, toolRunningSecs, toolTicks } from '../runningDuration.ts'
import { formatActivityDuration } from '../turnActivity.ts'

test('formatRunningDuration counts whole seconds, then spaced minutes, then hours', () => {
  assert.equal(formatRunningDuration(9_000), '9s')
  assert.equal(formatRunningDuration(9_900), '9s')
  assert.equal(formatRunningDuration(0), '0s')
  assert.equal(formatRunningDuration(130_000), '2m 10s')
  assert.equal(formatRunningDuration(3_599_000), '59m 59s')
  assert.equal(formatRunningDuration(3_900_000), '1h 05m')
  // A clock a little behind the backend's never reads negative.
  assert.equal(formatRunningDuration(-5_000), '0s')
})

test('from one minute on, a running label of whole seconds reads the same as the finished one', () => {
  // A foreground sub-agent that finishes at the time its row was counting.
  assert.equal(formatRunningDuration(861_145), '14m 21s')
  assert.equal(formatActivityDuration(861_145), '14m 21s')
  for (let s = 60; s < 7200; s++) {
    assert.equal(formatRunningDuration(s * 1000), formatActivityDuration(s * 1000), `${s}s`)
  }
  // Between whole seconds running floors and finished rounds: at most 1 s apart.
  assert.equal(formatRunningDuration(60_600), '1m 00s')
  assert.equal(formatActivityDuration(60_600), '1m 01s')
})

const call = (extra = {}) => ({ kind: 'tool', name: 'Bash', ...extra })

test('a live tool call with a start mark and no result counts up from its start', () => {
  const e = call({ startedAt: 1_000 })
  assert.equal(toolTicks(e, true), true)
  assert.equal(toolRunningSecs(e, true, 6_400), 5)
  assert.equal(toolRunningSecs(e, true, 1_000), 0)
  // A clock a little behind the mark never reads negative.
  assert.equal(toolRunningSecs(e, true, 500), 0)
})

test('a call that is not live or has no start mark does not tick and shows the engine progress', () => {
  // History or a dead log: the run is not live.
  const old = call({ startedAt: 1_000, elapsedSecs: 7 })
  assert.equal(toolTicks(old, false), false)
  assert.equal(toolRunningSecs(old, false, 60_000), 7)
  const noMark = call({ elapsedSecs: 7 })
  assert.equal(toolTicks(noMark, true), false)
  assert.equal(toolRunningSecs(noMark, true, 60_000), 7)
  // Neither: the card keeps its idle word.
  assert.equal(toolRunningSecs(call(), true, 60_000), undefined)
  assert.equal(toolRunningSecs(call({ elapsedSecs: 0 }), true, 60_000), undefined)
})

test('a call stops ticking once its result or end mark lands', () => {
  const done = call({ startedAt: 1_000, result: { content: 'ok', is_error: false }, elapsedSecs: 3 })
  assert.equal(toolTicks(done, true), false)
  assert.equal(toolRunningSecs(done, true, 60_000), 3)
  assert.equal(toolTicks(call({ startedAt: 1_000, endedAt: 4_000 }), true), false)
  assert.equal(toolTicks({ kind: 'text', startedAt: 1_000 }, true), false)
})

test('an Agent card subtitle leaves its duration to the ticking right-hand span', () => {
  const agent = (extra = {}) => ({ kind: 'tool', name: 'Agent', task: { toolUses: 3 }, ...extra })
  // Live and ticking: the right span carries the one live time.
  assert.equal(subtitleShowsDuration(agent({ startedAt: 1_000 }), true), false)
  // task.done but no tool_result yet: the right span still ticks, so still none.
  assert.equal(subtitleShowsDuration(agent({ startedAt: 1_000, task: { toolUses: 3, done: true, durationMs: 65_000 } }), true), false)
  // The tick stops (result, end mark, not live, no start mark): the subtitle shows it again.
  assert.equal(subtitleShowsDuration(agent({ startedAt: 1_000, result: { content: 'ok', is_error: false } }), true), true)
  assert.equal(subtitleShowsDuration(agent({ startedAt: 1_000, endedAt: 66_000 }), true), true)
  assert.equal(subtitleShowsDuration(agent({ startedAt: 1_000 }), false), true)
  assert.equal(subtitleShowsDuration(agent({ elapsedSecs: 7 }), true), true)
})

// The card's wiring can't run under node --test: pin that its subtitle asks the helper.
test('StreamToolEntry subtitle drops its duration through subtitleShowsDuration', () => {
  const src = readFileSync(new URL('../../components/sessions/StreamToolEntry.vue', import.meta.url), 'utf8')
  const body = src.match(/function taskProgressText\([\s\S]*?\n\}/)?.[0]
  assert.ok(body, 'taskProgressText not found')
  assert.match(body, /subtitleShowsDuration\(entry, !!props\.running\)/)
})
