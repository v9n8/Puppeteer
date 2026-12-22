// Runtime test for a pop-out window whose view chunk fails to load: the real
// AppPopoutHost.vue in a permission pop-out (`?permissionWindow=1`), with
// PermissionWindow.vue replaced by a module that throws while it is evaluated.
// The host loads (the view is not part of it), the window shows the error card,
// and the failure is logged exactly once, by the pop-out's ErrorBoundary: not
// again by the app errorHandler nor as an unhandled rejection. Own process:
// lib/windowMode reads `location.search` once, at module load.
//
// Run: node --test src/lib/__tests__/lazyPopoutRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { installGlobals, findAll, nodeOps, textOf, body } from './codexContextRuntime/dom.mjs'

installGlobals({ search: '?permissionWindow=1' })
const { createRenderer, h } = await import('vue')
const { createPinia } = await import('pinia')
const { createMemoryHistory, createRouter } = await import('vue-router')
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle } = await import('./codexContextRuntime/desktop.mjs')
const { installTauri } = await import('./codexContextRuntime/tauri.mjs')

const REAL_VIEW = fileURLToPath(new URL('../../views/PermissionWindow.vue', import.meta.url))
const FIXTURE_VIEW = fileURLToPath(new URL('./lazyPopout/failingChunk.mjs', import.meta.url))
const { createApp } = createRenderer(nodeOps)
const T = { timeout: 120_000 }

let vite, mods
const consoleErrors = []
const realError = console.error
const rejections = []
const onRejection = (reason) => rejections.push(reason)
before(async () => {
  vite = await startVite({ [REAL_VIEW]: FIXTURE_VIEW })
  const [host, G, { i18n, setLocale }] = await Promise.all([
    vite.load('src/components/app/AppPopoutHost.vue'),
    vite.load('src/lib/globalErrors.ts'),
    vite.load('src/i18n/index.ts'),
  ])
  mods = { AppPopoutHost: host.default, G, i18n, setLocale }
  console.error = (...args) => consoleErrors.push(args)
  process.on('unhandledRejection', onRejection)
}, T)
after(async () => {
  console.error = realError
  process.off('unhandledRejection', onRejection)
  await vite?.close()
})

test('a permission pop-out whose view chunk fails shows the card and logs it once', T, async () => {
  const tauri = installTauri(() => null)
  mods.setLocale('en')
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/', name: 'home', component: { render: () => null } }] })
  router.push('/')
  await router.isReady()
  const app = createApp({ render: () => h(mods.AppPopoutHost) })
  app.config.warnHandler = () => {}
  app.use(createPinia()).use(router).use(mods.i18n)
  const target = new EventTarget()
  mods.G.installGlobalErrorLogging(app, router, 'perm-1', target)
  const root = nodeOps.createElement('div')
  app.mount(root)
  await settle(16)
  try {
    const cards = findAll(root, (n) => n.attrs?.role === 'alert')
    assert.equal(cards.length, 1)
    assert.match(textOf(cards[0]), /This part ran into an error.*fixture permission chunk failed to load.*Try again/)
    const logged = tauri.calls.filter((c) => c.cmd === 'log_ui_error').map((c) => c.args.report)
    assert.deepEqual(
      logged.map((r) => [r.source, r.boundary, r.window, r.message]),
      [['render', 'popout', 'perm-1', 'fixture permission chunk failed to load']],
    )
    assert.deepEqual(rejections, [])
  } finally {
    app.unmount()
    for (const node of [...body.children]) nodeOps.remove(node)
  }
})
