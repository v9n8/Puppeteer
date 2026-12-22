// Shared harness of the file viewer runtime tests: mounts the real
// components/FileViewer.vue (and the renderers it picks), compiled by Vite and
// driven by Vue's custom renderer on the in-memory element tree of
// ../codexContextRuntime/. Only the Tauri bridge (it answers `read_project_file`
// & co. and records every command), pdf.js and DOMPurify (recording fixtures
// next to this file) and the browser bits the element tree lacks
// (ResizeObserver, fetch of the PDF bytes, optionally a box size) are fixtures.
// Call `setupViewerVite()` once at the top of a test file, then `mount()`.
import { before, after } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { installGlobals, dispatch, findAll, nodeOps, textOf } from '../codexContextRuntime/dom.mjs'

installGlobals()
// Every mount sets it (its own or this one), so a test that throws before
// `unmount()` cannot leave another OS to the next tests.
const DEFAULT_UA = navigator.userAgent
const { createRenderer, defineComponent, h, ref } = await import('vue')
const { createPinia } = await import('pinia')
const { createMemoryHistory, createRouter } = await import('vue-router')
const { startVite } = await import('../codexContextRuntime/vite.mjs')
const { settle } = await import('../codexContextRuntime/desktop.mjs')
const { installTauri } = await import('../codexContextRuntime/tauri.mjs')

export { dispatch, findAll, textOf, settle }

const REAL_PDFJS = fileURLToPath(import.meta.resolve('pdfjs-dist'))
const FAKE_PDFJS = fileURLToPath(new URL('./fakePdfjs.mjs', import.meta.url))
const REAL_PURIFY = fileURLToPath(import.meta.resolve('dompurify'))
const FAKE_PURIFY = fileURLToPath(new URL('./fakeDompurify.mjs', import.meta.url))
const FILES = JSON.parse(readFileSync(new URL('../../../i18n/locales/en/files.json', import.meta.url), 'utf8'))
export const L = FILES.viewer
export const M_OUTLINE = FILES.outline
export const COMPARE_IMAGE = FILES.compare.compareButton
export const COMMON = JSON.parse(readFileSync(new URL('../../../i18n/locales/en/common.json', import.meta.url), 'utf8'))
export const T = { timeout: 120_000 }
export const PROJECT = '/repo'

// The element tree has no layout: every box is 0 × 0 unless a test gives
// elements a width (the image renderer then computes its fit size).
let boxWidth = 0
export function setBoxWidth(px) { boxWidth = px }

// The element tree has no text-layer API, ResizeObserver or fetch; the viewer
// only needs them to exist.
const withSetProperty = (style) =>
  Object.defineProperty(style, 'setProperty', { value: (k, v) => { style[k] = v }, enumerable: false, configurable: true })
// Rows scrolled into view (their data-line), so scroll-to-line is observable.
export const scrolled = []
const viewerNodeOps = {
  ...nodeOps,
  createElement(tag) {
    const el = nodeOps.createElement(tag)
    el.replaceChildren = () => { el.children = [] }
    el.scrollIntoView = () => { scrolled.push(el.attrs['data-line']) }
    if (boxWidth) {
      el.clientWidth = boxWidth
      el.getBoundingClientRect = () => ({ left: 0, top: 0, right: boxWidth, bottom: 300, width: boxWidth, height: 300 })
    }
    const query = el.querySelector.bind(el)
    el.querySelector = (selector) => {
      const line = /^\[data-line="(\d+)"\]$/.exec(selector)
      if (!line) return query(selector)
      return findAll(el, (n) => n !== el && String(n.attrs?.['data-line']) === line[1])[0] ?? null
    }
    withSetProperty(el.style)
    return el
  },
  patchProp(el, key, prev, next, ...rest) {
    nodeOps.patchProp(el, key, prev, next, ...rest)
    if (key === 'style') withSetProperty(el.style)
  },
}
const { createApp } = createRenderer(viewerNodeOps)
globalThis.ResizeObserver = class { observe() {} disconnect() {} }
export const fetched = []
globalThis.fetch = async (url) => {
  fetched.push(String(url))
  return { arrayBuffer: async () => new ArrayBuffer(8) }
}

// Asset URLs carry `?v=<Date.now()>`; a clock that always moves makes "a new URL" observable.
let clock = 1_000_000
Date.now = () => ++clock

let vite, FileViewer, i18n, setLocale, useFeaturesStore, useUILayoutStore
/** markdownImages + markdownSanitize as the viewer loaded them (same module instances). */
export let mdLibs = null

export function setupViewerVite() {
before(async () => {
  vite = await startVite({ [REAL_PDFJS]: FAKE_PDFJS, [REAL_PURIFY]: FAKE_PURIFY }, { noExternal: ['pdfjs-dist', 'dompurify'] })
  FileViewer = (await vite.load('src/components/FileViewer.vue')).default
  ;({ i18n, setLocale } = await vite.load('src/i18n/index.ts'))
  ;({ useFeaturesStore } = await vite.load('src/stores/features.ts'))
  ;({ useUILayoutStore } = await vite.load('src/stores/uiLayout.ts'))
  mdLibs = { ...(await vite.load('src/lib/markdownImages.ts')), ...(await vite.load('src/lib/markdownSanitize.ts')) }
  // The renderers are lazy chunks. Vite compiles each on its first import, which
  // takes far longer than the fixed settle rounds: load them up front so those
  // rounds time the viewer, not the compiler. (fileViewerFallbackRuntime opens
  // files on cold renderers.)
  const { RENDERERS } = await vite.load('src/components/fileViewer/registry.ts')
  await Promise.all(Object.values(RENDERERS).map((r) => r.component.__asyncLoader()))
}, T)
after(async () => {
  navigator.userAgent = DEFAULT_UA
  await vite?.close()
})
}

