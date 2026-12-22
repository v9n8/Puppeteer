// Runtime test of the file viewer's renderer fallback (fileViewer/RendererHost.vue):
// the real FileViewer.vue inside the pane's real ErrorBoundary, as FileTabView
// mounts it, with three renderers replaced by fixtures: markdown throws while
// rendering, the CSV chunk fails to load, video and the fallback screen throw in
// setup when asked to.
// A failing renderer gives way to the next of its chain (lib/fileKind) and is
// logged once; the last one's failure reaches the pane's error card. The
// renderers start cold here (no warm-up), so the first file of a kind also
// shows that a lazy renderer still gets its scroll-to-line.
//
// Run: node --test src/lib/__tests__/fileViewerFallbackRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { installGlobals, dispatch, findAll, nodeOps, textOf } from './codexContextRuntime/dom.mjs'

installGlobals()
const { createRenderer, defineComponent, h, ref } = await import('vue')
const { createPinia } = await import('pinia')
const { createMemoryHistory, createRouter } = await import('vue-router')
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle } = await import('./codexContextRuntime/desktop.mjs')
const { installTauri } = await import('./codexContextRuntime/tauri.mjs')

const renderer = (name) => fileURLToPath(new URL(`../../components/fileViewer/renderers/${name}.vue`, import.meta.url))
const fixture = (name) => fileURLToPath(new URL(`./fileViewerRuntime/${name}.mjs`, import.meta.url))
const T = { timeout: 120_000 }
const PROJECT = '/repo'

// Rows scrolled into view (their data-line); the element tree has no querySelector.
const scrolled = []
const viewerNodeOps = {
  ...nodeOps,
  createElement(tag) {
    const el = nodeOps.createElement(tag)
    el.scrollIntoView = () => { scrolled.push(el.attrs['data-line']) }
    const query = el.querySelector.bind(el)
    el.querySelector = (selector) => {
      const line = /^\[data-line="(\d+)"\]$/.exec(selector)
      if (!line) return query(selector)
      return findAll(el, (n) => n !== el && String(n.attrs?.['data-line']) === line[1])[0] ?? null
    }
    return el
  },
}
const { createApp } = createRenderer(viewerNodeOps)

let vite, FileViewer, ErrorBoundary, i18n, setLocale
const consoleErrors = []
const realError = console.error
before(async () => {
  vite = await startVite({
    [renderer('MarkdownRenderer')]: fixture('throwingRenderer'),
    [renderer('CsvRenderer')]: fixture('failingChunk'),
    [renderer('FallbackRenderer')]: fixture('throwingFallback'),
    [renderer('VideoRenderer')]: fixture('flakyVideo'),
  })
  FileViewer = (await vite.load('src/components/FileViewer.vue')).default
  ErrorBoundary = (await vite.load('src/components/ErrorBoundary.vue')).default
  ;({ i18n, setLocale } = await vite.load('src/i18n/index.ts'))
  // reportUiError mirrors every error to the console; keep the test output clean.
  console.error = (...args) => consoleErrors.push(args)
}, T)
after(async () => {
  console.error = realError
  await vite?.close()
})

async function mount(initial, files) {
  const tauri = installTauri((cmd, args) => {
    if (cmd === 'read_project_file') return { path: args.filePath, content: files[args.filePath], truncated: false }
    if (cmd === 'list_project_files') return Object.keys(files).map((path) => ({ path, is_dir: false }))
    return null
  })
  setLocale('en')
  const props = ref(initial)
  const Host = defineComponent({
    setup: () => () => h('section', { id: 'pane' }, [
      h(ErrorBoundary, { name: 'file', resetKey: props.value.path }, () => h(FileViewer, { projectPath: PROJECT, ...props.value })),
    ]),
  })
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/', component: { render: () => null } }] })
  router.push('/')
  await router.isReady()
  const errors = []
  const app = createApp(Host)
  app.config.errorHandler = (err, _vm, info) => errors.push({ err, info })
  app.config.warnHandler = () => {}
  app.use(createPinia()).use(router).use(i18n)
  const root = viewerNodeOps.createElement('div')
  app.mount(root)
  const m = {
    root, errors,
    rows: () => findAll(root, (n) => n.attrs?.['data-line'] !== undefined),
    cards: () => findAll(root, (n) => n.attrs?.role === 'alert'),
    button: (label) => findAll(root, (n) => n.tagName === 'BUTTON' && n.attrs?.['aria-label'] === label)[0] ?? null,
    logged: () => tauri.calls.filter((c) => c.cmd === 'log_ui_error').map((c) => c.args.report),
    async until(pred, what) {
      for (let i = 0; i < 100 && !pred(); i++) await settle(2)
      assert.ok(pred(), what)
    },
    async open(next) {
      props.value = { ...props.value, ...next }
      await settle(12)
    },
    unmount: () => app.unmount(),
  }
  return m
}

