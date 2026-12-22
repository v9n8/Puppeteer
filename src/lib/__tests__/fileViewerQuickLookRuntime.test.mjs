// Runtime tests of the Quick Look renderer (fileViewer/renderers/QuickLookRenderer.vue)
// on the real FileViewer.vue: Office / iWork files on macOS with the switch on
// show the backend's image (`quicklook_preview`); Windows, Linux and the switch
// off keep the fallback screen and never call it; stale replies are dropped.
// The OS comes from the user agent, the switch from the feature tree. The
// buttons show while the image is made; an edit on disk renders it again.
//
// Run: node --test src/lib/__tests__/fileViewerQuickLookRuntime.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { setupViewerVite, mount, settle, openerCalls, L, PROJECT, T } from './fileViewerRuntime/harness.mjs'

setupViewerVite()

const VI = JSON.parse(readFileSync(new URL('../../i18n/locales/vi/files.json', import.meta.url), 'utf8')).viewer
const UA = {
  macos: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)',
  windows: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko)',
  linux: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko)',
}
const filesModule = (on) => ({ module: 'files', enabled: true, locked: true, props: [{ id: 'files.quicklook', effective: on }] })
const imagePath = (name) => `/private/var/folders/T/puppeteer-quicklook/${name}.png`
const assetUrl = (path) => `http://asset.localhost/${encodeURIComponent(path)}`

/** The viewer on `os`, the switch `on`; `preview` answers `quicklook_preview`. */
function open(path, { os = 'macos', on = true, preview = (args) => ({ path: imagePath(args.filePath.split('/').pop()) }), locale } = {}) {
  return mount({ path }, { userAgent: UA[os], features: [filesModule(on)], overrides: { quicklook_preview: preview }, locale })
}

// Booleans and strings only: a failing assert on an element prints its whole tree.
const images = (m) => m.byTag('img').map((n) => n.attrs.src)
const fallbackShown = (m) => m.text().includes(L.previewNotAvailable)

test('a .docx on macOS shows the Quick Look image and its buttons', T, async () => {
  const m = await open('docs/spec.docx')
  await m.until(() => images(m).length === 1, 'image shown')
  assert.deepEqual(m.calls('quicklook_preview').map((c) => c.args), [{ projectPath: PROJECT, filePath: 'docs/spec.docx', maxPx: 1024 }])
  assert.deepEqual(images(m), [assetUrl(imagePath('spec.docx'))])
  assert.deepEqual(m.byTag('img').map((n) => n.attrs.alt), ['spec.docx'], 'alt is the file name, not its path')
  assert.equal(fallbackShown(m), false)
  assert.equal(m.calls('read_project_file').length, 0, 'an office file is not read as text')
  await m.click(m.button(L.openInDefaultApp))
  await m.click(m.button(L.revealInFolder))
  assert.deepEqual(openerCalls(m), [
    ['plugin:opener|open_path', `${PROJECT}/docs/spec.docx`],
    ['plugin:opener|reveal_item_in_dir', [`${PROJECT}/docs/spec.docx`]],
  ])
  m.unmount()
})

test('Windows and Linux keep the fallback screen and never call quicklook_preview', T, async () => {
  for (const os of ['windows', 'linux']) {
    const m = await open('docs/spec.docx', { os })
    await settle(6)
    assert.equal(fallbackShown(m), true, os)
    assert.equal(m.calls('quicklook_preview').length, 0, os)
    assert.equal(images(m).length, 0, os)
    await m.click(m.button(L.openInDefaultApp))
    assert.deepEqual(openerCalls(m), [['plugin:opener|open_path', `${PROJECT}/docs/spec.docx`]], os)
    m.unmount()
  }
})

test('switch off: fallback screen, no call', T, async () => {
  const m = await open('slides.key', { on: false })
  await settle(6)
  assert.equal(fallbackShown(m), true)
  assert.equal(m.calls('quicklook_preview').length, 0)
  m.unmount()
})

test('archives and binaries stay on the fallback screen on macOS', T, async () => {
  for (const path of ['dist/app.zip', 'bin/tool.exe']) {
    const m = await open(path)
    await settle(6)
    assert.equal(fallbackShown(m), true, path)
    assert.equal(m.calls('quicklook_preview').length, 0, path)
    m.unmount()
  }
})

