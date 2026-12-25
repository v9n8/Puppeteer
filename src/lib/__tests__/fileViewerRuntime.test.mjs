// Runtime characterization of components/FileViewer.vue: the real SFC (and
// whatever it renders) compiled by Vite and mounted by Vue's custom renderer on
// the in-memory element tree of ./codexContextRuntime/. Each file kind is
// opened through the real stores; only the Tauri bridge (it answers
// `read_project_file` & co. and records every command), pdf.js (a fixture that
// records page renders) and the browser bits the element tree lacks
// (ResizeObserver, fetch of the PDF bytes) are fixtures. Written before the
// viewer was split into renderers, and kept green unchanged through the split.
// The harness lives in ./fileViewerRuntime/harness.mjs.
//
// Run: node --test src/lib/__tests__/fileViewerRuntime.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  setupViewerVite, mount, dispatch, textOf, settle, scrolled, fetched, mdLibs, openerCalls, hasClass,
  L, M_OUTLINE, COMPARE_IMAGE, COMMON, T, PROJECT,
} from './fileViewerRuntime/harness.mjs'

setupViewerVite()

// ── Text / code ─────────────────────────────────────────────────────────────

test('text: raw rows with data-line, the requested line marked, gutter by digit count, font size clamps at 10 and 28', T, async () => {
  const src = Array.from({ length: 12 }, (_, i) => `const v${i + 1} = ${i + 1}`).join('\n')
  const m = await mount({ path: 'src/a.ts', line: 3 }, { files: { 'src/a.ts': src } })
  const rows = m.rows()
  assert.equal(rows.length, 12)
  assert.deepEqual(rows.map((r) => r.attrs['data-line']), Array.from({ length: 12 }, (_, i) => i + 1))
  assert.ok(hasClass(rows[2], 'bg-primary/15'), 'requested line marked')
  assert.deepEqual(scrolled, [3], 'scrolled to the requested line once')
  assert.ok(!hasClass(rows[1], 'bg-primary/15'))
  const gutter = rows[0].children[0]
  assert.equal(gutter.style.width, 'calc(2ch + 1.25rem)')
  assert.equal(textOf(rows[0]), '1const v1 = 1')
  assert.equal(m.calls('read_project_file').length >= 1, true)
  assert.deepEqual(m.calls('read_project_file')[0].args, { projectPath: PROJECT, filePath: 'src/a.ts' })
  // Font size: the body style follows the −/+ buttons and stops at 10 / 28.
  const body = rows[0].parentNode
  const size = () => Number(body.style.fontSize.replace('px', ''))
  const start = size()
  await m.click(m.button(L.largerFont))
  assert.equal(size(), start + 1)
  for (let i = 0; i < 40; i++) await m.click(m.button(L.largerFont))
  assert.equal(size(), 28)
  assert.ok(m.button(L.largerFont).disabled)
  for (let i = 0; i < 40; i++) await m.click(m.button(L.smallerFont))
  assert.equal(size(), 10)
  assert.ok(m.button(L.smallerFont).disabled)
  assert.ok(m.one((n) => n.attrs?.id === 'host-action'), '#actions slot rendered')
  assert.deepEqual(m.errors, [])
  m.unmount()
})

test('text: 100 000 lines widen the gutter; the search button and the reload button show', T, async () => {
  const m = await mount({ path: 'big.txt' }, { files: { 'big.txt': 'x\n'.repeat(99_999) + 'x' } })
  assert.equal(m.rows().length, 100_000)
  assert.equal(m.rows()[0].children[0].style.width, 'calc(6ch + 1.25rem)')
  assert.ok(m.button(L.searchInFile))
  assert.ok(m.button(L.reloadFromDisk))
  m.unmount()
})

test('text: DV-22 decoded text (Shift_JIS, no BOM) is shown verbatim', T, async () => {
  const m = await mount({ path: 'sjis.txt' }, { files: { 'sjis.txt': { content: '日本語テキスト\n二行目', truncated: false, encoding: 'Shift_JIS', bom: false } } })
  assert.deepEqual(m.rows().map((r) => textOf(r)), ['1日本語テキスト', '2二行目'])
  m.unmount()
})

// ── Edit / save ─────────────────────────────────────────────────────────────

