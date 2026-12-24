// A Claude session synced from the CLI: its log is the mirrored transcript, then the line
// the sync appends with the window the CLI reports (`src-tauri/src/commands/claude_window_reading.rs`).
// Desktop and Remote Control fold it as the window the engine reported, with no new code.
// The fixture is the exact line the Rust test asserts `window_line` writes.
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
const { claudeSourceLabel, resolveClaudeLimit } = await import('../claudeContext.ts')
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

test('desktop: the appended line turns the estimate into the measured window, nothing else changes', () => {
  const raw = ndjson(mirror())
  const before = desktop(raw)
  assert.deepEqual(before.limit, { limit: 400000, source: 'estimate' })
  assert.notEqual(claudeSourceLabel(before.limit, t), '')

  const after = desktop(`${raw}\n${LINE}\n`)
  assert.deepEqual(after.limit, { limit: 400000, source: 'session' })
  assert.equal(claudeSourceLabel(after.limit, t), '')
  // The record's null totalTokens and missing categories leave the occupancy to the newest reply.
  assert.equal(after.state.contextTokens, 2000 + 10 + 1000)
  assert.equal(after.state.contextTokens, before.state.contextTokens)
  assert.deepEqual(after.state.entries, before.state.entries)
})

test('Controller: the history line gives the same measured window', () => {
  const before = controller(mirror().map((e) => JSON.stringify(e)))
  assert.equal(before.limit.source, 'estimate')
  const after = controller([...mirror().map((e) => JSON.stringify(e)), LINE])
  assert.deepEqual(after.limit, { limit: 400000, source: 'session' })
  assert.equal(after.run.contextTokens, 2000 + 10 + 1000)
})

test('a newer line for the same model replaces the window, both ways', () => {
  // The line a refresh appends when the CLI now reports another window (the Rust test ties it).
  const NEWER = LINE.replace('"maxTokens":400000', '"maxTokens":1000000')
  assert.notEqual(NEWER, LINE)
  const raw = ndjson(mirror())
  const mirrored = mirror().map((e) => JSON.stringify(e))
  for (const [first, last, limit] of [[LINE, NEWER, 1000000], [NEWER, LINE, 400000]]) {
    const onDesktop = desktop(`${raw}\n${first}\n${last}\n`).limit
    assert.deepEqual(onDesktop, { limit, source: 'session' })
    assert.equal(claudeSourceLabel(onDesktop, t), '')
    assert.deepEqual(controller([...mirrored, first, last]).limit, { limit, source: 'session' })
  }
})

test('a line for another model than the newest reply stays an estimate', () => {
  const lines = [...mirror(SONNET).map((e) => JSON.stringify(e)), LINE]
  assert.equal(desktop(lines.join('\n')).limit.source, 'estimate')
  assert.equal(controller(lines).limit.source, 'estimate')
})