test('turning the switch off while an image shows goes to the fallback screen', T, async () => {
  const m = await open('a.pptx')
  await m.until(() => images(m).length === 1, 'image shown')
  m.features.tree = [...m.features.tree.filter((x) => x.module !== 'files'), filesModule(false)]
  await m.until(() => fallbackShown(m), 'fallback screen')
  assert.equal(images(m).length, 0)
  assert.equal(m.calls('quicklook_preview').length, 1)
  m.unmount()
})

test('a late reply for the previous file is ignored', T, async () => {
  let releaseA
  const m = await open('a.docx', {
    preview: (args) => (args.filePath === 'a.docx'
      ? new Promise((resolve) => { releaseA = () => resolve({ path: imagePath('a.docx') }) })
      : { path: imagePath('b.pages') }),
  })
  assert.equal(typeof releaseA, 'function', 'a.docx asked')
  await m.open({ path: 'b.pages' })
  await m.until(() => images(m).length === 1, 'b shown')
  releaseA()
  await settle(6)
  assert.deepEqual(images(m), [assetUrl(imagePath('b.pages'))])
  assert.deepEqual(m.calls('quicklook_preview').map((c) => c.args.filePath), ['a.docx', 'b.pages'])
  m.unmount()
})

test('a failed preview shows the note and the fallback buttons (en, vi)', T, async () => {
  const warn = console.warn
  const warned = []
  console.warn = (...a) => warned.push(a.map(String).join(' '))
  try {
    for (const [locale, note, open_] of [['en', L.quicklookFailed, L.openInDefaultApp], ['vi', VI.quicklookFailed, VI.openInDefaultApp]]) {
      const m = await open('broken.numbers', { locale, preview: () => { throw 'quicklook_failed: no image' } })
      await m.until(() => m.text().includes(note), `${locale}: note shown`)
      assert.equal(images(m).length, 0)
      await m.click(m.button(open_))
      assert.deepEqual(openerCalls(m), [['plugin:opener|open_path', `${PROJECT}/broken.numbers`]])
      m.unmount()
    }
  } finally {
    console.warn = warn
  }
  assert.ok(warned.some((w) => w.includes('quicklook_failed: no image')), 'the error is logged, not swallowed')
})

test('the Open and Reveal buttons are there while the image is made', T, async () => {
  let release
  const m = await open('docs/slow.pages', {
    preview: () => new Promise((resolve) => { release = () => resolve({ path: imagePath('slow.pages') }) }),
  })
  assert.equal(m.text().includes(L.quicklookLoading), true, 'loading line')
  await m.click(m.button(L.openInDefaultApp))
  await m.click(m.button(L.revealInFolder))
  assert.deepEqual(openerCalls(m), [
    ['plugin:opener|open_path', `${PROJECT}/docs/slow.pages`],
    ['plugin:opener|reveal_item_in_dir', [`${PROJECT}/docs/slow.pages`]],
  ])
  release()
  await m.until(() => images(m).length === 1, 'image shown')
  assert.equal(m.text().includes(L.quicklookLoading), false)
  m.unmount()
})

test('an edit on disk renders the image again; the watch stops with the view', T, async () => {
  let n = 0
  const m = await open('a.docx', { preview: () => ({ path: imagePath(`a${++n}`) }) })
  await m.until(() => images(m).length === 1, 'image shown')
  assert.deepEqual(m.calls('start_file_viewer_watch').map((c) => c.args), [{ projectPath: PROJECT, filePath: 'a.docx' }])
  // Another file's change is not ours.
  m.tauri.emit('file_viewer:changed', { path: `${PROJECT}/other.docx` })
  await settle(6)
  assert.equal(m.calls('quicklook_preview').length, 1)
  m.tauri.emit('file_viewer:changed', { path: `${PROJECT}/a.docx` })
  await m.until(() => images(m)[0] === assetUrl(imagePath('a2')), 'new image')
  assert.equal(m.calls('quicklook_preview').length, 2)
  m.unmount()
  assert.deepEqual(m.calls('stop_file_viewer_watch').map((c) => c.args), [{ path: `${PROJECT}/a.docx` }])
})

test('a mount left open does not pass its OS on to the next one', T, async () => {
  const mac = await open('a.docx')
  await mac.until(() => images(mac).length === 1, 'image shown')
  // No userAgent given: the harness default (not macOS), whatever the open mount set.
  const next = await mount({ path: 'b.docx' }, { features: [filesModule(true)] })
  await settle(6)
  assert.equal(fallbackShown(next), true)
  assert.equal(next.calls('quicklook_preview').length, 0)
  next.unmount()
  mac.unmount()
})
