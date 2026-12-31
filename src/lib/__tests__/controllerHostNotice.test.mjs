// Remote controller: the Host's raw "command rejected: <reason>" notice (a refused
// command the phone sent without an ack, such as history) shows a sentence when the
// reason has one, and a permission answer the Host could not deliver keeps its prompt
// and shows a translated notice.
// Run: node --test src/lib/__tests__/controllerHostNotice.test.mjs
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
const { createRunStore } = await import('../../controller/runStore.ts')
const { parseStreamPayload } = await import('../../controller/protocol.ts')

const frame = (o) => {
  const payload = parseStreamPayload(o)
  assert.ok(payload, `parsed ${o.kind}`)
  return payload
}
const notice = (text) => frame({ kind: 'notice', run_id: 'r1', text })
const prompt = frame({ kind: 'permission_request', run_id: 'r1', request_id: 'rq-1', tool: 'Bash', input: { command: 'ls' } })
const resolved = (reason) =>
  frame({ kind: 'permission_resolved', run_id: 'r1', request_id: 'rq-1', accepted: false, reason })
const locale = (lang) =>
  JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/controller.json`, import.meta.url), 'utf8'))

test('a refusal notice with its own text shows the sentence, not the code', () => {
  const store = createRunStore()
  store.apply(notice('command rejected: not_found'))
  assert.equal(store.state.notice, 'controller.app.reject.notFound')
  store.apply(notice('command rejected: wrong_run'))
  assert.equal(store.state.notice, 'controller.app.reject.wrongRun')
})

test('a refusal notice without a text of its own, or any other notice, stays as sent', () => {
  const store = createRunStore()
  store.apply(notice('command rejected: action_not_allowed'))
  assert.equal(store.state.notice, 'command rejected: action_not_allowed')
  store.apply(notice('command rejected: too_large'))
  assert.equal(store.state.notice, 'command rejected: too_large', 'a paste is not an image')
})

test('an "already handled" notice still clears the stale prompt', () => {
  const store = createRunStore()
  store.apply(prompt)
  assert.ok(store.pendingFor('r1'))
  store.apply(notice('Permission rq-1 already handled'))
  assert.equal(store.state.notice, 'Permission rq-1 already handled')
  assert.equal(store.pendingFor('r1'), null)
})

test('an answer the Host could not deliver keeps the prompt and says so in the phone language', () => {
  const store = createRunStore()
  store.apply(prompt)
  store.apply(resolved('delivery_failed'))
  assert.equal(store.state.notice, 'controller.inbox.deliveryFailed')
  assert.equal(store.pendingFor('r1')?.request_id, 'rq-1', 'kept so the user can answer again')
  for (const lang of ['en', 'vi']) {
    const text = locale(lang).inbox.deliveryFailed
    assert.equal(typeof text, 'string', lang)
    assert.ok(text.trim().length > 0, lang)
  }
  assert.doesNotMatch(readFileSync(new URL('../../controller/runStore.ts', import.meta.url), 'utf8'), /Host chưa nhận/)
})

test('another refused answer leaves the notice alone', () => {
  const store = createRunStore()
  store.apply(prompt)
  store.apply(resolved('some_future_code'))
  assert.equal(store.state.notice, null)
  assert.equal(store.pendingFor('r1')?.request_id, 'rq-1')
})
