// Runtime regression guard for the session log pane inside its error boundary
// (RunView `#log`): a host calls the real `createRunSession()` and renders
// `ErrorBoundary > RunLogPane` (real StreamLog, stores, i18n), with the app's
// global error logging installed. A Claude run (SDK messages) and a Codex run
// (items) stream through the real liveRuns listeners: both render their
// entries, no card shows and nothing is written to the log. Reuses the RT-36
// harness in ./codexContextRuntime/ (only the Tauri bridge, the router and the
// element tree are fixtures).
//
// Run: node --test src/lib/__tests__/errorBoundaryRunLogRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals, findAll, nodeOps, body } from './codexContextRuntime/dom.mjs'

installGlobals()
// Layout and DOM mutation are not modelled: the log's observers never fire.
class InertObserver { observe() {} unobserve() {} disconnect() {} takeRecords() { return [] } }
globalThis.ResizeObserver = InertObserver
globalThis.MutationObserver = InertObserver
globalThis.IntersectionObserver = InertObserver
// Text walks (file links, find, quotes) see no text nodes in the fake tree.
globalThis.NodeFilter = { SHOW_TEXT: 4, FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3 }
document.createTreeWalker = () => ({ currentNode: null, nextNode: () => null })
const { createRenderer, defineComponent, h } = await import('vue')
const { createPinia } = await import('pinia')
const { createMemoryHistory, createRouter } = await import('vue-router')
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle } = await import('./codexContextRuntime/desktop.mjs')
const { installTauri } = await import('./codexContextRuntime/tauri.mjs')
const { createBackend, codexRun } = await import('./codexContextRuntime/backend.mjs')
const X = await import('./codexContextRuntime/events.mjs')
const CL = await import('./codexContextRuntime/claudeEvents.mjs')

const { createApp } = createRenderer(nodeOps)
const T = { timeout: 120_000 }
// Prose is rendered as markdown through v-html: the fake tree keeps it as an attribute.
const shown = (root) => findAll(root, () => true).map((n) => n.attrs?.innerHTML ?? (n.nodeType === 3 ? n.text : '')).join(' ')
const CLAUDE = 'run-cl-1'
const CODEX = 'run-cx-1'

let vite, mods
const consoleErrors = []
const realError = console.error
before(async () => {
  vite = await startVite()
  const [{ createRunSession }, pane, boundary, G, { i18n, setLocale }, { useLiveRunsStore }] = await Promise.all([
    vite.load('src/components/sessions/useRunSession.ts'),
    vite.load('src/components/sessions/RunLogPane.vue'),
    vite.load('src/components/ErrorBoundary.vue'),
    vite.load('src/lib/globalErrors.ts'),
    vite.load('src/i18n/index.ts'),
    vite.load('src/stores/liveRuns.ts'),
  ])
  mods = { createRunSession, RunLogPane: pane.default, ErrorBoundary: boundary.default, G, i18n, setLocale, useLiveRunsStore }
  console.error = (...args) => consoleErrors.push(args)
}, T)
after(async () => {
  console.error = realError
  await vite?.close()
})

const claudeText = (id, text) => ({
  type: 'assistant', parent_tool_use_id: null,
  message: { id, role: 'assistant', model: CL.OPUS, content: [{ type: 'text', text }] },
})
const claudeTurn = [CL.init('sess-cl'), claudeText('msg-cl-1', 'Claude streamed reply.'), CL.result()]
const codexCtx = { account: X.ACCT_A, thread: 'thr-cx', stream: 'cs-cx' }
const codexTurn = [
  X.init(codexCtx.thread, codexCtx.stream), X.scope(codexCtx, 1),
  X.assistant('msg-cx-1', 'Codex streamed reply.'), X.result(1000),
]

test('Claude and Codex runs render in the wrapped log pane: entries shown, no card, nothing logged', T, async () => {
  const backend = createBackend({
    runs: [
      codexRun(CLAUDE, { engine: 'claude', model: CL.OPUS, status: 'running', session_id: 'sess-cl' }),
      codexRun(CODEX, { model: X.SOL, codex_account_id: X.ACCT_A, status: 'running', session_id: 'thr-cx' }),
    ],
  })
  const tauri = installTauri(backend.handle)
  mods.setLocale('en')
  let session = null
  const Host = defineComponent({
    setup() {
      session = mods.createRunSession()
      return () => h('div', { id: 'log' }, [
        h(mods.ErrorBoundary, { name: 'log', resetKey: session.currentRunId.value ?? '' }, () => h(mods.RunLogPane)),
      ])
    },
  })
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/projects/:projectId', name: 'project-run', component: Host },
      { path: '/projects/:projectId/run/:runId', name: 'project-run-detail', component: Host },
    ],
  })
  router.push(`/projects/${X.PROJECT}/run/${CLAUDE}`)
  await router.isReady()
  const pinia = createPinia()
  const app = createApp(Host)
  app.config.warnHandler = () => {}
  app.use(pinia).use(router).use(mods.i18n)
  mods.G.installGlobalErrorLogging(app, router, 'main', new EventTarget())
  const root = nodeOps.createElement('div')
  app.mount(root)
  await settle(12)
  const live = mods.useLiveRunsStore(pinia)
  const cards = () => findAll(root, (n) => n.attrs?.role === 'alert')
  const logged = () => tauri.calls.filter((c) => c.cmd === 'log_ui_error')
  try {
    for (const [runId, events, reply] of [[CLAUDE, claudeTurn, 'Claude streamed reply.'], [CODEX, codexTurn, 'Codex streamed reply.']]) {
      await session.loadRunLog(runId)
      await live.activate(runId, X.PROJECT)
      await settle()
      for (const event of events) tauri.emit(`run:event:${runId}`, event)
      await settle(12)
      assert.ok(live.sessions.get(runId)?.entries.length > 0, `${runId}: entries in the store`)
      assert.match(shown(root), new RegExp(reply), `${runId}: reply rendered`)
      assert.equal(cards().length, 0, `${runId}: no card`)
    }
    assert.deepEqual(logged(), [], 'nothing written to the log')
    assert.deepEqual(consoleErrors.map((a) => String(a[1]?.stack ?? a[1] ?? a[0])), [], 'no error reported')
  } finally {
    app.unmount()
    for (const node of [...body.children]) nodeOps.remove(node)
    await settle(2)
  }
})
