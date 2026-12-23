// Remote controller: an error output line that repeats a failed result of the
// same turn shows once, whichever of the two frames arrives first; other error
// lines and history logs fold as the desktop does.
// Run: node --test src/lib/__tests__/controllerErrorDedupe.test.mjs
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

const SDK = 'Error: Claude Code returned an error result: '
const FRAMES = '\n    at Yy.readMessages (file:///x/sdk.mjs:1:1)'
const X = 'stream disconnected before completion'

const frame = (o) => {
  const payload = parseStreamPayload(o)
  assert.ok(payload, `parsed ${o.kind}`)
  return payload
}
const stream = (event) => frame({ kind: 'stream', run_id: 'r1', event })
const output = (line) => frame({ kind: 'output', run_id: 'r1', line, is_stderr: true })
const user = { type: 'user', message: { role: 'user', content: 'go' } }
const failed = { type: 'result', subtype: 'error_during_execution', is_error: true, errors: [X] }
const kinds = (store) => store.state.runs.r1.entries.map((e) => e.kind)

test('a Codex error output before its failed result is removed when the result frame lands', () => {
  const store = createRunStore()
  store.apply(stream(user))
  store.apply(output(X))
  store.apply(stream(failed))
  assert.deepEqual(kinds(store), ['user', 'result'])
})

test('an SDK error output after its failed result is not added', () => {
  const store = createRunStore()
  store.apply(stream(user))
  store.apply(stream(failed))
  store.apply(output(`${SDK}${X}${FRAMES}`))
  assert.deepEqual(kinds(store), ['user', 'result'])
})

test('an error output with other text is kept', () => {
  const store = createRunStore()
  store.apply(stream(user))
  store.apply(stream(failed))
  store.apply(output('Claude Code process exited with code 1'))
  assert.deepEqual(kinds(store), ['user', 'result', 'error'])
})

test('a history log folds the repeated line away too', () => {
  const store = createRunStore()
  const lines = [JSON.stringify(user), `[stderr] ${X}`, JSON.stringify(failed)]
  store.apply(frame({ kind: 'history', run_id: 'r1', lines, done: true }))
  assert.deepEqual(kinds(store), ['user', 'result'])
})
