// Unit tests for lib/turnCut.ts (the "Stopped mid-turn" mark, V3-29).
// Run: node --test src/lib/__tests__/turnCut.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { fallbackLastTurnCut, parseTurnCut, turnCutLabel, turnCutTime, turnCutTooltip } = await import('../turnCut.ts')
const { parseStreamLogWindow } = await import('../streamEvents.ts')

const t = (key, p) => `${key.replace('streamLog.turnCut.', '')}${p ? JSON.stringify(p) : ''}`
const now = new Date(2026, 10, 16, 12, 0, 0)
const today = new Date(2026, 10, 16, 10, 52, 3).toISOString()
const earlier = new Date(2026, 10, 14, 10, 52, 3).toISOString()

test('parseTurnCut keeps a known reason and a valid time, and blanks the rest', () => {
  assert.deepEqual(parseTurnCut({ reason: 'quota', at: today }), { reason: 'quota', at: today })
  assert.deepEqual(parseTurnCut({ reason: 'weird', at: 'not a date' }), { reason: '', at: '' })
  assert.deepEqual(parseTurnCut({}), { reason: '', at: '' })
})

test('turnCutTime shows the date only when it is not today', () => {
  const other = turnCutTime(earlier, now)
  assert.match(other, /^\d{2}\/\d{2}\/\d{4} \d{2}:\d{2}$/)
})

test('turnCutTime today is a time-only label in the system locale\'s clock, as before', () => {
  const orig = Date.prototype.toLocaleTimeString
  const calls = []
  Date.prototype.toLocaleTimeString = function (...args) {
    calls.push(args)
    return 'locale-time'
  }
  try {
    assert.equal(turnCutTime(today, now), 'locale-time')
  } finally {
    Date.prototype.toLocaleTimeString = orig
  }
  assert.deepEqual(calls, [[undefined, { hour: '2-digit', minute: '2-digit' }]])
})

test('turnCutLabel words each reason, and falls back to the title alone', () => {
  for (const reason of ['user', 'quota', 'agent', 'app_closed']) {
    const label = turnCutLabel({ reason, at: today }, now, t)
    assert.ok(label.startsWith('title ' + reason + '{"time":"'), label)
  }
  assert.equal(turnCutLabel({ reason: '', at: '' }, now, t), 'title')
  assert.equal(turnCutLabel({ reason: 'user', at: '' }, now, t), 'title')
})

test('turnCutTooltip carries the full date, time and seconds', () => {
  assert.match(turnCutTooltip({ reason: 'user', at: today }, t), /^\d{2}\/\d{2}\/\d{4} \d{2}:\d{2}:\d{2}$/)
})

test('turnCutTooltip explains an app_closed time and is empty without one', () => {
  assert.ok(turnCutTooltip({ reason: 'app_closed', at: today }, t).startsWith('appClosedHint'))
  assert.ok(!turnCutTooltip({ reason: 'user', at: today }, t).startsWith('appClosedHint'))
  assert.equal(turnCutTooltip({ reason: 'user', at: '' }, t), '')
})

test('fallbackLastTurnCut marks only the last turn of a cancelled run without a mark', () => {
  const entries = [{ kind: 'user' }, { kind: 'text' }, { kind: 'user' }, { kind: 'text' }]
  const cancelled = { status: 'cancelled', end_reason: 'quota', finished_at: today }
  assert.deepEqual(fallbackLastTurnCut(entries, cancelled), { reason: 'quota', at: today })
  assert.deepEqual(fallbackLastTurnCut(entries, { status: 'cancelled', end_reason: null }), { reason: '', at: '' })
  assert.equal(fallbackLastTurnCut(entries, { status: 'done' }), null)
  assert.equal(fallbackLastTurnCut([], cancelled), null)
  assert.equal(fallbackLastTurnCut(entries, null), null)
})

test('fallbackLastTurnCut stays out when the last turn already has its mark', () => {
  const marked = [{ kind: 'user' }, { kind: 'text' }, { kind: 'turn_cut' }, { kind: 'result' }]
  assert.equal(fallbackLastTurnCut(marked, { status: 'cancelled' }), null)
  // A mark in an earlier turn does not cover the last one.
  const older = [{ kind: 'user' }, { kind: 'turn_cut' }, { kind: 'user' }, { kind: 'text' }]
  assert.notEqual(fallbackLastTurnCut(older, { status: 'cancelled' }), null)
})

test('fallbackLastTurnCut stays out when the last turn ends on a stopped result (its own grey line)', () => {
  const ede = { kind: 'result', is_error: true, text: '[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=tool_use' }
  const cancelled = { status: 'cancelled', end_reason: 'quota', finished_at: today }
  assert.equal(fallbackLastTurnCut([{ kind: 'user' }, { kind: 'text' }, ede], cancelled), null)
  // A real failure, or a stopped result of an earlier turn, leaves the fallback in place.
  const network = { kind: 'result', is_error: true, text: "API Error: Can't reach the API server (ENOTFOUND)" }
  assert.deepEqual(fallbackLastTurnCut([{ kind: 'user' }, network], cancelled), { reason: 'quota', at: today })
  assert.deepEqual(fallbackLastTurnCut([{ kind: 'user' }, ede, { kind: 'user' }, { kind: 'text' }], cancelled), { reason: 'quota', at: today })
})

test('the stream reader turns the record into a turn_cut entry, not a message', () => {
  const log = [
    JSON.stringify({ type: 'user', message: { role: 'user', content: 'go' } }),
    JSON.stringify({ type: '_puppeteer_turn_cut', reason: 'user', at: today }),
    JSON.stringify({ type: 'user', message: { role: 'user', content: 'again' } }),
  ]
  const { entries } = parseStreamLogWindow(log)
  assert.deepEqual(entries.map((e) => e.kind), ['user', 'turn_cut', 'user'])
  assert.deepEqual(entries[1], { kind: 'turn_cut', reason: 'user', at: today })
})