/** Text files the fixture backend serves; a value of Error rejects the read. */
function backend(files, overrides = {}) {
  return (cmd, args) => {
    if (cmd in overrides) return overrides[cmd](args)
    switch (cmd) {
      case 'read_project_file': {
        const f = files[args.filePath]
        if (f instanceof Error) throw f.message
        if (f === undefined) throw `No such file: ${args.filePath}`
        return typeof f === 'string' ? { path: args.filePath, content: f, truncated: false } : { path: args.filePath, ...f }
      }
      case 'list_project_files': return Object.keys(files).map((path) => ({ path, is_dir: false }))
      case 'stat_paths': return args.paths.map(() => false)
      case 'write_project_file': return null
      case 'start_file_viewer_watch': return `${PROJECT}/${args.filePath}`
      default: return null
    }
  }
}

/**
 * `features`: more modules for the feature tree (`m.features` is the store);
 * `userAgent`: the webview's for this mount (the viewer reads the OS from it).
 */
export async function mount(initial, { files = {}, overrides = {}, locale = 'en', outlineOpen = false, features = [], userAgent } = {}) {
  globalThis.__fakePdf = { pages: 2, fail: null, renders: [], textLayers: 0, loads: globalThis.__fakePdf?.loads ?? 0, destroyed: 0 }
  fetched.length = 0
  scrolled.length = 0
  globalThis.__fakePurify = { windows: 0, hooks: [], configs: [] }
  // Real convertFileSrc shape on Windows / Linux: one encoded segment on the asset host.
  const tauri = installTauri(backend(files, overrides))
  window.__TAURI_INTERNALS__.convertFileSrc = (p, protocol = 'asset') => `http://${protocol}.localhost/${encodeURIComponent(p)}`
  setLocale(locale)
  navigator.userAgent = userAgent ?? DEFAULT_UA
  const props = ref({ projectPath: PROJECT, line: null, ...initial })
  const emitted = []
  const viewer = ref(null)
  const Host = defineComponent({
    setup: () => () => h(FileViewer, {
      ...props.value,
      ref: viewer,
      'onOpen-file': (...a) => emitted.push(['open-file', ...a]),
      'onOpen-url': (...a) => emitted.push(['open-url', ...a]),
      onDirty: (v) => emitted.push(['dirty', v]),
    }, { actions: () => h('span', { id: 'host-action' }, 'host') }),
  })
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/', component: { render: () => null } }] })
  router.push('/')
  await router.isReady()
  const errors = []
  const app = createApp(Host)
  app.config.errorHandler = (err, _vm, info) => errors.push({ err, info })
  app.config.warnHandler = () => {}
  const pinia = createPinia()
  app.use(pinia).use(router).use(i18n)
  // In-page find is a feature switch; the viewer shows its button only when on.
  const featureStore = useFeaturesStore(pinia)
  featureStore.tree = [{ module: 'text_tools', enabled: true, props: [{ id: 'text_tools.find_in_page', effective: true }] }, ...features]
  useUILayoutStore(pinia).fileOutlineOpen = outlineOpen
  const root = viewerNodeOps.createElement('div')
  app.mount(root)
  await settle(12)
  const all = (pred) => findAll(root, pred)
  const m = {
    root, tauri, emitted, errors, props, viewer, features: featureStore,
    all,
    one: (pred) => all(pred)[0] ?? null,
    byTag: (tag) => all((n) => n.tagName === tag.toUpperCase()),
    button: (label) => all((n) => n.tagName === 'BUTTON' && (n.attrs?.['aria-label'] === label || n.attrs?.title === label || textOf(n) === label))[0] ?? null,
    rows: () => all((n) => n.attrs?.['data-line'] !== undefined),
    calls: (cmd) => tauri.calls.filter((c) => c.cmd === cmd),
    text: () => textOf(root),
    async click(node, init) {
      assert.ok(node, 'clickable node exists')
      dispatch(node, 'click', init)
      await settle()
    },
    /** Type into a v-model field: set its value, fire `input`, let Vue re-render. */
    async type(field, value) {
      field.value = value
      dispatch(field, 'input')
      await settle()
    },
    /** Wait (bounded) for async work the fixed settle rounds may not cover: chunk loads. */
    async until(pred, what) {
      for (let i = 0; i < 50 && !pred(); i++) await settle(2)
      assert.ok(pred(), what)
    },
    async open(next) {
      props.value = { ...props.value, ...next }
      await settle(12)
    },
    unmount() {
      app.unmount()
      navigator.userAgent = DEFAULT_UA
      assert.deepEqual(errors.map((e) => `${e.info}: ${e.err}`), [], 'no Vue error while the viewer was open')
    },
  }
  return m
}

/** plugin-opener calls as [command, path(s)]: what reaches the OS opener on every platform. */
export const openerCalls = (m) => m.tauri.calls.filter((c) => c.cmd.startsWith('plugin:opener|')).map((c) => [c.cmd, c.args.path ?? c.args.paths])
export const hasClass = (n, c) => (n.attrs?.class ?? '').split(/\s+/).includes(c)
