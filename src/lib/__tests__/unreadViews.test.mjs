// Unit tests for the unread views of UX-107: the number on each project tab,
// History's "Unread" filter, the palette's "next unread session", marking by hand.
// The rule itself (what counts as unread) is lib/unseenRuns, tested in
// unseenRuns.test.mjs.
// Run: node --test src/lib/__tests__/unreadViews.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const SRC = new URL('../../', import.meta.url).pathname
const read = (file) => readFileSync(SRC + file, 'utf8')
const { filterUnseen, nextUnseenRunId, unseenCountsByProject, unseenRunIds } = await import(SRC + 'lib/unseenRuns.ts')

const live = (runId, o = {}) => ({ runId, status: 'done', permissionQueue: [], ...o })
const sessions = (...list) => new Map(list.map((s) => [s.runId, s]))
const at = (obj) => new Map(Object.entries(obj))
const meta = (obj) => ({ get: (id) => obj[id] })
const perm = { tool_name: 'Bash' }

test('each project counts its own unread sessions, by the common rule', () => {
  const m = {
    a: { project_id: 'p1', status: 'done' },
    b: { project_id: 'p1', status: 'done' },
    c: { project_id: 'p2', status: 'done' },
    run: { project_id: 'p2', status: 'running' },
    ask: { project_id: 'p2', status: 'done' },
    w: { project_id: 'p2', status: 'done', conductor_run_id: 'cond' },
    cond: { project_id: 'p3', status: 'done' },
    busyWorker: { project_id: 'p3', status: 'running', conductor_run_id: 'cond' },
  }
  const unread = at({ a: '1', b: '2', c: '3', run: '4', ask: '5', w: '6', cond: '7' })
  const ids = unseenRunIds(unread, sessions(live('ask', { permissionQueue: [perm] }), live('busyWorker', { status: 'running' })), meta(m))
  const counts = unseenCountsByProject(ids, (id) => m[id]?.project_id)
  assert.deepEqual([...counts].sort(), [['p1', 2], ['p2', 1]])
  assert.equal(counts.get('p3'), undefined, 'a conductor whose worker still runs is not unread yet')
})

test('a run whose project is unknown is not counted', () => {
  assert.equal(unseenCountsByProject(['x'], () => undefined).size, 0)
  assert.equal(unseenCountsByProject([], () => 'p1').size, 0)
})

test('the next unread session is the oldest unread one, in any project', () => {
  const unreadAt = at({ late: '2026-12-03T10:00:00Z', early: '2026-12-01T10:00:00Z', mid: '2026-12-02T10:00:00Z' })
  assert.equal(nextUnseenRunId(['late', 'mid', 'early'], unreadAt), 'early')
  assert.equal(nextUnseenRunId(['late', 'mid', 'early'], unreadAt, 'early'), 'mid', 'the one open now is passed over')
  assert.equal(nextUnseenRunId(['late'], unreadAt, 'late'), null)
  assert.equal(nextUnseenRunId([], unreadAt), null)
})

test('two sessions read at the same instant come in a fixed order', () => {
  const unreadAt = at({ b: 'same', a: 'same' })
  assert.equal(nextUnseenRunId(['b', 'a'], unreadAt), 'a')
})

test('the Unread filter keeps unread rows, and the row open now', () => {
  const runs = [{ id: 'a' }, { id: 'b' }, { id: 'c' }]
  assert.deepEqual(filterUnseen(runs, new Set(['c']), null).map((r) => r.id), ['c'])
  assert.deepEqual(filterUnseen(runs, new Set(['c']), 'a').map((r) => r.id), ['a', 'c'], 'reading it must not pull its row away')
  assert.deepEqual(filterUnseen(runs, new Set(), null), [])
})

