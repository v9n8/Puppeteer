// Mounts the desktop session info bar the way RunView does: a host component
// calls the real `createRunSession()` (core, log, composer, Codex context
// composition, real Pinia stores) and renders the real `RunStatusBar.vue`, which
// renders `SessionContextChip.vue` and its real `DropdownMenu`. Only the router
// (memory history, one route) and the Tauri bridge below it are fixtures.
import assert from 'node:assert/strict'
import { createRenderer, defineComponent, h, nextTick } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { body, dispatch, findAll, flushFrames, nodeOps, textOf } from './dom.mjs'
import { installTauri } from './tauri.mjs'
import { PROJECT } from './events.mjs'

const { createApp } = createRenderer(nodeOps)

/** Let promises, timers, animation frames and Vue updates run until things settle. */
export async function settle(rounds = 8) {
  for (let i = 0; i < rounds; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0))
    flushFrames()
    await nextTick()
  }
}

/** Settle until `pred()` holds; fail with `what` (a string, or a function for a message built
 *  at failure time) once `ms` of wall time pass. Lazy chunks served by Vite take as long as the
 *  machine is busy, so a fixed number of rounds is not enough. */
export async function settleUntil(pred, what, ms = 30_000) {
  const end = Date.now() + ms
  while (!pred() && Date.now() < end) await settle(2)
  assert.ok(pred(), typeof what === 'function' ? what() : what)
}

export async function loadDesktop(vite) {
  const [{ createRunSession }, bar, { i18n, setLocale }, { useLiveRunsStore }, { useAppSettingsStore }, { selectionSurfaces }] = await Promise.all([
    vite.load('src/components/sessions/useRunSession.ts'),
    vite.load('src/components/sessions/RunStatusBar.vue'),
    vite.load('src/i18n/index.ts'),
    vite.load('src/stores/liveRuns.ts'),
    vite.load('src/stores/appSettings.ts'),
    vite.load('src/composables/useSelectionSurface.ts'),
  ])
  return { createRunSession, RunStatusBar: bar.default, i18n, setLocale, useLiveRunsStore, useAppSettingsStore, selectionSurfaces }
}

/**
 * @param {object} mods loadDesktop() result
 * @param {{ handle: Function }} backend fixture backend
 */
export async function mountDesktop(mods, { backend, runId, locale = 'en' }) {
  const tauri = installTauri(backend.handle)
  mods.setLocale(locale)
  let session = null
  const errors = []
  const Host = defineComponent({
    setup() {
      session = mods.createRunSession()
      return () => h(mods.RunStatusBar)
    },
  })
  const router = createRouter({
    history: createMemoryHistory(),
    // The app's two run routes (src/router/index.ts), both on the fixture host.
    routes: [
      { path: '/projects/:projectId', name: 'project-run', component: Host },
      { path: '/projects/:projectId/run/:runId', name: 'project-run-detail', component: Host },
    ],
  })
  router.push(`/projects/${PROJECT}/run/${runId}`)
  await router.isReady()
  const pinia = createPinia()
  const app = createApp(Host)
  app.config.errorHandler = (err, _vm, info) => errors.push({ err, info })
  app.config.warnHandler = () => {}
  app.use(pinia).use(router).use(mods.i18n)
  const root = nodeOps.createElement('div')
  app.mount(root)
  await settle(12)

  const live = mods.useLiveRunsStore(pinia)
  const appSettings = mods.useAppSettingsStore(pinia)
  const chip = () => findAll(root, (n) => n.attrs?.['aria-haspopup'] === 'menu')[0] ?? null
  const menu = () => findAll(body, (n) => n.attrs?.role === 'menu')[0] ?? null
  return {
    root, tauri, errors, live, appSettings, router,
    get session() { return session },
    chip,
    menu,
    /** The turn action "Edit and resend" as the log offers it (null when not available). */
    editResend: () => mods.selectionSurfaces.at(-1)?.editResend?.() ?? null,
    chipText: () => (chip() ? textOf(chip()) : null),
    /** The bar's fill: the first span with a width style inside the chip. */
    chipFill: () => (chip() ? findAll(chip(), (n) => !!n.style?.width)[0] ?? null : null),
    async openMenu() {
      if (!menu()) dispatch(chip(), 'click')
      await settle()
      return menu()
    },
    menuText: () => (menu() ? textOf(menu()) : null),
    compactItem: () => (menu() ? findAll(menu(), (n) => n.attrs?.role === 'menuitem')[0] ?? null : null),
    /** Deliver one backend event the way Tauri does, to every listener of `run:event:<id>`. */
    emitRunEvent(id, payload) {
      return tauri.emit(`run:event:${id}`, payload)
    },
    async unmount() {
      app.unmount()
      for (const node of [...body.children]) nodeOps.remove(node)
      await settle(2)
    },
  }
}
