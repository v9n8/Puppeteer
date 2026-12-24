// The remembered pane width (useListPaneWidth): a drag is limited by the pane's
// bounds and the room left, and only a commit or a reset touches storage, so a
// narrowed window never rewrites the user's width. Runs the real composable over
// a fake localStorage.
// Run: node --test src/lib/__tests__/useListPaneWidth.test.mjs
import { test, beforeEach } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

const src = new URL('../../', import.meta.url).href
register('data:text/javascript,' + encodeURIComponent(`
  export async function resolve(spec, ctx, next) {
    if (spec.startsWith('@/')) spec = ${JSON.stringify(src)} + spec.slice(2)
    if ((spec.startsWith('.') || spec.startsWith('file:')) && !/\\.([cm]?[jt]s|json)$/.test(spec)) {
      return next(spec + '.ts', ctx)
    }
    return next(spec, ctx)
  }
`))
const { useListPaneWidth } = await import('../../composables/useListPaneWidth.ts')
const { SIDE_CHAT_PANE } = await import('../runPaneWidths.ts')

const store = new Map()
let writes = 0
globalThis.localStorage = {
  getItem: (k) => (store.has(k) ? store.get(k) : null),
  setItem: (k, v) => { writes++; store.set(k, String(v)) },
  removeItem: (k) => { writes++; store.delete(k) },
}
beforeEach(() => { store.clear(); writes = 0 })

const chat = (cap) => useListPaneWidth(SIDE_CHAT_PANE.key, SIDE_CHAT_PANE.fallback, { bounds: SIDE_CHAT_PANE, cap })

test('a stored width is read inside the pane\'s bounds; nothing stored gives the fallback', () => {
  assert.equal(chat().width.value, 380)
  store.set('run.sideChat.width', '700')
  assert.equal(chat().width.value, 640)
})

test('a drag is capped by the room left and never writes storage', () => {
  store.set('run.sideChat.width', '400')
  const pane = chat(() => 500)
  pane.drag(900)
  assert.equal(pane.width.value, 500)
  pane.drag(450)
  assert.equal(pane.width.value, 450)
  assert.equal(writes, 0)
  assert.equal(store.get('run.sideChat.width'), '400')
})

test('the room cap never pushes a pane below its minimum', () => {
  const pane = chat(() => 100)
  pane.drag(900)
  assert.equal(pane.width.value, 320)
})

test('a commit stores the capped width', () => {
  const pane = chat(() => 500)
  pane.commit(900)
  assert.equal(pane.width.value, 500)
  assert.equal(store.get('run.sideChat.width'), '500')
})

test('a reset returns to the fallback and forgets the stored width', () => {
  store.set('run.sideChat.width', '600')
  const pane = chat(() => 500)
  pane.reset()
  assert.equal(pane.width.value, 380)
  assert.equal(store.has('run.sideChat.width'), false)
})

test('without options the list screens\' limits apply and nothing caps the drag', () => {
  const pane = useListPaneWidth('lib', 224)
  assert.equal(pane.width.value, 224)
  pane.drag(9999)
  assert.equal(pane.width.value, 480)
  pane.commit(100)
  assert.equal(store.get('lib.width'), '224')
})
