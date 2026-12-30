// Unit tests for lib/trashTabs.ts (Trash screen tabs by data kind).
// Run: node --test src/lib/__tests__/
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  TRASH_TABS,
  filterTrashItems,
  itemsOfTab,
  kindsOfItems,
  nonEmptyTabs,
  parseTrashTab,
  purgeNotices,
  purgeTargets,
  purgeTrash,
  sessionsTabCount,
  sortTrashItems,
  tabCounts,
  tabOfKind,
  tabsTotal,
} from '../trashTabs.ts'
import { filterTrash, groupTrash } from '../trash.ts'

function item(id, kind, extra = {}) {
  return {
    kind,
    id,
    name: id,
    project_id: null,
    project_name: null,
    deleted_at: '2026-01-01T00:00:00Z',
    created_at: '2026-01-01T00:00:00Z',
    detail: null,
    ...extra,
  }
}

test('tabs: sessions first, then the three kind tabs', () => {
  assert.deepEqual([...TRASH_TABS], ['sessions', 'notes', 'schedules', 'config'])
})

test('tabOfKind: note/schedule have their tab, every other kind (even unknown) goes to config', () => {
  assert.equal(tabOfKind('note'), 'notes')
  assert.equal(tabOfKind('schedule'), 'schedules')
  // 'thread': a kind of the removed Threads module.
  for (const kind of ['mcp_server', 'vps_server', 'response_style', 'session_flag', 'repo', 'thread', 'brand_new', 'constructor', '']) {
    assert.equal(tabOfKind(kind), 'config', kind)
  }
})

test('parseTrashTab: a stored tab is kept, anything else falls back to the first tab', () => {
  for (const tab of TRASH_TABS) assert.equal(parseTrashTab(tab), tab)
  for (const junk of [null, undefined, '', 'Notes', 'trash', '"notes"', 'toString']) assert.equal(parseTrashTab(junk), 'sessions')
  // The Threads tab a user had open before Threads was removed.
  assert.equal(parseTrashTab('threads'), 'sessions')
})

test('itemsOfTab keeps only the items listed in that tab', () => {
  const items = [item('a', 'note'), item('b', 'repo'), item('c', 'unknown_kind'), item('d', 'thread')]
  assert.deepEqual(itemsOfTab(items, 'notes').map((i) => i.id), ['a'])
  assert.deepEqual(itemsOfTab(items, 'config').map((i) => i.id), ['b', 'c', 'd'])
  assert.deepEqual(itemsOfTab(items, 'schedules'), [])
})

test('filterTrashItems: name match ignoring case and accents; config also matches the kind label', () => {
  const items = [item('n1', 'note', { name: 'Ghi chú Đẹp' }), item('r1', 'repo', { name: 'alpha' }), item('s1', 'note', { name: 'Other' })]
  const labelOf = (kind) => ({ repo: 'Repository', note: 'Note' })[kind] ?? kind
  assert.deepEqual(filterTrashItems(items, '  ', labelOf), items)
  assert.deepEqual(filterTrashItems(items, 'dep', labelOf).map((i) => i.id), ['n1'])
  assert.deepEqual(filterTrashItems(items, 'GHI CHU', labelOf).map((i) => i.id), ['n1'])
  // "repos" matches the config item by its kind label; "note" does not match notes by label (only config does).
  assert.deepEqual(filterTrashItems(items, 'repos', labelOf).map((i) => i.id), ['r1'])
  assert.deepEqual(filterTrashItems(items, 'note', labelOf).map((i) => i.id), [])
})

test('sortTrashItems: 4 sort modes, ties by id, input untouched', () => {
  const items = [
    item('b', 'note', { deleted_at: '2026-03-01T00:00:00Z', created_at: '2026-01-02T00:00:00Z' }),
    item('a', 'note', { deleted_at: '2026-03-01T00:00:00Z', created_at: '2026-01-03T00:00:00Z' }),
    item('c', 'repo', { deleted_at: '2026-02-01T00:00:00Z', created_at: '2026-01-01T00:00:00Z' }),
  ]
  const ids = (sort) => sortTrashItems(items, sort).map((i) => i.id)
  assert.deepEqual(ids('deleted-desc'), ['a', 'b', 'c'])
  assert.deepEqual(ids('deleted-asc'), ['c', 'a', 'b'])
  assert.deepEqual(ids('created-desc'), ['a', 'b', 'c'])
  assert.deepEqual(ids('created-asc'), ['c', 'b', 'a'])
  assert.deepEqual(items.map((i) => i.id), ['b', 'a', 'c'])
})