test('the backend lists unread runs of every project, and marks a whole project read', () => {
  const lib = read('../src-tauri/src/handlers.rs')
  assert.match(lib, /runs::unread::list_unread_runs,/)
  assert.match(lib, /runs::unread::mark_project_runs_read,/)
  const store = read('stores/unreadRuns.ts')
  assert.match(store, /invoke<UnreadRun\[\]>\('list_unread_runs'\)/)
  assert.match(store, /invoke\('mark_project_runs_read', \{ projectId \}\)/)
  assert.match(store, /listen\('trash:changed'/, 'a trashed or restored run drops out or comes back')
})

test('the tab, the Dock badge and History read unread runs of projects not loaded yet', () => {
  const comp = read('composables/useUnseenRuns.ts')
  assert.match(comp, /runsStore\.runMeta\.get\(id\) \?\? unread\.info\.get\(id\)/)
  assert.match(comp, /unseenCountsByProject\(/)
  const tabs = read('components/WorkspaceTabs.vue')
  assert.match(tabs, /const unreadCounts = useUnseenCounts\(\)/)
  assert.match(tabs, /<CountPill\s+v-if="unreadCounts\.get\(tab\.projectId\)"\s+tone="info"/)
  assert.match(tabs, /t\('misc\.tabs\.unread', \{ n: unreadCounts\.get\(tab\.projectId\) \}/)
  assert.match(read('components/ui/CountPill.vue'), /'border-info bg-info text-info-foreground': tone === 'info'/)
})

test('History has an Unread filter after the flag filter, and "Mark all as read"', () => {
  const rail = read('components/sessions/RunSessionRail.vue')
  assert.match(rail, /<HistoryArchiveFilter \/>\s*<HistoryUnreadFilter \/>/)
  const list = read('components/sessions/useRunHistoryList.ts')
  assert.match(list, /useRunUnreadFilter\(projectId, flagFilteredRuns, currentRunId\)/)
  assert.match(list, /resetOn: \[sessionSearch, flagFilter, archiveView, unreadOnly, projectId\]/)
  const filter = read('components/sessions/useRunUnreadFilter.ts')
  assert.match(filter, /filterUnseen\(runs\.value, unseenIds\.value, currentRunId\.value\)/)
  const button = read('components/sessions/HistoryUnreadFilter.vue')
  assert.match(button, /:aria-pressed="unreadOnly"/)
  assert.match(button, /v-if="unreadOnly && unreadTotal > 0"/)
  assert.match(button, /@click="markAllRead"/)
  assert.match(button, /<Mail class="h-3\.5 w-3\.5" aria-hidden="true" \/>/)
  assert.doesNotMatch(button, /\{\{\s*unreadTotal\s*\}\}/)
  // The header shows a History icon, not the word.
  assert.match(rail, /<History class="h-3\.5 w-3\.5" aria-hidden="true" \/>/)
  assert.doesNotMatch(rail, /\{\{ t\('run\.history'\) \}\}/)
})

test('a row menu and the bulk bar mark sessions read or unread', () => {
  const items = read('components/RunActionItems.vue')
  assert.match(items, /v-if="unread !== undefined"/)
  assert.match(items, /unread \? t\('run\.unread\.markRead'\) : t\('run\.unread\.markUnread'\)/)
  const list = read('components/sessions/useRunHistoryList.ts')
  assert.match(list, /unread: unreadRuns\.isUnread\(run\.id\),/)
  assert.match(list, /toggleUnread: \(\) => \{\s*unreadRuns\.setUnread\(run\.id, !unreadRuns\.isUnread\(run\.id\)\)\.catch/)
  const bar = read('components/sessions/MultiSelectBar.vue')
  assert.match(bar, /@click="bulkUnread\(!anyUnread\)"/)
  assert.match(read('components/sessions/useRunSelection.ts'), /unreadRuns\.setUnread\(run\.id, unread\)/)
})

test('a session marked unread while open stays unread until it is opened again', () => {
  const seen = read('components/sessions/useSeenWhileViewing.ts')
  assert.match(seen, /if \(!id \|\| unread\.isHeld\(id\)\) return/)
  assert.match(seen, /if \(open !== before\) \{\s*if \(before\) unread\.release\(before\)\s*if \(open\) unread\.release\(open\)/)
  assert.match(seen, /onUnmounted\([\s\S]*if \(runId\.value\) unread\.release\(runId\.value\)/)
  const store = read('stores/unreadRuns.ts')
  assert.match(store, /if \(unread\) held\.add\(runId\)/)
})

test('the palette opens the next unread session, or says there is none', () => {
  const pal = read('composables/usePaletteItems.ts')
  assert.match(pal, /id: 'session\.nextUnread'/)
  assert.match(pal, /nextUnseenRunId\(unseenIds\.value, unread\.unreadAt, openRunId\(\)\)/)
  assert.match(pal, /toast\.info\(t\('palette\.noUnread'\)\)/)
  assert.match(pal, /openSession\(id, projectId\)/)
})

test('every new label has an English and a Vietnamese text', () => {
  const json = (lang, ns) => JSON.parse(readFileSync(`${SRC}i18n/locales/${lang}/${ns}.json`, 'utf8'))
  for (const lang of ['en', 'vi']) {
    const run = json(lang, 'run').unread
    for (const k of ['filter', 'markRead', 'markUnread', 'markAllRead', 'empty', 'bulkReadN', 'bulkUnreadN']) assert.ok(run?.[k], `${lang} run.unread.${k}`)
    assert.ok(json(lang, 'misc').tabs.unread, `${lang} misc.tabs.unread`)
    assert.ok(json(lang, 'palette').nextUnread, `${lang} palette.nextUnread`)
    assert.ok(json(lang, 'palette').noUnread, `${lang} palette.noUnread`)
  }
})
