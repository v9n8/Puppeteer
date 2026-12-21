// Unit tests for the prompt time (`at` on a prompt record) and the answer's end
// mark (`_puppeteer_turn_end`, lib/turnEndMarks), read back from a run log.
// Run: node --test src/lib/__tests__/turnEndMarks.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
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
const { parseStreamLog } = await import('../streamEvents.ts')

const line = (o) => JSON.stringify(o)
const prompt = (text, extra = {}) => line({ type: 'user', message: { role: 'user', content: text }, ...extra })
const reply = (text) => line({ type: 'assistant', message: { content: [{ type: 'text', text }] } })
const result = (ms) => line({ type: 'result', subtype: 'success', result: '', duration_ms: ms, is_error: false })
const end = (at, extra = {}) => line({ type: '_puppeteer_turn_end', at, ...extra })
const parse = (...lines) => parseStreamLog(lines.join('\n')).entries

test('a prompt keeps its time and the result its finish time', () => {
  const entries = parse(prompt('hi', { at: 1000 }), reply('hello'), result(2500), end(3600))
  assert.equal(entries[0].kind, 'user')
  assert.equal(entries[0].at, 1000)
  const res = entries.at(-1)
  assert.equal(res.kind, 'result')
  assert.equal(res.turnEndAt, 3600)
  assert.equal(res.duration_ms, 2500)
  assert.equal(res.turnDurationMs, undefined, 'a live mark carries no duration of its own')
})

test('a mirrored log stamps the answer text with the transcript duration', () => {
  const entries = parse(prompt('hi', { at: 1000 }), reply('hello'), end(162_000, { duration_ms: 161_000 }))
  assert.equal(entries.length, 2, 'the mark is no entry of its own')
  assert.equal(entries[1].kind, 'text')
  assert.equal(entries[1].turnEndAt, 162_000)
  assert.equal(entries[1].turnDurationMs, 161_000)
})

test('a steer the result moved after itself is skipped', () => {
  const entries = parse(prompt('hi'), reply('hello'), prompt('use tabs', { steer: true }), result(10), end(50))
  const res = entries.find((e) => e.kind === 'result')
  assert.equal(res.turnEndAt, 50)
  assert.ok(entries.every((e) => e.kind !== 'user' || e.turnEndAt === undefined))
})

test('a mark right after a prompt stamps nothing', () => {
  const entries = parse(prompt('hi'), reply('hello'), prompt('next'), end(50))
  assert.ok(entries.every((e) => e.turnEndAt === undefined))
})

test('a mark or a prompt time that is no number is ignored', () => {
  const entries = parse(prompt('hi', { at: 'soon' }), reply('hello'), end('later', { duration_ms: 5 }))
  assert.equal(entries[0].at, undefined)
  assert.equal(entries[1].turnEndAt, undefined)
  assert.equal(entries[1].turnDurationMs, undefined)
})

test('an old log without marks has no times', () => {
  const entries = parse(prompt('hi'), reply('hello'), result(2500))
  assert.equal(entries[0].at, undefined)
  assert.ok(entries.every((e) => e.turnEndAt === undefined))
  assert.equal(entries.at(-1).duration_ms, 2500)
})

test('the stamped entry is a new object (the log memoizes on identity)', async () => {
  const { applyTurnEnd } = await import('../turnEndMarks.ts')
  const before = { kind: 'result', text: '' }
  const state = { entries: [{ kind: 'user', text: 'hi' }, before] }
  applyTurnEnd(state, { type: '_puppeteer_turn_end', at: 7 })
  assert.notEqual(state.entries[1], before)
  assert.equal(state.entries[1].turnEndAt, 7)
  assert.equal(before.turnEndAt, undefined)
})
