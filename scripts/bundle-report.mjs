#!/usr/bin/env node
/**
 * Initial JS of each window kind of a Vite build, raw and gzip bytes.
 *
 * Every window loads `index.html`; a pop-out then renders one view. A window's
 * initial JS is the entry chunk plus everything it imports statically (what
 * `modulepreload` fetches), plus the static closure of the view it shows, when
 * that view is a chunk of its own. Dynamic imports are left out: they load
 * later. When views are bundled into the entry (no manifest key), every row
 * equals the entry, so the same code measures a build before and after a split.
 *
 * Build with a manifest first: `pnpm exec vite build --manifest --outDir <dir>`.
 *
 * Usage: node scripts/bundle-report.mjs <distDir> [<beforeDistDir>]
 *   one dir  → a table of that build;
 *   two dirs → before / after columns and the after / before ratio of raw bytes.
 */
import { readFileSync, realpathSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { gzipSync } from 'node:zlib'

export const WINDOWS = [
  { id: 'main (index.html only)', entry: 'index.html', views: [] },
  { id: 'main + RunView / session pop-out', entry: 'index.html', views: ['src/views/RunView.vue'] },
  { id: 'permission', entry: 'index.html', views: ['src/views/PermissionWindow.vue'] },
  { id: 'file viewer', entry: 'index.html', views: ['src/views/FileViewerWindow.vue'] },
  { id: 'settings window', entry: 'index.html', views: ['src/views/SettingsWindow.vue'] },
  { id: 'stats window', entry: 'index.html', views: ['src/views/StatsWindow.vue'] },
  { id: 'controller (phone)', entry: 'controller.html', views: [] },
]

// A warning string in pdf.js's main library: found whether pdf.js has a chunk
// of its own or sits inside the entry (where no manifest key names it).
export const PDFJS_MARKER = 'Setting up fake worker'

/** Manifest keys reachable from `keys` through static imports. Unknown keys are skipped. */
export function staticClosure(manifest, keys) {
  const seen = new Set()
  const stack = [...keys].reverse()
  while (stack.length > 0) {
    const key = stack.pop()
    if (seen.has(key) || !manifest[key]) continue
    seen.add(key)
    stack.push(...[...(manifest[key].imports ?? [])].reverse())
  }
  return [...seen]
}

/** The JS files a window loads before it can render. */
export function windowFiles(manifest, win) {
  const files = staticClosure(manifest, [win.entry, ...win.views]).map((key) => manifest[key].file)
  return [...new Set(files)].filter((file) => /\.m?js$/.test(file))
}

/** Summed raw and gzip bytes of `files`, and whether one of them is pdf.js. */
export function measure(files, readBytes) {
  let raw = 0
  let gzip = 0
  let pdfjs = false
  for (const file of files) {
    const bytes = readBytes(file)
    raw += bytes.length
    gzip += gzipSync(bytes).length
    pdfjs ||= bytes.includes(PDFJS_MARKER)
  }
  return { raw, gzip, pdfjs }
}

export function reportRows(manifest, readBytes) {
  return WINDOWS.map((win) => {
    const files = windowFiles(manifest, win)
    return { id: win.id, chunks: files.length, ...measure(files, readBytes) }
  })
}

const yesNo = (flag) => (flag ? 'yes' : 'no')
const percent = (after, before) => (before > 0 ? `${((after / before) * 100).toFixed(1)} %` : '-')

/** A markdown table of `rows`; with `beforeRows`, side by side with the ratio. */
export function renderTable(rows, beforeRows) {
  if (!beforeRows) {
    return [
      '| window | raw B | gzip B | chunks | pdf.js |',
      '|---|---:|---:|---:|---|',
      ...rows.map((r) => `| ${r.id} | ${r.raw} | ${r.gzip} | ${r.chunks} | ${yesNo(r.pdfjs)} |`),
    ].join('\n') + '\n'
  }
  const before = new Map(beforeRows.map((r) => [r.id, r]))
  return [
    '| window | before raw B | after raw B | raw after / before | before gzip B | after gzip B | pdf.js before | pdf.js after |',
    '|---|---:|---:|---:|---:|---:|---|---|',
    ...rows.map((r) => {
      const b = before.get(r.id)
      return `| ${r.id} | ${b.raw} | ${r.raw} | ${percent(r.raw, b.raw)} | ${b.gzip} | ${r.gzip} | ${yesNo(b.pdfjs)} | ${yesNo(r.pdfjs)} |`
    }),
  ].join('\n') + '\n'
}

/** The manifest of a build dir and a reader for its files. */
export function readBuild(distDir) {
  const manifest = JSON.parse(readFileSync(join(distDir, '.vite', 'manifest.json'), 'utf8'))
  return { manifest, readBytes: (file) => readFileSync(join(distDir, file)) }
}

function rowsOf(distDir) {
  const { manifest, readBytes } = readBuild(distDir)
  return reportRows(manifest, readBytes)
}

// realpath on both sides: import.meta.url is already resolved, argv[1] may not be.
if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [after, before] = process.argv.slice(2)
  if (!after) {
    console.error('usage: node scripts/bundle-report.mjs <distDir> [<beforeDistDir>]')
    process.exit(2)
  }
  process.stdout.write(renderTable(rowsOf(after), before ? rowsOf(before) : undefined))
}
