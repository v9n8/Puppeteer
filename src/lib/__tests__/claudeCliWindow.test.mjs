// A Claude session synced from the CLI: its log is the mirrored transcript. Syncs before
// FU-55 appended a line with a window probed in a CLI unlike the session's (RT-76), which
// could read 1M for a session the CLI ran at 400k. Desktop and Remote Control no longer take
// that line as a window: the limit stays the unmeasured estimate, the tokens are unchanged.
// The fixture is the exact line those syncs wrote (the probe was removed in FU-56).
// Run: node --test src/lib/__tests__/claudeCliWindow.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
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
const { claudeSourceLabel, isMeasuredLimit, resolveClaudeLimit } = await import('../claudeContext.ts')
const { parseStreamLog } = await import('../streamEvents.ts')
const { createRunStore } = await import('../../controller/runStore.ts')
const { parseStreamPayload } = await import('../../controller/protocol.ts')

const LINE = readFileSync(new URL('./fixtures/claude-cli-window-line.jsonl', import.meta.url), 'utf8').trim()
const OPUS = 'claude-opus-5-5'
const SONNET = 'claude-sonnet-5-5'
const t = (key) => `<${key}>`

// What the mirror writes: the transcript's message as is, so no `parent_tool_use_id` key, and no init.
const user = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const reply = (id, model, input) => ({
  type: 'assistant',
  message: {
    id, model, role: 'assistant', content: [{ type: 'text', text: 'ok' }],
    usage: { input_tokens: input, output_tokens: 10, cache_read_input_tokens: 1000 },
  },
})
const mirror = (newest = OPUS) => [user('hi'), reply('m1', SONNET, 500), user('more'), reply('m2', newest, 2000)]
const ndjson = (events) => events.map((e) => JSON.stringify(e)).join('\n')

function desktop(raw) {
  const state = parseStreamLog(raw)
  return { state, limit: resolveClaudeLimit(state.codexContext.claude, { model: 'claude', reported: null }) }
}

const frame = (o) => {
  const payload = parseStreamPayload(o)
  assert.ok(payload, `parsed ${o.kind}`)
  return payload
}
function controller(lines) {
  const store = createRunStore()
  store.apply(frame({ kind: 'run_list', runs: [{
    id: 'c1', project_id: 'p1', project_name: 'Fixture', type: 'session', status: 'completed', engine: 'claude',
    created_at: '2026-01-01T00:00:00Z',
  }] }))
  store.apply(frame({ kind: 'run_meta', run_id: 'c1', engine: 'claude', model: 'opus', permission_mode: '' }))
  store.apply(frame({ kind: 'history', run_id: 'c1', lines, done: true }))
  const run = store.state.runs.c1
  return { run, limit: store.claudeLimitFor('c1', run.model) }
}

test('the fixture is one context_usage line with a null token count and no categories', () => {
  const record = JSON.parse(LINE)
  assert.deepEqual(Object.keys(record), ['type', 'engine', 'model', 'maxTokens', 'totalTokens', 'source'])
  assert.equal(record.totalTokens, null)
  assert.equal(LINE.includes('\n'), false)
})

test('desktop: an old probe line leaves the limit unmeasured, nothing else changes', () => {
  const raw = ndjson(mirror())
  const before = desktop(raw)
  assert.deepEqual(before.limit, { limit: 400000, source: 'estimate' })
  assert.equal(isMeasuredLimit(before.limit), false)

  for (const line of [LINE, LINE.replace('"maxTokens":400000', '"maxTokens":1000000')]) {
    const after = desktop(`${raw}\n${line}\n`)
    assert.deepEqual(after.limit, before.limit)
    assert.equal(claudeSourceLabel(after.limit, t), '<run.infoBar.context.unmeasured>')
    assert.equal(after.state.contextTokens, 2000 + 10 + 1000)
    assert.deepEqual(after.state.entries, before.state.entries)
  }
})

test('Controller: an old probe line leaves the limit unmeasured', () => {
  const mirrored = mirror().map((e) => JSON.stringify(e))
  const before = controller(mirrored)
  assert.equal(before.limit.source, 'estimate')
  const after = controller([...mirrored, LINE.replace('"maxTokens":400000', '"maxTokens":1000000')])
  assert.deepEqual(after.limit, before.limit)
  assert.equal(after.run.contextTokens, 2000 + 10 + 1000)
})

test('a live record without the probe source still measures the window', () => {
  const live = LINE.replace(',"source":"cli-probe"', '')
  assert.notEqual(live, LINE)
  const raw = ndjson(mirror())
  assert.deepEqual(desktop(`${raw}\n${live}\n`).limit, { limit: 400000, source: 'session' })
  assert.deepEqual(controller([...mirror().map((e) => JSON.stringify(e)), live]).limit, { limit: 400000, source: 'session' })
})