function listing() {
  const project = (id, extra = {}) => ({ id, name: id.toUpperCase(), path: `/${id}`, created_at: '2026-01-01T00:00:00Z', deleted_at: null, ...extra })
  const run = (id, project_id, extra = {}) => ({
    id, project_id, title: id, run_type: 'session', ref_number: null, status: 'completed', engine: 'claude', model: null,
    created_at: '2026-01-01T00:00:00Z', deleted_at: '2026-01-05T00:00:00Z', conductor_run_id: null, worker_count: 0, ...extra,
  })
  return {
    projects: [project('p1'), project('p2', { deleted_at: '2026-01-04T00:00:00Z' })],
    runs: [
      run('alpha', 'p1'),
      run('beta', 'p1'),
      run('gamma', 'p2', { deleted_at: null }),
      run('alpha-2', 'p2', { deleted_at: null }),
    ],
  }
}

test('sessionsTabCount: sessions + trashed projects; while searching, matched rows + trashed projects of matched blocks', () => {
  const groups = groupTrash(listing(), 'deleted-desc')
  const noQuery = filterTrash(groups, '', (r) => r.title)
  assert.equal(sessionsTabCount(groups, noQuery, false), 5) // 4 sessions + 1 trashed project
  const searched = filterTrash(groups, 'alpha', (r) => r.title)
  assert.equal(sessionsTabCount(groups, searched, true), 3) // alpha + alpha-2 + trashed p2
  assert.equal(sessionsTabCount(groups, filterTrash(groups, 'zzz', (r) => r.title), true), 0)
})

test('tabCounts: per-tab numbers; a failed source counts as null', () => {
  const items = [item('a', 'note'), item('b', 'note'), item('c', 'repo'), item('d', 'mystery')]
  assert.deepEqual(tabCounts({ sessions: 3, items }), { sessions: 3, notes: 2, schedules: 0, config: 2 })
  assert.deepEqual(tabCounts({ sessions: null, items }), { sessions: null, notes: 2, schedules: 0, config: 2 })
  assert.deepEqual(tabCounts({ sessions: 1, items: null }), { sessions: 1, notes: null, schedules: null, config: null })
})

test('tabsTotal sums the known counts; nonEmptyTabs lists the tabs with something in them, in tab order', () => {
  const counts = { sessions: 4, notes: null, schedules: 1, config: 2 }
  assert.equal(tabsTotal(counts), 7)
  assert.deepEqual(nonEmptyTabs(counts), ['sessions', 'schedules', 'config'])
  assert.equal(tabsTotal({ sessions: null, notes: null, schedules: null, config: null }), 0)
})

test('kindsOfItems: distinct kinds, first seen first', () => {
  const items = [item('a', 'repo'), item('b', 'note'), item('c', 'repo'), item('d', 'vps_server')]
  assert.deepEqual(kindsOfItems(items), ['repo', 'note', 'vps_server'])
  assert.deepEqual(kindsOfItems([]), [])
})

test('purgeTargets: one tab takes only its blocks or kinds; the confirm count comes from the same lists', () => {
  const groups = groupTrash(listing(), 'deleted-desc')
  const items = [item('a', 'note'), item('b', 'repo'), item('c', 'vps_server'), item('d', 'note')]
  const sessions = purgeTargets('sessions', { groups, items })
  assert.equal(sessions.groups, groups)
  assert.deepEqual(sessions.kinds, [])
  assert.deepEqual(sessions.counts, { sessions: 5, notes: 0, schedules: 0, config: 0 })
  const config = purgeTargets('config', { groups, items })
  assert.deepEqual(config.groups, [])
  assert.deepEqual(config.kinds, ['repo', 'vps_server'])
  assert.deepEqual(config.counts, { sessions: 0, notes: 0, schedules: 0, config: 2 })
  assert.deepEqual(config.skipped, [])
})

test('purgeTargets all: a source that failed to load is skipped and named, the other still goes', () => {
  const groups = groupTrash(listing(), 'deleted-desc')
  const items = [item('a', 'note'), item('b', 'repo')]
  const noItems = purgeTargets('all', { groups, items: null })
  assert.equal(noItems.groups, groups)
  assert.deepEqual(noItems.kinds, [])
  assert.deepEqual(noItems.skipped, ['notes', 'schedules', 'config'])
  const noSessions = purgeTargets('all', { groups: null, items })
  assert.deepEqual(noSessions.groups, [])
  assert.deepEqual(noSessions.kinds, ['note', 'repo'])
  assert.deepEqual(noSessions.skipped, ['sessions'])
  assert.deepEqual(nonEmptyTabs(noSessions.counts), ['notes', 'config'])
  assert.deepEqual(purgeTargets('all', { groups, items }).skipped, [])
})

