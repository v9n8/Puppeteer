// Runtime tests for components/ErrorBoundary.vue and lib/globalErrors.ts: the
// real SFC (compiled by Vite, mounted by Vue's custom renderer on the in-memory
// element tree of ./codexContextRuntime/) with throwing fixture children. Only
// the Tauri bridge (it records `log_ui_error` calls), the router (memory
// history) and the element tree are fixtures.
//
// Run: node --test src/lib/__tests__/errorBoundaryRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals, dispatch, findAll, nodeOps, textOf } from './codexContextRuntime/dom.mjs'

installGlobals()
const { createRenderer, defineComponent, h, KeepAlive, nextTick, onMounted, ref, watch } = await import('vue')
const { createMemoryHistory, createRouter } = await import('vue-router')
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle } = await import('./codexContextRuntime/desktop.mjs')
const { installTauri } = await import('./codexContextRuntime/tauri.mjs')

const { createApp } = createRenderer(nodeOps)
const T = { timeout: 120_000 }
const TITLE = { en: 'This part ran into an error', vi: 'Phần này gặp lỗi' }
const RETRY = { en: 'Try again', vi: 'Thử lại' }
const FATAL = /^(render function|setup function|runtime-[01])$/

let vite, ErrorBoundary, G, i18n, setLocale
const consoleErrors = []
const realError = console.error
before(async () => {
  vite = await startVite()
  ErrorBoundary = (await vite.load('src/components/ErrorBoundary.vue')).default
  G = await vite.load('src/lib/globalErrors.ts')
  ;({ i18n, setLocale } = await vite.load('src/i18n/index.ts'))
  // reportUiError mirrors every error to the console; keep the test output clean.
  console.error = (...args) => consoleErrors.push(args)
}, T)
after(async () => {
  console.error = realError
  await vite?.close()
})

/** Mount `render` with the app's global error logging, as main.ts does. */
async function mount(render, { locale = 'en', routes = [] } = {}) {
  const tauri = installTauri(() => null)
  setLocale(locale)
  const target = new EventTarget()
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [{ path: '/', name: 'home', component: { render: () => null } }, ...routes],
  })
  router.push('/?q=secret#h')
  await router.isReady()
  const app = createApp({ render })
  app.config.warnHandler = () => {}
  app.use(router).use(i18n)
  G.installGlobalErrorLogging(app, router, 'main', target)
  const root = nodeOps.createElement('div')
  app.mount(root)
  await settle()
  return {
    root, router, target,
    logged: () => tauri.calls.filter((c) => c.cmd === 'log_ui_error').map((c) => c.args.report),
    others: () => tauri.calls.filter((c) => c.cmd !== 'log_ui_error'),
    cards: (node = root) => findAll(node, (n) => n.attrs?.role === 'alert'),
    button: (label, node = root) => findAll(node, (n) => n.tagName === 'BUTTON' && textOf(n) === label)[0],
    unmount: () => app.unmount(),
  }
}

const Bomb = (name, shouldThrow, where = 'render') => defineComponent({
  name,
  setup() {
    if (where === 'setup' && shouldThrow()) throw new Error(`${name} setup failed`)
    return () => {
      if (where === 'render' && shouldThrow()) throw new Error(`${name} render failed`)
      return h('p', `${name} ok`)
    }
  },
})

test('(a) a render or setup error shows the card in that boundary only; the rest stays clickable', T, async () => {
  for (const where of ['render', 'setup']) {
    let clicks = 0
    const Sibling = defineComponent({ setup: () => () => h('button', { onClick: () => clicks++ }, 'sidebar') })
    const m = await mount(() => h('div', [
      h(Sibling),
      h('section', { id: 'pane' }, [h(ErrorBoundary, { name: 'log' }, () => h(Bomb('Entry', () => true, where)))]),
      h('section', { id: 'other' }, [h(ErrorBoundary, { name: 'other' }, () => h(Bomb('Fine', () => false)))]),
    ]))
    const [pane, other] = ['pane', 'other'].map((id) => findAll(m.root, (n) => n.attrs?.id === id)[0])
    assert.equal(m.cards(pane).length, 1, where)
    assert.match(textOf(pane), new RegExp(`${TITLE.en}.*The rest of the app still works.*Entry ${where} failed.*${RETRY.en}`))
    assert.equal(m.cards(other).length, 0)
    assert.equal(textOf(other), 'Fine ok')
    dispatch(m.button('sidebar'), 'click')
    assert.equal(clicks, 1)
    const logged = m.logged()
    assert.equal(logged.length, 1, where)
    assert.equal(logged[0].source, 'render')
    assert.equal(logged[0].boundary, 'log')
    assert.equal(logged[0].component, 'Entry')
    assert.match(logged[0].info, FATAL)
    assert.equal(logged[0].route, 'home', 'route name, never the query')
    assert.equal(logged[0].window, 'main')
    m.unmount()
  }
})

