// Pins how views and pdf.js are split out of the entry chunk every window loads
// (source text): routes load their view on first visit, each pop-out loads only
// its own view, pdf.js loads with the first PDF. lazyRouteRuntime /
// lazyPopoutRuntime prove the behaviour; this keeps the wiring, the guards and
// the KeepAlive names in place.
// Run: node --test src/lib/__tests__/lazyLoadWiring.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join, relative, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = fileURLToPath(new URL('../../../', import.meta.url))
const read = (path) => readFileSync(join(ROOT, path), 'utf8')
const squash = (s) => s.replace(/\s+/g, ' ')
const lazy = (view) => `component: () => import('../views/${view}.vue')`

// Route name → view, as before the split (two routes share RunView, two SettingsView).
const ROUTE_VIEWS = {
  library: 'LibraryView', servers: 'ServersView', projects: 'ProjectsView', 'session-search': 'SessionSearchView',
  schedules: 'SchedulesView', trash: 'TrashView', 'pr-inbox': 'PrInboxView', notes: 'NotesView', slack: 'SlackView',
  'project-run': 'RunView', 'project-run-detail': 'RunView', stats: 'StatsView', calendar: 'CalendarView',
  settings: 'SettingsView', 'settings-section': 'SettingsView', running: 'RunningView', board: 'BoardView',
  'github-mentions': 'GithubMentionsView', 'config-health': 'ConfigHealthView',
}
// The guard each gated route keeps (start of its `beforeEnter`).
const ROUTE_GUARDS = {
  'pr-inbox': 'screenGuard(prInboxTarget),', notes: '(to, from) => {', slack: '(to, from) => {',
  stats: '(to, from) => {', calendar: 'screenGuard(calendarTarget) }', settings: 'settingsGuard }',
  'settings-section': 'settingsGuard }',
}
const POPOUT_VIEWS = [
  'FileViewerWindow', 'PermissionWindow', 'ItemWindow', 'SecretNotesWindow', 'SlackThreadsWindow',
  'PrInboxWindow', 'CalendarWindow', 'SettingsWindow', 'StatsWindow',
]

test('router: every route loads its view on first visit, the same view as before', () => {
  const src = read('src/router/index.ts')
  assert.doesNotMatch(src, /from '\.\.\/views\//)
  const flat = squash(src)
  for (const [name, view] of Object.entries(ROUTE_VIEWS)) {
    assert.ok(flat.includes(`name: '${name}', ${lazy(view)}`), name)
  }
  assert.equal(flat.match(/component: /g).length, Object.keys(ROUTE_VIEWS).length)
  assert.equal(new Set(Object.values(ROUTE_VIEWS)).size, 17)
})

test('router: guards, redirects, the feature gate and the catch-all are unchanged', () => {
  const flat = squash(read('src/router/index.ts'))
  for (const [name, guard] of Object.entries(ROUTE_GUARDS)) {
    assert.ok(flat.includes(`name: '${name}', ${lazy(ROUTE_VIEWS[name])}, beforeEnter: ${guard}`), name)
  }
  assert.equal(flat.match(/beforeEnter: /g).length, Object.keys(ROUTE_GUARDS).length)
  for (const redirect of [
    "{ path: '/', redirect: () => { const tabs = useWorkspaceTabsStore() return homePath(tabs.tabs, tabs.recent) } }",
    "{ path: '/session', redirect: () => {",
    "...['/skills', '/rules', '/agents', '/commands', '/import'].map((base) => ({ path: `${base}/:rest(.*)*`, redirect: '/library', })),",
    "{ path: '/mcp', redirect: (to) => mcpLegacyLocation(to.query) },",
    "{ path: '/mcp/new', redirect: () => mcpLegacyLocation({ new: '1' }) },",
    "{ path: '/mcp/:id/edit', redirect: (to) => mcpLegacyLocation({}, String(to.params.id)) },",
    "...editorRedirects('/servers'),",
    "name: 'project-settings', redirect: (to) => ({ path: '/projects', query: projectPageQuery(String(to.params.projectId), to.query.section) }),",
    '{ path: LEGACY_SECRET_NOTES_PATH, redirect: (to) => secretNotesRedirect(to.query) },',
    "{ path: '/processes', redirect: { path: '/running', query: { tab: 'processes' } } },",
    "{ path: '/about', redirect: '/settings/about' },",
  ]) {
    assert.ok(flat.includes(redirect), redirect)
  }
  assert.ok(flat.includes(
    'router.beforeEach(async (to) => { const feature = routeFeature(to.path, NAV_ROUTES) if (feature === undefined) return true return (await useFeaturesStore().isOnAfterLoad(feature)) ? true : FALLBACK_PATH })',
  ))
  assert.match(flat, /CATCH_ALL_ROUTE, \], \}\)/)
})

