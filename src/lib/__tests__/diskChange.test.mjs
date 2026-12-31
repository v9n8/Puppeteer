// Unit tests for lib/diskChange.ts (when the file viewer's reload button turns
// red) and composables/useDiskChange.ts (watch start / stop, re-check on the
// watcher event and on window focus), plus static wiring checks of the reload
// button and FileViewer.vue.
// Run: node --test src/lib/__tests__/diskChange.test.mjs
import { test, beforeEach } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'
import { readFileSync } from 'node:fs'

// The composable's Tauri / store imports are swapped for stubs the tests drive
// through `globalThis.__diskChange`; `@/lib/diskChange` is the real module.
const libUrl = new URL('../diskChange.ts', import.meta.url).href
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      const stubs = {
        '@/lib/tauri': 'export const invoke = (...a) => globalThis.__diskChange.invoke(...a)',
        '@tauri-apps/api/event': 'export const listen = (...a) => globalThis.__diskChange.listen(...a)',
        '@/stores/runs': 'export const useRunsStore = () => globalThis.__diskChange.runs',
        '@/lib/globalErrors': 'export const logIgnored = () => {}',
      }
      export async function resolve(spec, ctx, next) {
        if (stubs[spec]) return { url: 'data:text/javascript,' + encodeURIComponent(stubs[spec]), shortCircuit: true }
        if (spec === '@/lib/diskChange') return { url: ${JSON.stringify(libUrl)}, shortCircuit: true }
        return next(spec, ctx)
      }`),
)
const { nextChangedFlag, reloadAfterConfirm, FILE_VIEWER_CHANGED_EVENT } = await import('../diskChange.ts')
const { useDiskChange } = await import('../../composables/useDiskChange.ts')
const { effectScope, ref, nextTick } = await import('vue')

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const text = (content) => ({ content, truncated: false })
const cut = { content: '', truncated: true }

// --- nextChangedFlag ----------------------------------------------------------

test('different text on disk flags the file', () => {
  assert.equal(nextChangedFlag(false, text('a'), text('b'), 'event'), true)
  assert.equal(nextChangedFlag(false, text('a'), text('b'), 'focus'), true)
})

test('the same text on disk (a touch, or the viewer’s own save) does not flag', () => {
  assert.equal(nextChangedFlag(false, text('a'), text('a'), 'event'), false)
  assert.equal(nextChangedFlag(false, text('a'), text('a'), 'focus'), false)
})

test('a truncated read on a change event flags without comparing', () => {
  assert.equal(nextChangedFlag(false, cut, cut, 'event'), true)
  assert.equal(nextChangedFlag(false, text('a'), cut, 'event'), true)
})

test('a truncated file on focus keeps the flag unless its size class changed', () => {
  assert.equal(nextChangedFlag(false, cut, cut, 'focus'), false)
  assert.equal(nextChangedFlag(true, cut, cut, 'focus'), true)
  assert.equal(nextChangedFlag(false, text('a'), cut, 'focus'), true)
  assert.equal(nextChangedFlag(false, cut, text('a'), 'focus'), true)
})

test('a failed read (file deleted or unreadable) flags the file', () => {
  assert.equal(nextChangedFlag(false, text('a'), null, 'event'), true)
  assert.equal(nextChangedFlag(false, text('a'), null, 'focus'), true)
})

test('a flag set earlier is replaced by a normal compare', () => {
  assert.equal(nextChangedFlag(true, text('a'), text('a'), 'event'), false)
})

// --- reloadAfterConfirm -------------------------------------------------------

test('with nothing unsaved it reloads at once without asking', async () => {
  let asked = 0
  let reloads = 0
  const done = await reloadAfterConfirm(false, async () => { asked++; return false }, () => { reloads++ })
  assert.deepEqual([done, asked, reloads], [true, 0, 1])
})

test('with unsaved edits it reloads only after the user confirms', async () => {
  let reloads = 0
  assert.equal(await reloadAfterConfirm(true, async () => true, () => { reloads++ }), true)
  assert.equal(reloads, 1)
})

test('cancelling the confirm reloads nothing, so the edits stay', async () => {
  const edits = { text: 'my unsaved edit' }
  let reloads = 0
  const done = await reloadAfterConfirm(true, async () => false, () => { reloads++; edits.text = '' })
  assert.deepEqual([done, reloads, edits.text], [false, 0, 'my unsaved edit'])
})

// --- useDiskChange --------------------------------------------------------------

/** A promise the test resolves by hand, to order async steps. */
function deferred() {
  let resolve
  const promise = new Promise((r) => { resolve = r })
  return { promise, resolve }
}

const flush = async () => {
  for (let i = 0; i < 5; i++) await nextTick()
}

let calls // invoke calls: [cmd, args]
let reads // readProjectFile calls: { args, done }
let handlers // event name → handler
let focusHandlers
let unlistened
let startResult

beforeEach(() => {
  calls = []
  reads = []
  handlers = new Map()
  focusHandlers = new Set()
  unlistened = 0
  startResult = (args) => Promise.resolve(`/canon/${args.filePath}`)
  globalThis.window = {
    addEventListener: (type, fn) => { if (type === 'focus') focusHandlers.add(fn) },
    removeEventListener: (type, fn) => { if (type === 'focus') focusHandlers.delete(fn) },
  }
  globalThis.__diskChange = {
    invoke: (cmd, args) => {
      calls.push([cmd, args])
      return cmd === 'start_file_viewer_watch' ? startResult(args) : Promise.resolve()
    },
    listen: async (name, fn) => {
      handlers.set(name, fn)
      return () => { unlistened++; handlers.delete(name) }
    },
    runs: {
      readProjectFile: (projectPath, filePath, encoding) => {
        const d = deferred()
        reads.push({ args: encoding === undefined ? [projectPath, filePath] : [projectPath, filePath, encoding], resolve: d.resolve })
        return d.promise.then((r) => (r instanceof Error ? Promise.reject(r) : r))
      },
    },
  }
})

function mount(initial = { projectPath: '/p', path: 'a.md' }, extra = {}) {
  const file = ref(initial)
  const view = { content: ref('a'), truncated: ref(false), loading: ref(false), reloading: ref(false), error: ref(null), ...extra }
  const scope = effectScope()
  const api = scope.run(() => useDiskChange(() => file.value, view))
  return { file, view, scope, api }
}

const changed = (path) => handlers.get(FILE_VIEWER_CHANGED_EVENT)?.({ payload: { path } })
const focus = () => [...focusHandlers].forEach((fn) => fn())

test('starts the watch for the open file and stops it with the canonical path on unmount', async () => {
  const { scope } = mount()
  await flush()
  assert.deepEqual(calls, [['start_file_viewer_watch', { projectPath: '/p', filePath: 'a.md' }]])
  scope.stop()
  await flush()
  assert.deepEqual(calls.at(-1), ['stop_file_viewer_watch', { path: '/canon/a.md' }])
  assert.equal(unlistened, 1)
  assert.equal(focusHandlers.size, 0)
})

test('a change event for the open file re-reads it and flags different text', async () => {
  const { api } = mount()
  await flush()
  changed('/canon/a.md')
  assert.deepEqual(reads.map((r) => r.args), [['/p', 'a.md']])
  reads[0].resolve({ content: 'b', truncated: false })
  await flush()
  assert.equal(api.changedOnDisk.value, true)
})

test('the re-read uses the chosen encoding', async () => {
  const encoding = ref('Shift_JIS')
  const { api } = mount(undefined, { encoding })
  await flush()
  changed('/canon/a.md')
  encoding.value = null
  focus()
  assert.deepEqual(reads.map((r) => r.args), [['/p', 'a.md', 'Shift_JIS'], ['/p', 'a.md', null]])
  reads[0].resolve({ content: 'a', truncated: false })
  await flush()
  assert.equal(api.changedOnDisk.value, false)
})

test('a change event for another file does not read anything', async () => {
  mount()
  await flush()
  changed('/canon/other.md')
  assert.equal(reads.length, 0)
})

test('window focus re-checks, and a read error flags the file', async () => {
  const { api } = mount()
  await flush()
  focus()
  reads[0].resolve(new Error('File not found'))
  await flush()
  assert.equal(api.changedOnDisk.value, true)
})

test('no check runs while the viewer is loading, reloading or showing an error', async () => {
  const { view } = mount()
  await flush()
  for (const key of ['loading', 'reloading']) {
    view[key].value = true
    focus()
    view[key].value = false
  }
  view.error.value = 'boom'
  focus()
  assert.equal(reads.length, 0)
})

test('switching files stops the old watch, clears the flag and drops the old read', async () => {
  const { file, api } = mount()
  await flush()
  focus()
  file.value = { projectPath: '/p', path: 'b.md' }
  await flush()
  assert.deepEqual(calls.slice(1), [
    ['stop_file_viewer_watch', { path: '/canon/a.md' }],
    ['start_file_viewer_watch', { projectPath: '/p', filePath: 'b.md' }],
  ])
  reads[0].resolve({ content: 'stale', truncated: false })
  await flush()
  assert.equal(api.changedOnDisk.value, false)
})

test('clearing the flag drops a check that was still reading', async () => {
  const { api } = mount()
  await flush()
  focus()
  api.clearDiskChange()
  reads[0].resolve({ content: 'b', truncated: false })
  await flush()
  assert.equal(api.changedOnDisk.value, false)
})

test('a watch that starts after unmount is stopped at once', async () => {
  const pending = deferred()
  startResult = () => pending.promise
  const { scope } = mount()
  scope.stop()
  pending.resolve('/canon/a.md')
  await flush()
  assert.deepEqual(calls.at(-1), ['stop_file_viewer_watch', { path: '/canon/a.md' }])
})

test('a refused start (missing file) still leaves the focus re-check', async () => {
  startResult = () => Promise.reject(new Error('No such file'))
  const { api } = mount()
  await flush()
  focus()
  reads[0].resolve({ content: 'b', truncated: false })
  await flush()
  assert.equal(api.changedOnDisk.value, true)
})

test('no file (a non-text file is open) starts no watch', async () => {
  mount(null)
  await flush()
  assert.deepEqual(calls, [])
  focus()
  assert.equal(reads.length, 0)
})

// --- static wiring --------------------------------------------------------------

test('en and vi have the reload button strings under files.viewer', () => {
  for (const lang of ['en', 'vi']) {
    const viewer = JSON.parse(read(`../../i18n/locales/${lang}/files.json`)).viewer
    for (const key of ['changedOnDisk', 'changedOnDiskHint', 'discardEditsTitle', 'reloadAndDiscard']) {
      assert.equal(typeof viewer[key], 'string', `${lang} files.viewer.${key}`)
      assert.ok(viewer[key].length > 0, `${lang} files.viewer.${key}`)
    }
  }
})

test('the changed state is red with a tag; the normal state is the plain ghost icon button', () => {
  const src = read('../../components/files/ViewerReloadButton.vue')
  const [changedBtn, normalBtn] = src.split('v-else')
  assert.ok(changedBtn.includes('variant="destructive"'), 'the changed state uses the tinted destructive variant')
  assert.ok(changedBtn.includes("t('files.viewer.changedOnDisk')"))
  assert.ok(changedBtn.includes("t('files.viewer.changedOnDiskHint')"))
  assert.ok(normalBtn.includes('variant="ghost"'))
  assert.ok(normalBtn.includes('size="icon-sm"'))
  assert.ok(normalBtn.includes("t('files.viewer.reloadFromDisk')"))
  assert.ok(!normalBtn.includes('destructive'))
  assert.match(src, /reloadAfterConfirm\(/)
  assert.match(src, /files\.viewer\.discardEditsTitle/)
  assert.match(src, /files\.viewer\.reloadAndDiscard/)
})

test('FileViewer renders the reload button component and clears the flag after save and reload', () => {
  const src = read('../../components/FileViewer.vue')
  assert.match(src, /<ViewerReloadButton/)
  assert.match(src, /useDiskChange\(/)
  assert.ok(!src.includes('@click="reload"'), 'a reload click must go through the confirm')
  const body = (name) => {
    const start = src.indexOf(`async function ${name}(`)
    assert.ok(start >= 0, name)
    return src.slice(start, src.indexOf('\n}\n', start))
  }
  assert.match(body('saveEdit'), /clearDiskChange\(\)/)
  assert.match(body('reload'), /clearDiskChange\(\)/)
})
