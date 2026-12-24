// Runtime test for a pop-out window whose view fails to render: the real
// AppPopoutHost.vue in a file-viewer pop-out (`?fileWindow=1`), with
// FileViewerWindow.vue replaced by a fixture whose render throws. The window
// shows the error card instead of a blank page, and the error is written to the
// log with the window's label. Own process: lib/windowMode reads
// `location.search` once, at module load.
//
// Run: node --test src/lib/__tests__/errorBoundaryPopoutRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { installGlobals, findAll, nodeOps, textOf, body } from './codexContextRuntime/dom.mjs'

installGlobals({ search: '?fileWindow=1' })
const { createRenderer, h } = await import('vue')
const { createPinia } = await import('pinia')
const { createMemoryHistory, createRouter } = await import('vue-router')
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle, settleUntil } = await import('./codexContextRuntime/desktop.mjs')
const { installTauri } = await import('./codexContextRuntime/tauri.mjs')

const REAL_VIEW = fileURLToPath(new URL('../../views/FileViewerWindow.vue', import.meta.url))
const FIXTURE_VIEW = fileURLToPath(new URL('./errorBoundaryPopout/throwingWindow.mjs', import.meta.url))
const { createApp } = createRenderer(nodeOps)
// The pop-out's app-lifetime polls (open windows list) have no stop: cleared
// here after the test so the process can exit.
const intervals = []
const realSetInterval = globalThis.setInterval
globalThis.setInterval = (...args) => {
  const id = realSetInterval(...args)
  intervals.push(id)
  return id
}
const T = { timeout: 120_000 }

let vite, mods
const consoleErrors = []
const realError = console.error
before(async () => {
  vite = await startVite({ [REAL_VIEW]: FIXTURE_VIEW })
  const [host, G, { i18n, setLocale }] = await Promise.all([
    vite.load('src/components/app/AppPopoutHost.vue'),
    vite.load('src/lib/globalErrors.ts'),
    vite.load('src/i18n/index.ts'),
  ])
  mods = { AppPopoutHost: host.default, G, i18n, setLocale }
  console.error = (...args) => consoleErrors.push(args)
}, T)
after(async () => {
  console.error = realError
  await vite?.close()
})

test('a file-viewer pop-out whose view throws shows the card, and logs it', T, async () => {
  const tauri = installTauri(() => null)
  mods.setLocale('en')
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/', name: 'home', component: { render: () => null } }] })
  router.push('/')
  await router.isReady()
  const app = createApp({ render: () => h(mods.AppPopoutHost) })
  app.config.warnHandler = () => {}
  app.use(createPinia()).use(router).use(mods.i18n)
  mods.G.installGlobalErrorLogging(app, router, 'file-1a2b3c', new EventTarget())
  const root = nodeOps.createElement('div')
  app.mount(root)
  try {
    // The view is a lazy chunk from Vite: wait for it, not for a fixed number of turns.
    const findCards = () => findAll(root, (n) => n.attrs?.role === 'alert')
    const findLogged = () => tauri.calls.filter((c) => c.cmd === 'log_ui_error').map((c) => c.args.report)
    await settleUntil(
      () => findCards().length > 0 && findLogged().length > 0,
      () => `error card shown and logged (cards=${findCards().length} logs=${findLogged().length})`,
    )
    await settle(8) // a duplicate card or a second log would show up here
    const cards = findCards()
    assert.equal(cards.length, 1)
    assert.match(textOf(cards[0]), /This part ran into an error.*fixture file viewer render failed.*Try again/)
    const logged = findLogged()
    assert.equal(logged.length, 1)
    assert.deepEqual(
      [logged[0].source, logged[0].boundary, logged[0].component, logged[0].window, logged[0].message],
      ['render', 'popout', 'FileViewerWindow', 'file-1a2b3c', 'fixture file viewer render failed'],
    )
  } finally {
    app.unmount()
    for (const node of [...body.children]) nodeOps.remove(node)
    for (const id of intervals) clearInterval(id)
  }
})