function sourceFiles(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name)
    if (statSync(path).isDirectory()) sourceFiles(path, out)
    else if (/\.(ts|vue|mjs|js)$/.test(name)) out.push(path)
  }
  return out
}

test('nothing outside src/views/ imports a view statically (it would pull it back into the entry)', () => {
  const skip = [join(ROOT, 'src', 'views') + sep, join(ROOT, 'src', 'lib', '__tests__') + sep]
  const offenders = sourceFiles(join(ROOT, 'src'))
    .filter((path) => !skip.some((dir) => path.startsWith(dir)))
    .filter((path) => /(from|import) ['"](@\/views\/|(\.\.?\/)+views\/)/.test(readFileSync(path, 'utf8')))
    .map((path) => relative(ROOT, path))
  assert.deepEqual(offenders, [])
})

test('AppPopoutHost: each pop-out view is an async component; template and boundaries unchanged', () => {
  const src = read('src/components/app/AppPopoutHost.vue')
  assert.match(src, /^import \{ computed, defineAsyncComponent \} from 'vue'$/m)
  for (const view of POPOUT_VIEWS) {
    assert.ok(src.includes(`const ${view} = defineAsyncComponent(() => import('@/views/${view}.vue'))`), view)
    assert.doesNotMatch(src, new RegExp(`import ${view} from`), view)
  }
  // No errorComponent / onError: a failed chunk goes to the pop-out's ErrorBoundary (one card, one log line).
  assert.doesNotMatch(src, /errorComponent|onError/)
})

test('KeepAlive names: the cached views keep their component names', () => {
  assert.match(read('src/views/ServersView.vue'), /defineOptions\(\{ name: 'ServersView' \}\)/)
  assert.match(read('src/views/SessionSearchView.vue'), /defineOptions\(\{ name: 'SessionSearchView' \}\)/)
})

test('FileViewer: pdf.js loads with the first PDF, through one memoised loader', () => {
  // The viewer's PDF code lives in its PDF renderer's composable; nothing else in
  // the viewer (shell or renderers) touches pdf.js.
  const viewerFiles = ['src/components/FileViewer.vue', ...readdirSync(join(ROOT, 'src/components/fileViewer'), { recursive: true })
    .filter((f) => /\.(vue|ts)$/.test(f)).map((f) => `src/components/fileViewer/${f.split(sep).join('/')}`)]
  for (const file of viewerFiles) {
    const text = read(file)
    assert.doesNotMatch(text, /^import .*from 'pdfjs-dist/m, file)
    assert.doesNotMatch(text, /pdf\.worker|GlobalWorkerOptions|pdfjsLib/, file)
    if (file !== 'src/components/fileViewer/usePdf.ts') assert.doesNotMatch(text, /from '@\/lib\/pdfjsLoader'|loadPdfjs\(/, file)
  }
  const src = read('src/components/fileViewer/usePdf.ts')
  assert.match(src, /^import \{ loadPdfjs \} from '@\/lib\/pdfjsLoader'$/m)
  const loadPdf = src.slice(src.indexOf('async function loadPdf('), src.indexOf('async function scheduleRenderPdf('))
  const tryAt = loadPdf.indexOf('try {')
  const loadAt = loadPdf.indexOf('await loadPdfjs()')
  assert.ok(tryAt > 0 && loadAt > tryAt, 'loaded inside the try that shows the PDF error')
  assert.ok(loadAt < loadPdf.indexOf('.getDocument('), 'loaded before getDocument')
  assert.match(src, /new \(await loadPdfjs\(\)\)\.TextLayer\(/)

  const loader = read('src/lib/pdfjsLoader.ts')
  assert.match(loader, /^import PdfWorkerUrl from 'pdfjs-dist\/build\/pdf\.worker\.min\.mjs\?url'$/m)
  assert.doesNotMatch(loader, /^import .*from 'pdfjs-dist'$/m)
  assert.match(loader, /^let pending: Promise<typeof import\('pdfjs-dist'\)> \| null = null$/m)
  assert.match(squash(loader), /pending \?\?= import\('pdfjs-dist'\)\.then\( \(lib\) => \{ lib\.GlobalWorkerOptions\.workerSrc = PdfWorkerUrl; return lib \}, \(e\) => \{ pending = null; throw e \}, \)/)
})

test('bundle-report joins disk paths with node:path, never by string', () => {
  const src = read('scripts/bundle-report.mjs')
  assert.match(src, /import \{ join \} from 'node:path'/)
  assert.doesNotMatch(src, /readFileSync\(`|readFileSync\([^)]*\+ *['"`]\//)
  assert.match(src, /readFileSync\(join\(distDir, '\.vite', 'manifest\.json'\)/)
  assert.match(src, /readFileSync\(join\(distDir, file\)\)/)
})