test('edit: Edit → textarea; a change emits dirty; Save writes the file, emits clean and shows the new text', T, async () => {
  const m = await mount({ path: 'notes.txt' }, { files: { 'notes.txt': 'old' } })
  await m.click(m.button(L.editFile))
  const area = m.byTag('textarea')[0]
  assert.ok(area, 'textarea shown')
  assert.equal(m.rows().length, 0, 'raw rows replaced by the editor')
  await m.type(area, 'new text')
  await m.click(m.button(COMMON.save))
  assert.deepEqual(m.calls('write_project_file').map((c) => c.args), [{ projectPath: PROJECT, filePath: 'notes.txt', content: 'new text' }])
  assert.deepEqual(m.emitted.filter((e) => e[0] === 'dirty'), [['dirty', true], ['dirty', false]])
  assert.equal(m.byTag('textarea').length, 0)
  assert.deepEqual(m.rows().map((r) => textOf(r)), ['1new text'])
  m.unmount()
})

test('edit: a failing save shows the error under the editor; Cancel leaves edit mode', T, async () => {
  const m = await mount({ path: 'notes.txt' }, {
    files: { 'notes.txt': 'old' },
    overrides: { write_project_file: () => { throw 'disk full' } },
  })
  await m.click(m.button(L.editFile))
  const area = m.byTag('textarea')[0]
  await m.type(area, 'x')
  await m.click(m.button(COMMON.save))
  assert.ok(m.one((n) => n.tagName === 'P' && textOf(n) === 'disk full'), 'save error shown')
  assert.ok(m.byTag('textarea')[0])
  await m.click(m.button(L.cancelEditing))
  assert.equal(m.byTag('textarea').length, 0)
  assert.deepEqual(m.rows().map((r) => textOf(r)), ['1old'])
  m.unmount()
})

test('edit: a markdown preview switches to the raw source on Edit', T, async () => {
  const m = await mount({ path: 'docs/a.md' }, { files: { 'docs/a.md': '# T\n\nbody' } })
  assert.ok(m.one((n) => hasClass(n, 'markdown-output')))
  await m.click(m.button(L.editFile))
  assert.ok(m.byTag('textarea')[0])
  await m.click(m.button(L.cancelEditing))
  assert.equal(m.rows().length, 3, 'raw view after the edit')
  m.unmount()
})

// ── Disk change / reload ────────────────────────────────────────────────────

test('disk change: a text file is watched and Reload re-reads it, keeping mode and font size', T, async () => {
  let version = 1
  const m = await mount({ path: 'a.txt' }, { overrides: { read_project_file: (a) => ({ path: a.filePath, content: `v${version}`, truncated: false }) } })
  assert.deepEqual(m.calls('start_file_viewer_watch').map((c) => c.args), [{ projectPath: PROJECT, filePath: 'a.txt' }])
  await m.click(m.button(L.largerFont))
  const size = m.rows()[0].parentNode.style.fontSize
  version = 2
  const reads = m.calls('read_project_file').length
  await m.click(m.button(L.reloadFromDisk))
  assert.equal(m.calls('read_project_file').length, reads + 1)
  assert.deepEqual(m.rows().map((r) => textOf(r)), ['1v2'])
  assert.equal(m.rows()[0].parentNode.style.fontSize, size)
  m.unmount()
})

test('disk change: an image is not watched and has no reload button', T, async () => {
  const m = await mount({ path: 'img/a.png' })
  assert.equal(m.calls('start_file_viewer_watch').length, 0)
  assert.equal(m.calls('read_project_file').length, 0, 'media is not read as text')
  assert.equal(m.button(L.reloadFromDisk), null)
  m.unmount()
})

// ── Markdown ────────────────────────────────────────────────────────────────