test('(b) Try again mounts the content afresh', T, async () => {
  let setups = 0
  const Flaky = defineComponent({
    name: 'FlakyView',
    setup() {
      setups++
      if (setups === 1) throw new Error('first setup failed')
      return () => h('p', 'flaky ok')
    },
  })
  const m = await mount(() => h(ErrorBoundary, null, () => h(Flaky)))
  assert.equal(m.cards().length, 1)
  dispatch(m.button(RETRY.en), 'click')
  await settle()
  assert.equal(m.cards().length, 0)
  assert.equal(textOf(m.root), 'flaky ok')
  assert.equal(setups, 2)
  m.unmount()
})

test('(c) a new resetKey clears the card and renders the new content', T, async () => {
  const key = ref('run-1')
  const m = await mount(() => h(ErrorBoundary, { resetKey: key.value }, () => h(Bomb(`View-${key.value}`, () => key.value === 'run-1'))))
  assert.equal(m.cards().length, 1)
  key.value = 'run-2'
  await settle()
  assert.equal(m.cards().length, 0)
  assert.equal(textOf(m.root), 'View-run-2 ok')
  m.unmount()
})

test('(d) handler, watcher and mounted-hook errors show no card; each is logged as source vue', T, async () => {
  const trigger = ref(0)
  const Child = defineComponent({
    name: 'EmitButton',
    emits: ['go'],
    setup: (_p, { emit }) => () => h('button', { onClick: () => emit('go') }, 'go'),
  })
  const Pane = defineComponent({
    name: 'HookPane',
    setup() {
      watch(trigger, () => { throw new Error('watcher failed') })
      onMounted(() => { throw new Error('mounted failed') })
      return () => h(Child, { onGo: () => { throw new Error('handler failed') } })
    },
  })
  const m = await mount(() => h(ErrorBoundary, { name: 'log' }, () => h(Pane)))
  dispatch(m.button('go'), 'click')
  trigger.value++
  await settle()
  assert.equal(m.cards().length, 0)
  assert.ok(m.button('go'), 'the pane is still there')
  const logged = m.logged()
  assert.deepEqual(logged.map((r) => r.message).sort(), ['handler failed', 'mounted failed', 'watcher failed'])
  for (const r of logged) {
    assert.equal(r.source, 'vue')
    assert.equal(r.boundary, null)
    assert.equal(r.route, 'home')
    assert.equal(r.window, 'main')
    assert.ok(r.info && !FATAL.test(r.info), r.info)
  }
  assert.equal(logged.find((r) => r.message === 'handler failed').component, 'EmitButton', 'the emitting component')
  m.unmount()
})

test('(e) unhandled rejections, window errors and router errors are logged, never thrown', T, async () => {
  const m = await mount(() => h('p', 'app'), {
    routes: [{ path: '/lazy', name: 'lazy', component: () => Promise.reject(new Error('chunk failed')) }],
  })
  m.target.dispatchEvent(Object.assign(new Event('unhandledrejection'), { reason: new Error('nobody awaited') }))
  m.target.dispatchEvent(Object.assign(new Event('error'), { error: new Error('timer threw') }))
  m.target.dispatchEvent(Object.assign(new Event('error'), { error: null, message: 'Script error.' }))
  await m.router.push('/lazy').catch(() => {})
  await settle()
  const bySource = Object.fromEntries(m.logged().map((r) => [`${r.source}:${r.message}`, r]))
  assert.deepEqual(Object.keys(bySource).sort(), [
    'rejection:nobody awaited', 'router:chunk failed', 'window:Script error.', 'window:timer threw',
  ])
  for (const r of Object.values(bySource)) {
    assert.equal(r.window, 'main')
    assert.equal(r.route, 'home')
  }
  assert.equal(textOf(m.root), 'app')
  assert.deepEqual(m.others(), [], 'no other command (no network, no dialog)')
  m.unmount()
})

test('(e2) the ResizeObserver loop notices are not logged', T, async () => {
  const m = await mount(() => h('p', 'app'))
  for (const message of ['ResizeObserver loop completed with undelivered notifications.', 'ResizeObserver loop limit exceeded']) {
    m.target.dispatchEvent(Object.assign(new Event('error'), { error: null, message }))
  }
  m.target.dispatchEvent(Object.assign(new Event('error'), { error: new Error('real one') }))
  await settle()
  assert.deepEqual(m.logged().map((r) => `${r.source}:${r.message}`), ['window:real one'])
  m.unmount()
})

test('(e3) a failed lazy route nobody caught is logged once (router), not again as a rejection', T, async () => {
  const m = await mount(() => h('p', 'app'), {
    routes: [{ path: '/lazy', name: 'lazy', component: () => Promise.reject(new Error('chunk failed once')) }],
  })
  // The caller does not catch: the browser then reports the same error as an unhandled rejection.
  const reason = await m.router.push('/lazy').then(() => null, (e) => e)
  assert.ok(reason instanceof Error)
  m.target.dispatchEvent(Object.assign(new Event('unhandledrejection'), { reason }))
  m.target.dispatchEvent(Object.assign(new Event('unhandledrejection'), { reason: new Error('another rejection') }))
  await settle()
  const logged = m.logged().map((r) => `${r.source}:${r.message}`)
  assert.deepEqual(logged, ['router:chunk failed once', 'rejection:another rejection'])
  m.unmount()
})

