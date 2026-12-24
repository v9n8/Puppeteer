// Remote controller: a reopened run takes its `/` list from the last list event
// in its replayed history (either engine), unless a live event set one during
// the load; a log without a list event keeps the run's list.
// Run: node --test src/lib/__tests__/controllerHistorySlash.test.mjs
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

const frame = (o) => {
  const payload = parseStreamPayload(o)
  assert.ok(payload, `parsed ${o.kind}`)
  return payload
}
const history = (run_id, events, done = true) =>
  frame({ kind: 'history', run_id, lines: events.map((e) => JSON.stringify(e)), done })
const stream = (run_id, event) => frame({ kind: 'stream', run_id, event })

const init = (...names) => ({ type: 'system', subtype: 'init', model: 'claude-x', slash_commands: names })
const reply = { type: 'assistant', message: { content: [{ type: 'text', text: 'ok' }] } }
const result = { type: 'result', subtype: 'success', usage: { input_tokens: 10, output_tokens: 5 } }
const names = (store) => store.state.runs.r1.slashCommands?.map((c) => c.name)

test('a Claude history sets the run\'s list from its init', () => {
  const store = createRunStore()
  store.apply(history('r1', [init('compact', 'g-dev'), reply, result]))
  assert.deepEqual(store.state.runs.r1.slashCommands, [{ name: 'compact', description: null }, { name: 'g-dev', description: null }])
  // Nothing else moves: the model and usage come from the log as before.
  assert.equal(store.state.runs.r1.model, 'claude-x')
  assert.equal(store.state.runs.r1.usage.totalTokens, 15)
})

test('a Codex history sets the list from its last refresh, with descriptions', () => {
  const store = createRunStore()
  const codexInit = { type: 'system', subtype: 'init', slash_commands: ['compact'], slash_command_meta: [{ name: 'compact', source: 'builtin' }] }
  const refresh = { type: 'system', subtype: 'slash_commands', slash_commands: ['compact', 'fix'],
    slash_command_meta: [{ name: 'compact', source: 'builtin' }, { name: 'fix', source: 'prompt', description: 'Fix a bug' }] }
  store.apply(history('r1', [codexInit, reply], false))
  store.apply(history('r1', [refresh, result], true))
  assert.deepEqual(store.state.runs.r1.slashCommands, [{ name: 'compact', description: null }, { name: 'fix', description: 'Fix a bug' }])
})

test('a list set live during the load is newer than the log', () => {
  const store = createRunStore()
  store.apply(history('r1', [init('old')], false))
  store.apply(stream('r1', init('live')))
  store.apply(history('r1', [reply], true))
  assert.deepEqual(names(store), ['live'])
})

test('a new history stream forgets a list set live before it', () => {
  const store = createRunStore()
  store.apply(history('r1', [init('a')]))
  store.apply(stream('r1', init('b')))
  // Reconnect: the log now holds both and a newer init.
  store.apply(history('r1', [init('a'), init('b'), init('c')]))
  assert.deepEqual(names(store), ['c'])
})

test('a run seen only live takes the log\'s newer list when it is opened', () => {
  // Started from the phone: live frames arrive with no history load. Reopened
  // after the desktop moved the run to Codex, the log's last list wins.
  const store = createRunStore()
  store.apply(stream('r1', init('compact', 'g-dev')))
  const refresh = { type: 'system', subtype: 'slash_commands', slash_commands: ['compact', 'fix'],
    slash_command_meta: [{ name: 'compact', source: 'builtin' }, { name: 'fix', source: 'prompt', description: 'Fix' }] }
  store.apply(history('r1', [init('compact', 'g-dev'), refresh]))
  assert.deepEqual(names(store), ['compact', 'fix'])
})

test('a history without a list event keeps the run\'s list, or none', () => {
  const store = createRunStore()
  store.apply(stream('r1', init('a')))
  store.apply(history('r1', [init('a')]))
  store.apply(history('r1', [reply, result]))
  assert.deepEqual(names(store), ['a'])
  const fresh = createRunStore()
  fresh.apply(history('r1', [reply, result]))
  assert.equal(fresh.state.runs.r1.slashCommands, undefined)
})