test('markdown: opens rendered without a line, raw with one; Preview ↔ Raw switch', T, async () => {
  const src = '# Title\n\nSome **bold** text.\n\n```js\nlet a = 1\n```'
  const m = await mount({ path: 'docs/a.md' }, { files: { 'docs/a.md': src } })
  const md = () => m.one((n) => hasClass(n, 'markdown-output'))
  assert.ok(md(), 'preview by default')
  assert.match(md().attrs.innerHTML, /<h1>Title<\/h1>/)
  assert.match(md().attrs.innerHTML, /<strong>bold<\/strong>/)
  // Sanitized with a private DOMPurify: both attribute hooks, the preview config.
  const purify = globalThis.__fakePurify
  assert.equal(purify.windows, 1)
  assert.deepEqual(purify.hooks.map(([name, fn]) => [name, fn]), [
    ['uponSanitizeAttribute', mdLibs.dropRemoteMediaAttr],
    ['uponSanitizeAttribute', mdLibs.dropPreviewClassAttr],
  ])
  assert.ok(purify.configs.length > 0)
  assert.ok(purify.configs.every((c) => c === mdLibs.PREVIEW_PURIFY_CONFIG))
  assert.equal(m.rows().length, 0)
  await m.click(m.button(L.raw))
  assert.equal(md(), null)
  assert.equal(m.rows().length, 7)
  await m.click(m.button(L.preview))
  assert.ok(md())
  assert.deepEqual(scrolled, [])
  await m.open({ line: 2 })
  assert.equal(md(), null, 'a requested line opens the raw view')
  assert.ok(hasClass(m.rows()[1], 'bg-primary/15'))
  assert.deepEqual(scrolled, [2], 'a markdown file opened at a line scrolls to it')
  m.unmount()
})

test('markdown: a file link emits open-file, a relative link resolves next to the file, http(s) / mailto emit open-url', T, async () => {
  const m = await mount({ path: 'docs/a.md' }, { files: { 'docs/a.md': 'see `src/x.ts`', 'docs/b.md': 'b', 'src/x.ts': 'x' } })
  const md = m.one((n) => hasClass(n, 'markdown-output'))
  const codeLink = { getAttribute: (k) => (k === 'data-file-path' ? 'src/x.ts' : null) }
  const anchor = (href) => ({ getAttribute: (k) => (k === 'href' ? href : null) })
  const target = (code, a) => ({ closest: (sel) => (sel === 'code.file-link' ? code : sel === 'a' ? a : null) })
  await m.click(md, { target: target(codeLink, null) })
  await m.click(md, { target: target(null, anchor('https://example.com/x')) })
  await m.click(md, { target: target(null, anchor('mailto:a@b.c')) })
  await m.click(md, { target: target(null, anchor('b.md')) })
  assert.deepEqual(m.emitted, [
    ['open-file', 'src/x.ts', null],
    ['open-url', 'https://example.com/x'],
    ['open-url', 'mailto:a@b.c'],
    ['open-file', 'docs/b.md', null],
  ])
  m.unmount()
})

test('markdown: a link outside the project list opens only when stat_paths finds the file', T, async () => {
  const m = await mount({ path: 'docs/a.md' }, {
    files: { 'docs/a.md': 'x' },
    overrides: { stat_paths: (a) => a.paths.map((p) => p === 'docs/new.md') },
  })
  const md = m.one((n) => hasClass(n, 'markdown-output'))
  const target = (href) => ({ closest: (sel) => (sel === 'a' ? { getAttribute: () => href } : null) })
  await m.click(md, { target: target('new.md') })
  await m.click(md, { target: target('gone.md') })
  assert.deepEqual(m.calls('stat_paths').map((c) => c.args.paths), [['docs/new.md'], ['docs/gone.md']])
  assert.deepEqual(m.emitted, [['open-file', 'docs/new.md', null]])
  m.unmount()
})

test('markdown: the Contents button shows above a document with headings while the column is closed', T, async () => {
  const m = await mount({ path: 'a.md' }, { files: { 'a.md': '# One\n\n## Two' } })
  assert.ok(m.button(M_OUTLINE.show))
  await m.click(m.button(L.raw))
  assert.equal(m.button(M_OUTLINE.show), null)
  m.unmount()
  const flat = await mount({ path: 'b.md' }, { files: { 'b.md': 'no headings' } })
  assert.equal(flat.button(M_OUTLINE.show), null)
  flat.unmount()
})

// ── HTML ────────────────────────────────────────────────────────────────────

