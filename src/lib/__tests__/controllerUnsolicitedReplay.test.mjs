// Remote controller: the Host re-sends the history of a run whose log changed on
// the computer (a CLI turn synced in, an appended reading) without the phone
// asking. On a run whose history is already complete, that replay replaces the
// transcript once: each entry shows once, and the metrics come from the new log.
// Claude and Codex runs. Hand-built fixtures only.
// Run: node --test src/lib/__tests__/controllerUnsolicitedReplay.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

const src = new URL('../../', import.meta.url).href
register('data:text/javascript,' + encodeURIComponent(`
  const stubs = { '@/i18n/core': 'export const i18n = { global: { t: (key) => key } }' }
  export async function resolve(spec, ctx, next) {
    if (stubs[spec]) return { url: 'data:text/javascript,' + encodeURIComponent(stubs[spec]), shortCircuit: true }
    if (spec.startsWith('@/')) spec = ${JSON.stringify(src)} + spec.slice(2)
    if ((spec.startsWith('.') || spec.startsWith('file:')) && !/\\.([cm]?[jt]s|vue|json)$/.test(spec)) {
      return next(spec + '.ts', ctx)
    }
    return next(spec, ctx)
  }
`))
const { createRunStore } = await import('../../controller/runStore.ts')
const { parseStreamPayload } = await import('../../controller/protocol.ts')
const { parseStreamLog } = await import('../../lib/streamEvents.ts')

const history = (run_id, events, done) => {
  const payload = parseStreamPayload({ kind: 'history', run_id, lines: events.map((e) => JSON.stringify(e)), done })
  assert.ok(payload, 'parsed history')
  return payload
}
/** The Host's replay of `log` in `parts` batches, only the last one marked `done`. */
function replay(store, runId, log, parts) {
  const size = Math.ceil(log.length / parts)
  for (let i = 0; i < parts; i++) store.apply(history(runId, log.slice(i * size, (i + 1) * size), i === parts - 1))
}

const prompt = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const text = (id, t, usage) =>
  ({ type: 'assistant', message: { id, role: 'assistant', content: [{ type: 'text', text: t }], ...(usage ? { usage } : {}) } })
const result = (input) => ({ type: 'result', subtype: 'success', usage: { input_tokens: input, output_tokens: 5 } })
const claudeInit = { type: 'system', subtype: 'init', model: 'claude-x', session_id: 's1' }
const codexInit = { type: 'system', subtype: 'init', session_id: 'th1', model: 'gpt-fixture' }

const expected = (log) => parseStreamLog(log.map((e) => JSON.stringify(e)).join('\n'))
const lastResult = (entries) => [...entries].reverse().find((e) => e.kind === 'result')
const texts = (entries) => entries.filter((e) => e.kind === 'text').map((e) => e.text)

for (const [engine, init] of [['Claude', claudeInit], ['Codex', codexInit]]) {
  test(`${engine}: an unsolicited replay of a complete run replaces its transcript once`, () => {
    const store = createRunStore()
    const usage1 = { input_tokens: 100, output_tokens: 5, cache_read_input_tokens: 400 }
    const log1 = [init, prompt('go'), text('m1', 'one', usage1), result(10)]
    replay(store, 'r1', log1, 1)
    const run = store.state.runs.r1
    assert.deepEqual(run.entries, expected(log1).entries)
    const before = run.usage

    // The CLI ran another turn on the computer; the phone did not ask.
    const usage2 = { input_tokens: 900, output_tokens: 7, cache_read_input_tokens: 2000 }
    const log2 = [...log1, prompt('again'), text('m2', 'two', usage2), result(40)]
    replay(store, 'r1', log2, 2)
    const want = expected(log2)
    assert.deepEqual(run.entries, want.entries)
    const shown = texts(run.entries)
    assert.equal(new Set(shown).size, shown.length, 'each answer shows once')
    assert.equal(shown.length, 2)
    const last = lastResult(want.entries)
    assert.deepEqual(run.usage, { totalTokens: last.total_tokens, costUsd: last.cost_usd, costEstimated: last.cost_estimated })
    assert.notDeepEqual(run.usage, before, 'the usage badge follows the new log')
    assert.equal(run.contextTokens, want.contextTokens)
    assert.equal(run.historyDone, true)

    // The same change announced again: the same transcript, nothing doubled.
    replay(store, 'r1', log2, 2)
    assert.deepEqual(run.entries, want.entries)
  })
}