test('(e4) logNavError: router errors once, navigation failures never, post-guard errors as ignored', T, async () => {
  const m = await mount(() => h('p', 'app'), {
    routes: [
      { path: '/lazy', name: 'lazy', component: () => Promise.reject(new Error('chunk failed nav')) },
      { path: '/after', name: 'after', component: { render: () => null } },
    ],
  })
  // (i) onError already wrote it: the catch adds nothing.
  await m.router.push('/lazy').catch((e) => G.logNavError('t.lazy', e))
  // (ii) a duplicated push resolves a navigation failure; even handed in, it is not an error.
  const failure = await m.router.push('/?q=secret#h')
  assert.ok(failure, 'duplicated navigation resolves a failure')
  G.logNavError('t.dup', failure)
  // (iii) an afterEach hook throws after the guards: the push rejects and onError never runs.
  m.router.afterEach((to) => {
    if (to.name === 'after') throw new Error('after hook')
  })
  let rejected = false
  await m.router.push('/after').catch((e) => {
    rejected = true
    G.logNavError('t.after', e)
  })
  assert.ok(rejected, 'the push rejected')
  // (iv) odd values never throw.
  for (const v of [null, undefined, 'plain text']) assert.doesNotThrow(() => G.logNavError('t.odd', v))
  await settle()
  const logged = m.logged().map((r) => `${r.source}:${r.info ?? '-'}:${r.message}`)
  assert.deepEqual(logged.slice(0, 2), ['router:-:chunk failed nav', 'ignored:t.after:after hook'])
  // Odd values are still logged (the limiter may fold identical ones), never as anything else.
  assert.ok(logged.length > 2 && logged.slice(2).every((l) => l.startsWith('ignored:t.odd:')), logged.join(' | '))
  m.unmount()
})

test('(f) 100 identical errors in a burst write one line', T, async () => {
  const m = await mount(() => h('p', 'app'))
  for (let i = 0; i < 100; i++) {
    m.target.dispatchEvent(Object.assign(new Event('unhandledrejection'), { reason: new Error('same loop') }))
  }
  await settle()
  assert.equal(m.logged().length, 1)
  m.unmount()
})

test('(g) the card follows the app language', T, async () => {
  for (const locale of ['vi', 'en']) {
    const m = await mount(() => h(ErrorBoundary, null, () => h(Bomb('L', () => true))), { locale })
    assert.match(textOf(m.root), new RegExp(`${TITLE[locale]}.*${RETRY[locale]}`))
    m.unmount()
  }
})

test('(h) KeepAlive inside a boundary still caches: state survives A→B→A, a plain view remounts', T, async () => {
  const setups = { Cached: 0, Plain: 0 }
  const counters = {}
  const view = (name) => defineComponent({
    name,
    setup() {
      setups[name]++
      const n = ref(0)
      counters[name] = n
      return () => h('button', { onClick: () => n.value++ }, `${name} ${n.value}`)
    },
  })
  const views = { Cached: view('Cached'), Plain: view('Plain') }
  const current = ref('Cached')
  const m = await mount(() => h(ErrorBoundary, { name: 'main', resetKey: current.value }, () =>
    h(KeepAlive, { include: ['Cached'], max: 8 }, [h(views[current.value], { key: current.value })])))
  dispatch(m.button('Cached 0'), 'click')
  await nextTick()
  assert.equal(textOf(m.root), 'Cached 1')
  for (const name of ['Plain', 'Cached', 'Plain', 'Cached']) {
    current.value = name
    await settle()
  }
  assert.equal(textOf(m.root), 'Cached 1', 'cached state kept')
  assert.equal(setups.Cached, 1)
  assert.equal(setups.Plain, 2)
  m.unmount()
})

test('(k) per-tab boundaries: one broken file tab shows its card only; switching shows the healthy one', T, async () => {
  const active = ref('a')
  const tabs = ['a', 'b', 'c']
  const m = await mount(() => h('div', tabs.map((id) =>
    h('div', { key: id, id: `tab-${id}`, style: active.value === id ? {} : { display: 'none' } }, [
      h(ErrorBoundary, { name: 'file', resetKey: id }, () => h(Bomb(`File-${id}`, () => id === 'b'))),
    ]))))
  const tab = (id) => findAll(m.root, (n) => n.attrs?.id === `tab-${id}`)[0]
  assert.equal(m.cards(tab('b')).length, 1)
  assert.equal(textOf(tab('a')), 'File-a ok')
  assert.equal(textOf(tab('c')), 'File-c ok')
  active.value = 'c'
  await settle()
  assert.equal(tab('c').style.display, undefined)
  assert.equal(textOf(tab('c')), 'File-c ok')
  assert.equal(m.cards().length, 1)
  m.unmount()
})