test('html: preview is one sandboxed iframe over a per-segment asset URL, refreshed on reload and after save', T, async () => {
  const m = await mount({ path: 'site/index.html' }, { files: { 'site/index.html': '<p>hi</p>' } })
  const frames = () => m.byTag('iframe')
  assert.equal(frames().length, 1)
  const f = frames()[0]
  assert.equal(f.attrs.sandbox, '', 'a file on disk opens with scripts and forms off')
  assert.equal(f.attrs.title, L.htmlPreview)
  assert.match(f.attrs.src, /^http:\/\/asset\.localhost\/\/repo\/site\/index\.html\?v=\d+$/)
  assert.equal(m.button(L.searchInFile), null, 'no search over an iframe')
  assert.equal(m.button(L.largerFont), null, 'no font size over an iframe')
  const first = f.attrs.src
  await m.click(m.button(L.reloadFromDisk))
  const second = frames()[0].attrs.src
  assert.notEqual(second, first, 'reload re-points the iframe')
  await m.click(m.button(L.editFile))
  const area = m.byTag('textarea')[0]
  await m.type(area, '<p>new</p>')
  await m.click(m.button(COMMON.save))
  await m.click(m.button(L.preview))
  assert.notEqual(frames()[0].attrs.src, second, 'save re-points the iframe')
  await m.click(m.button(L.raw))
  assert.equal(frames().length, 0)
  assert.equal(m.rows().length, 1)
  assert.ok(m.button(L.searchInFile))
  m.unmount()
})

test('html: "Run scripts" reopens the frame with scripts for this file; a reload or another file locks it again', T, async () => {
  const m = await mount({ path: 'a.html' }, { files: { 'a.html': '<p>a</p>', 'b.html': '<p>b</p>' } })
  const sandbox = () => m.byTag('iframe').map((f) => f.attrs.sandbox)
  assert.deepEqual(sandbox(), [''])
  assert.ok(m.text().includes(L.scriptsOff))
  await m.click(m.button(L.runScripts))
  assert.deepEqual(sandbox(), ['allow-scripts allow-forms allow-modals'])
  assert.equal(m.button(L.runScripts), null, 'the bar goes once scripts run')
  await m.click(m.button(L.reloadFromDisk))
  assert.deepEqual(sandbox(), [''], 'a reload locks again')
  await m.click(m.button(L.runScripts))
  await m.open({ path: 'b.html' })
  assert.deepEqual(sandbox(), [''], 'another file opens locked')
  assert.ok(m.button(L.runScripts))
  m.unmount()
})

// ── CSV / TSV ───────────────────────────────────────────────────────────────

const cells = (tr) => tr.children.filter((c) => c.tagName === 'TH' || c.tagName === 'TD').map((c) => textOf(c))

test('csv: header row, numbered rows, quoted fields and CRLF', T, async () => {
  const m = await mount({ path: 'data.csv' }, { files: { 'data.csv': 'name,note\r\n"Smith, J","said ""hi"""\r\nLee,"two\nlines"\r\n' } })
  const trs = m.byTag('tr')
  assert.equal(trs.length, 3)
  assert.deepEqual(cells(trs[0]), ['', 'name', 'note'])
  assert.deepEqual(cells(trs[1]), ['1', 'Smith, J', 'said "hi"'])
  assert.deepEqual(cells(trs[2]), ['2', 'Lee', 'two\nlines'].map((s) => s.replace(/\s+/g, ' ')))
  m.unmount()
})

test('csv: a .tsv splits on tabs; an empty file shows the notice', T, async () => {
  const m = await mount({ path: 'data.tsv' }, { files: { 'data.tsv': 'a\tb,c\n1\t2' } })
  assert.deepEqual(cells(m.byTag('tr')[0]), ['', 'a', 'b,c'])
  assert.deepEqual(cells(m.byTag('tr')[1]), ['1', '1', '2'])
  m.unmount()
  const empty = await mount({ path: 'empty.csv' }, { files: { 'empty.csv': '' } })
  assert.match(empty.text(), new RegExp(L.csvEmpty.replace(/\./g, '\\.')))
  assert.equal(empty.byTag('table').length, 0)
  empty.unmount()
})

// ── Image / compare ─────────────────────────────────────────────────────────