test('purgeTrash: a failing kind keeps the leftovers of the sessions and of the other kinds', async () => {
  const calls = []
  const purgers = {
    groups: async (g) => { calls.push(`groups:${g.length}`); return ['/t/run1.jsonl'] },
    kind: async (kind) => {
      calls.push(kind)
      if (kind === 'repo') throw 'repo purge failed'
      return { leftovers: kind === 'note' ? ['/n/a.md'] : [], errors: [] }
    },
  }
  const report = await purgeTrash({ groups: [{}, {}], kinds: ['repo', 'note', 'schedule'] }, purgers)
  assert.deepEqual(calls, ['groups:2', 'repo', 'note', 'schedule'])
  assert.deepEqual(report, { transcripts: ['/t/run1.jsonl'], files: ['/n/a.md'], errors: ['repo purge failed'] })
})

test('purgeTrash: failing sessions do not stop the kinds; no groups means no session call', async () => {
  const failing = { groups: async () => { throw new Error('db locked') }, kind: async () => ({ leftovers: ['/x'], errors: [] }) }
  assert.deepEqual(await purgeTrash({ groups: [{}], kinds: ['note'] }, failing), { transcripts: [], files: ['/x'], errors: ['Error: db locked'] })
  let called = false
  const spy = { groups: async () => { called = true; return [] }, kind: async () => ({ leftovers: [], errors: [] }) }
  await purgeTrash({ groups: [], kinds: [] }, spy)
  assert.equal(called, false)
})

test('purgeTrash: per-item errors of a kind purge are reported, not dropped', async () => {
  const purgers = {
    groups: async () => [],
    kind: async (kind) => (kind === 'note' ? { leftovers: ['/n/b.md'], errors: ['note n2: locked'] } : { leftovers: [], errors: [] }),
  }
  const report = await purgeTrash({ groups: [], kinds: ['note', 'repo'] }, purgers)
  assert.deepEqual(report, { transcripts: [], files: ['/n/b.md'], errors: ['note n2: locked'] })
  assert.notDeepEqual(purgeNotices(report), [{ type: 'done' }])
})

test('purgeNotices: "done" only when nothing failed, stayed on disk or was skipped', () => {
  const clean = { transcripts: [], files: [], errors: [] }
  assert.deepEqual(purgeNotices(clean), [{ type: 'done' }])
  assert.deepEqual(purgeNotices(clean, ['sessions']), [{ type: 'skipped', tabs: ['sessions'], afterErrors: false }])
  assert.deepEqual(purgeNotices({ transcripts: ['/t'], files: [], errors: [] }), [{ type: 'leftovers', paths: ['/t'], transcriptsOnly: true }])
  assert.deepEqual(purgeNotices({ transcripts: ['/t'], files: ['/f'], errors: ['boom', 'bang'] }, ['notes']), [
    { type: 'error', text: 'boom\nbang' },
    { type: 'leftovers', paths: ['/t', '/f'], transcriptsOnly: false },
    { type: 'skipped', tabs: ['notes'], afterErrors: true },
  ])
})

test('purgeNotices: skipped tabs after a failed step do not claim the rest was emptied', () => {
  const failed = { transcripts: [], files: [], errors: ['database is locked'] }
  assert.deepEqual(purgeNotices(failed, ['notes', 'schedules']), [
    { type: 'error', text: 'database is locked' },
    { type: 'skipped', tabs: ['notes', 'schedules'], afterErrors: true },
  ])
  const leftoversOnly = { transcripts: [], files: ['/f'], errors: [] }
  assert.deepEqual(purgeNotices(leftoversOnly, ['notes']).at(-1), { type: 'skipped', tabs: ['notes'], afterErrors: false })
})

test('purgeNotices: identical error lines are merged with a count, in first-seen order', () => {
  const errors = [...Array(40).fill('database is locked'), 'disk full', 'database is locked']
  const [notice] = purgeNotices({ transcripts: [], files: [], errors })
  assert.deepEqual(notice, { type: 'error', text: 'database is locked (×41)\ndisk full' })
})
