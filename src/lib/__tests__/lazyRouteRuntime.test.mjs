// Runtime test for lazily loaded routes inside the main window's outlet: the
// same nesting App.vue has (RouterView slot > ErrorBoundary > KeepAlive >
// keyed component), with the real ErrorBoundary.vue and routes whose
// component is `() => import(...)`. vue-router swaps the loader for the loaded
// component, so KeepAlive matches it by name and a cached screen keeps its state.
//
// Run: node --test src/lib/__tests__/lazyRouteRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals, dispatch, findAll, nodeOps, textOf } from './codexContextRuntime/dom.mjs'

installGlobals()
const { createRenderer, defineComponent, h, KeepAlive, nextTick, ref } = await import('vue')
const { createMemoryHistory, createRouter, RouterView } = await import('vue-router')
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle } = await import('./codexContextRuntime/desktop.mjs')
const { installTauri } = await import('./codexContextRuntime/tauri.mjs')

const { createApp } = createRenderer(nodeOps)
const T = { timeout: 120_000 }

let vite, ErrorBoundary, i18n, setLocale
before(async () => {
  vite = await startVite()
  ErrorBoundary = (await vite.load('src/components/ErrorBoundary.vue')).default
  ;({ i18n, setLocale } = await vite.load('src/i18n/index.ts'))
}, T)
after(async () => {
  await vite?.close()
})

test('a lazily loaded route named in KeepAlive include keeps its state across A→B→A', T, async () => {
  installTauri(() => null)
  setLocale('en')
  const setups = { Cached: 0, Plain: 0 }
  const loads = { Cached: 0, Plain: 0 }
  const view = (name) => defineComponent({
    name,
    setup() {
      setups[name]++
      const n = ref(0)
      return () => h('button', { onClick: () => n.value++ }, `${name} ${n.value}`)
    },
  })
  // A chunk: an ES module whose default export is the view, resolved later.
  const chunk = (name) => () => {
    loads[name]++
    return new Promise((resolve) => setTimeout(() => resolve({ default: view(name) }), 0))
  }
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/a', name: 'a', component: chunk('Cached') },
      { path: '/b', name: 'b', component: chunk('Plain') },
    ],
  })
  const Outlet = defineComponent({
    setup() {
      return () => h(RouterView, null, {
        default: ({ Component, route }) => h(ErrorBoundary, { name: 'main', resetKey: route.fullPath }, () =>
          h(KeepAlive, { include: ['Cached'], max: 8 }, [Component ? h(Component, { key: String(route.name) }) : null])),
      })
    },
  })
  const app = createApp({ render: () => h(Outlet) })
  app.config.warnHandler = () => {}
  app.use(router).use(i18n)
  await router.push('/a')
  const root = nodeOps.createElement('div')
  app.mount(root)
  await settle()
  const button = (label) => findAll(root, (n) => n.tagName === 'BUTTON' && textOf(n) === label)[0]
  dispatch(button('Cached 0'), 'click')
  await nextTick()
  assert.equal(textOf(root), 'Cached 1')
  for (const path of ['/b', '/a', '/b', '/a']) {
    await router.push(path)
    await settle()
  }
  assert.equal(textOf(root), 'Cached 1', 'cached state kept')
  assert.deepEqual(setups, { Cached: 1, Plain: 2 })
  assert.deepEqual(loads, { Cached: 1, Plain: 1 }, 'each chunk is loaded once')
  assert.equal(findAll(root, (n) => n.attrs?.role === 'alert').length, 0)
  app.unmount()
})