test('image: <img> over the asset URL; zoom buttons and reset; zoom resets on the next file; compare needs canCompare', T, async () => {
  const m = await mount({ path: 'img/a.png' })
  const img = () => m.byTag('img')[0]
  assert.match(img().attrs.src, /^http:\/\/asset\.localhost\/%2Frepo%2Fimg%2Fa\.png\?v=\d+$/)
  assert.equal(img().attrs.alt, 'img/a.png')
  const pct = () => textOf(m.button(L.resetZoom))
  assert.equal(pct(), '100%')
  await m.click(m.button(L.zoomIn))
  assert.equal(pct(), '125%')
  await m.click(m.button(L.zoomOut))
  await m.click(m.button(L.zoomOut))
  assert.equal(pct(), '80%')
  await m.click(m.button(L.resetZoom))
  assert.equal(pct(), '100%')
  await m.click(m.button(L.zoomIn))
  assert.equal(img().style.cursor, 'grab', 'zoomed in: the image can be dragged')
  assert.equal(img().style.maxWidth, '100%', 'no natural size yet: CSS fit')
  await m.open({ path: 'img/b.jpg' })
  assert.equal(pct(), '100%', 'a new file resets the zoom')
  assert.match(img().attrs.src, /b\.jpg\?v=/)
  assert.equal(m.button(COMPARE_IMAGE), null)
  await m.open({ canCompare: true })
  assert.ok(m.button(COMPARE_IMAGE))
  assert.equal(m.button(L.searchInFile), null)
  m.unmount()
})

test('image: once loaded the <img> gets its fit size and double-click zooms to 200%', T, async () => {
  const m = await mount({ path: 'img/a.png' })
  const img = () => m.byTag('img')[0]
  dispatch(img(), 'load', { target: { naturalWidth: 400, naturalHeight: 300 } })
  await settle()
  // No layout in the element tree: the box width stays 0, so the CSS fit stays.
  assert.equal(img().style.maxWidth, '100%')
  dispatch(img(), 'dblclick', { clientX: 0, clientY: 0 })
  await settle()
  assert.equal(textOf(m.button(L.resetZoom)), '200%')
  assert.equal(img().style.cursor, 'grab')
  dispatch(img(), 'dblclick', { clientX: 0, clientY: 0 })
  await settle()
  assert.equal(textOf(m.button(L.resetZoom)), '100%')
  m.unmount()
})

// ── PDF ─────────────────────────────────────────────────────────────────────

test('pdf: pages render to canvases with a text layer each; zoom re-renders at the new scale', T, async () => {
  const m = await mount({ path: 'doc/a.pdf' })
  await m.until(() => globalThis.__fakePdf.textLayers === 2, 'both pages rendered')
  assert.equal(fetched.length, 1)
  assert.match(fetched[0], /^http:\/\/asset\.localhost\/%2Frepo%2Fdoc%2Fa\.pdf\?v=\d+$/)
  assert.equal(m.byTag('canvas').length, 2)
  assert.equal(m.all((n) => hasClass(n, 'textLayer')).length, 2)
  assert.deepEqual(globalThis.__fakePdf.renders, [{ page: 1, scale: 1 }, { page: 2, scale: 1 }])
  assert.equal(globalThis.__fakePdf.textLayers, 2)
  assert.equal(m.byTag('canvas')[0].style.width, '100px')
  await m.click(m.button(L.zoomIn))
  await m.until(() => globalThis.__fakePdf.renders.length === 4, 're-rendered at the new zoom')
  assert.deepEqual(globalThis.__fakePdf.renders.slice(2), [{ page: 1, scale: 1.25 }, { page: 2, scale: 1.25 }])
  assert.equal(m.byTag('canvas')[0].style.width, '125px')
  assert.equal(m.calls('read_project_file').length, 0)
  assert.equal(m.one((n) => n.attrs?.title === L.pdfPreview) !== null, true)
  await m.open({ path: 'doc/b.pdf' })
  await m.until(() => globalThis.__fakePdf.renders.length === 6, 'the next PDF rendered')
  assert.equal(textOf(m.button(L.resetZoom)), '100%', 'a new PDF opens at 100%')
  assert.equal(fetched.length, 2)
  assert.deepEqual(globalThis.__fakePdf.renders.slice(-2), [{ page: 1, scale: 1 }, { page: 2, scale: 1 }])
  m.unmount()
})

test('pdf: a document pdf.js cannot parse shows its message', T, async () => {
  const m = await mount({ path: 'doc/bad.pdf' }, {})
  globalThis.__fakePdf.fail = 'Invalid PDF structure.'
  await m.open({ path: 'doc/bad2.pdf' })
  await m.until(() => /Invalid PDF/.test(m.text()), 'the parse error shown')
  assert.equal(m.byTag('canvas').length, 0)
  assert.match(m.text(), /Error: Invalid PDF structure\./)
  m.unmount()
})

// ── Video / audio ───────────────────────────────────────────────────────────

