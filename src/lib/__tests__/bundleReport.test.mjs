// Unit tests for scripts/bundle-report.mjs (initial JS per window kind of a Vite build).
// The fixture manifest (./bundleReport/manifest.json) has the shape `vite build --manifest`
// writes: an entry that lazily imports two views, a view that imports the entry back
// (a cycle), and pdf.js reached only through a dynamic import.
// Run: node --test src/lib/__tests__/bundleReport.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { gzipSync } from 'node:zlib'
import {
  PDFJS_MARKER, WINDOWS, staticClosure, windowFiles, measure, reportRows, renderTable, readBuild,
} from '../../../scripts/bundle-report.mjs'

const manifest = JSON.parse(readFileSync(new URL('./bundleReport/manifest.json', import.meta.url), 'utf8'))
const PDFJS_TEXT = 'warn("Setting up fake worker.")'
const CODE = {
  'assets/index-a.js': 'entry();',
  'assets/vue-b.js': 'vue();'.repeat(10),
  'assets/RunView-c.js': 'run();',
  'assets/markdown-d.js': 'markdown();',
  'assets/PermissionWindow-e.js': 'permission();',
  'assets/pdf-f.js': PDFJS_TEXT,
  'assets/controller-g.js': 'phone();',
}
const readBytes = (file) => Buffer.from(CODE[file])

test('the closure follows static imports recursively and ignores dynamic ones', () => {
  assert.deepEqual(staticClosure(manifest, ['index.html']), ['index.html', '_vue-b.js'])
  assert.deepEqual(
    staticClosure(manifest, ['index.html', 'src/views/RunView.vue']).sort(),
    ['_markdown-d.js', '_vue-b.js', 'index.html', 'src/views/RunView.vue'],
  )
})

test('an import cycle (a view importing the entry back) terminates', () => {
  assert.deepEqual(staticClosure(manifest, ['src/views/PermissionWindow.vue']).sort(), ['_vue-b.js', 'index.html', 'src/views/PermissionWindow.vue'])
})

test('a view that is not a manifest key adds nothing (views bundled into the entry)', () => {
  const before = { 'index.html': { file: 'assets/index-all.js', isEntry: true } }
  assert.deepEqual(windowFiles(before, { entry: 'index.html', views: ['src/views/PermissionWindow.vue'] }), ['assets/index-all.js'])
})

test('window files are the JS files of the closure, once each, without CSS', () => {
  assert.deepEqual(windowFiles(manifest, { entry: 'index.html', views: [] }), ['assets/index-a.js', 'assets/vue-b.js'])
})

test('sizes are byte length and gzip length summed per file; pdf.js is found by its text', () => {
  const m = measure(['assets/index-a.js', 'assets/vue-b.js'], readBytes)
  assert.equal(m.raw, 8 + 60)
  assert.equal(m.gzip, gzipSync(CODE['assets/index-a.js']).length + gzipSync(CODE['assets/vue-b.js']).length)
  assert.equal(m.pdfjs, false)
  assert.equal(measure(['assets/pdf-f.js'], readBytes).pdfjs, true)
})

test('one row per window kind; pdf.js is not initial when only dynamically imported', () => {
  const rows = reportRows(manifest, readBytes)
  assert.deepEqual(rows.map((r) => r.id), WINDOWS.map((w) => w.id))
  const byId = Object.fromEntries(rows.map((r) => [r.id, r]))
  assert.equal(byId['main (index.html only)'].raw, 68)
  assert.equal(byId['main + RunView / session pop-out'].raw, 68 + 6 + 11)
  assert.equal(byId['main + RunView / session pop-out'].chunks, 4)
  assert.equal(byId['permission'].raw, 68 + 13)
  // Settings is not a key of this manifest: the window loads the entry only.
  assert.equal(byId['settings window'].raw, 68)
  assert.equal(byId['controller (phone)'].raw, 8 + 60)
  assert.ok(rows.every((r) => r.pdfjs === false))
})

test('the table has one line per window; with a before build it adds the after / before ratio', () => {
  const rows = reportRows(manifest, readBytes)
  const lines = renderTable(rows).trim().split('\n')
  assert.equal(lines.length, 2 + WINDOWS.length)
  assert.match(lines[2], /^\| main \(index\.html only\) \| 68 \| \d+ \| 2 \| no \|$/)
  const before = rows.map((r) => ({ ...r, raw: r.raw * 4, gzip: r.gzip * 2, pdfjs: true }))
  const compared = renderTable(rows, before).trim().split('\n')
  assert.equal(compared.length, 2 + WINDOWS.length)
  assert.match(compared[0], /before raw B \| after raw B \| raw after \/ before/)
  assert.match(compared[2], /^\| main \(index\.html only\) \| 272 \| 68 \| 25\.0 % \| /)
  assert.match(compared[2], /\| yes \| no \|$/)
})

test('readBuild reads <dist>/.vite/manifest.json and the chunk files under <dist>', () => {
  const dist = mkdtempSync(join(tmpdir(), 'bundle-report-'))
  try {
    mkdirSync(join(dist, '.vite'))
    mkdirSync(join(dist, 'assets'))
    writeFileSync(join(dist, '.vite', 'manifest.json'), JSON.stringify(manifest))
    for (const [file, code] of Object.entries(CODE)) writeFileSync(join(dist, file), code)
    const build = readBuild(dist)
    assert.deepEqual(build.manifest, manifest)
    assert.equal(build.readBytes('assets/vue-b.js').length, 60)
    assert.deepEqual(reportRows(build.manifest, build.readBytes), reportRows(manifest, readBytes))
  } finally {
    rmSync(dist, { recursive: true, force: true })
  }
})

test('the pdf.js marker is in the pdf.js the app bundles (an upgrade that drops it fails here)', () => {
  const lib = readFileSync(fileURLToPath(import.meta.resolve('pdfjs-dist')), 'utf8')
  assert.ok(lib.includes(PDFJS_MARKER))
})