test('a lazy code renderer, loaded on the first file, still scrolls to the requested line', T, async () => {
  scrolled.length = 0
  const m = await mount({ path: 'src/a.ts', line: 3 }, { 'src/a.ts': 'a\nb\nc\nd' })
  await m.until(() => m.rows().length === 4, 'rows shown once the chunk loaded')
  await settle()
  assert.deepEqual(scrolled, [3])
  assert.deepEqual(m.errors, [])
  m.unmount()
})

test('a renderer that throws gives way to the source view; the toolbar stays; logged once', T, async () => {
  const m = await mount({ path: 'docs/a.md' }, { 'docs/a.md': '# T\nbody', 'docs/b.md': 'one\ntwo\nthree' })
  await m.until(() => m.rows().length === 2, 'code rows replace the broken markdown preview')
  assert.equal(m.cards().length, 0, 'no error card')
  assert.ok(m.button('Edit file'), 'the toolbar is still there')
  const logged = m.logged()
  assert.deepEqual(logged.map((r) => [r.source, r.boundary, r.component, r.message]), [
    ['render', 'file-renderer', 'MarkdownRenderer', 'fixture markdown render failed'],
  ])
  assert.deepEqual(m.errors, [], 'handled here, not by the app error handler')
  // Preview stays selected; Raw shows the same source view.
  dispatch(findAll(m.root, (n) => n.tagName === 'BUTTON' && textOf(n) === 'Raw')[0], 'click')
  await settle()
  assert.equal(m.rows().length, 2)
  assert.equal(m.logged().length, 1)
  // The next file gets the markdown renderer back (and falls back again here).
  const attempts = globalThis.__markdownRenders
  await m.open({ path: 'docs/b.md' })
  await m.until(() => m.rows().length === 3, 'the next file in the source view')
  assert.equal(globalThis.__markdownRenders, attempts + 1, 'markdown tried again for the new file')
  assert.equal(m.cards().length, 0)
  m.unmount()
})

test('a renderer chunk that fails to load gives way to the source view; logged once', T, async () => {
  const m = await mount({ path: 'data.csv' }, { 'data.csv': 'a,b\n1,2' })
  await m.until(() => m.rows().length === 2, 'code rows replace the CSV table')
  assert.equal(m.cards().length, 0)
  assert.deepEqual(m.logged().map((r) => [r.source, r.boundary, r.message]), [
    ['render', 'file-renderer', 'fixture csv chunk failed to load'],
  ])
  assert.deepEqual(m.errors, [])
  m.unmount()
})

test('a renderer that failed for one file is tried again for the next one', T, async () => {
  globalThis.__videoFail = true
  const m = await mount({ path: 'a.mp4' }, {})
  const marker = (id) => findAll(m.root, (n) => n.attrs?.id === id).length
  await m.until(() => marker('fallback-fixture') === 1, 'the fallback screen replaces the broken video')
  assert.deepEqual(m.logged().map((r) => [r.boundary, r.message]), [['file-renderer', 'fixture video setup failed']])
  globalThis.__videoFail = false
  await m.open({ path: 'b.mp4' })
  await m.until(() => marker('video-fixture') === 1, 'the video renderer is back for the next file')
  assert.equal(marker('fallback-fixture'), 0)
  m.unmount()
})

test('the last renderer of a chain failing reaches the pane\'s error card', T, async () => {
  globalThis.__fallbackFail = true
  const m = await mount({ path: 'docs/spec.docx' }, {})
  await m.until(() => m.cards().length === 1, 'the pane shows its error card')
  assert.match(textOf(m.cards()[0]), /fixture fallback setup failed/)
  assert.deepEqual(m.logged().map((r) => [r.boundary, r.message]), [['file', 'fixture fallback setup failed']])
  globalThis.__fallbackFail = false
  m.unmount()
})