test('media: <video controls> and <audio controls> over the asset URL', T, async () => {
  const m = await mount({ path: 'clip.mp4' })
  const video = m.byTag('video')[0]
  assert.ok(video)
  assert.equal(video.attrs.controls, '')
  assert.match(video.attrs.src, /%2Frepo%2Fclip\.mp4\?v=\d+$/)
  await m.open({ path: 'song.mp3' })
  assert.equal(m.byTag('video').length, 0)
  const audio = m.byTag('audio')[0]
  assert.equal(audio.attrs.controls, '')
  assert.match(audio.attrs.src, /%2Frepo%2Fsong\.mp3\?v=\d+$/)
  assert.equal(m.button(L.zoomIn), null)
  m.unmount()
})

// ── Fallback / error / too large ────────────────────────────────────────────

test('fallback: a .docx shows the notice; Open and Reveal call plugin-opener with the absolute path', T, async () => {
  for (const path of ['docs/spec.docx', 'dist/app.zip']) {
    const m = await mount({ path })
    assert.match(m.text(), new RegExp(`${L.previewNotAvailable}.*${L.previewNotAvailableHint.replace(/[.']/g, '.')}`))
    assert.equal(m.calls('read_project_file').length, 0)
    await m.click(m.button(L.openInDefaultApp))
    await m.click(m.button(L.revealInFolder))
    assert.deepEqual(openerCalls(m), [
      ['plugin:opener|open_path', `${PROJECT}/${path}`],
      ['plugin:opener|reveal_item_in_dir', [`${PROJECT}/${path}`]],
    ])
    m.unmount()
  }
})

test('error: a binary read error shows the message and the same two buttons', T, async () => {
  const m = await mount({ path: 'bin/blob' }, { files: { 'bin/blob': new Error('Binary file — cannot preview') } })
  assert.match(m.text(), new RegExp(`${L.couldNotOpen}Binary file — cannot preview`))
  assert.equal(m.rows().length, 0)
  await m.click(m.button(L.openInDefaultApp))
  await m.click(m.button(L.revealInFolder))
  assert.deepEqual(m.tauri.calls.filter((c) => c.cmd.startsWith('plugin:opener|')).map((c) => c.cmd), ['plugin:opener|open_path', 'plugin:opener|reveal_item_in_dir'])
  assert.equal(m.button(L.editFile), null)
  m.unmount()
})

test('too large: no partial text; Open in VS Code and Reveal; an HTML preview still shows its iframe', T, async () => {
  // Past 1 GiB: a smaller cut file opens in the large-text view (fileViewerLargeRuntime.test.mjs).
  const m = await mount({ path: 'logs/big.log' }, { files: { 'logs/big.log': { content: 'partial', truncated: true, size: 2 ** 31 } } })
  assert.equal(m.rows().length, 0)
  assert.match(m.text(), new RegExp(`${L.tooLarge}`))
  assert.ok(!m.text().includes('partial'))
  assert.equal(m.button(L.editFile), null)
  await m.click(m.button(L.openInVscode))
  await m.click(m.button(L.revealInFolder))
  assert.deepEqual(m.calls('open_in_vscode').map((c) => c.args), [{ path: `${PROJECT}/logs/big.log`, file: null }])
  assert.equal(m.calls('plugin:opener|reveal_item_in_dir').length, 1)
  m.unmount()
  const html = await mount({ path: 'big.html' }, { files: { 'big.html': { content: '<p>', truncated: true, size: 2 ** 31 } } })
  assert.equal(html.byTag('iframe').length, 1)
  await html.click(html.button(L.raw))
  assert.match(html.text(), new RegExp(L.tooLarge))
  html.unmount()
})

// ── Host API ────────────────────────────────────────────────────────────────

test('host API: the exposed onOpenInApp / onRevealInFolder call plugin-opener for the open file', T, async () => {
  const m = await mount({ path: 'src/a.ts' }, { files: { 'src/a.ts': 'x' } })
  m.viewer.value.onOpenInApp()
  m.viewer.value.onRevealInFolder()
  await settle()
  assert.deepEqual(openerCalls(m), [
    ['plugin:opener|open_path', '/repo/src/a.ts'],
    ['plugin:opener|reveal_item_in_dir', ['/repo/src/a.ts']],
  ])
  m.unmount()
})
