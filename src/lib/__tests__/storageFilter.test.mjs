// Unit tests for lib/storageFilter.ts (Stats › Storage tab: filter, selection, wording ids).
// Run: node --test src/lib/__tests__/storageFilter.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  bucketWindow, selectableIds, selectAllState, toggleAll, toggleGroup, keepSelectable, keptReasons, cleanErrorKey, sameControls, tableIsCurrent, rowPaths, rowFreedBytes,
  BUCKET_SECTION_STARTS, DEFAULT_BUCKET, ROW_PATHS, TIME_BUCKETS,
} from '../storageFilter.ts'

const now = new Date(2026, 11, 2, 15, 30) // 2 Dec 2026, 15:30 local
const agoDate = (days) => { const d = new Date(now); d.setDate(d.getDate() - days); return d }
const ago = (days) => agoDate(days).toISOString()
// A bucket bound: N days ago + 1 ms, so exactly N days old is in the older bucket.
const bound = (days) => new Date(agoDate(days).getTime() + 1).toISOString()
const localIso = (y, m, d) => new Date(y, m - 1, d).toISOString()

test('the default bucket is "over 30 days" and every bucket is offered, "all time" first', () => {
  assert.equal(DEFAULT_BUCKET, 'over_30')
  assert.deepEqual([...TIME_BUCKETS], ['all', 'within_7', 'days_7_15', 'days_15_30', 'over_30', 'custom'])
})

test('the time menu has three sections: all time, the day ranges, custom', () => {
  const sections = [[]]
  for (const b of TIME_BUCKETS) {
    if (BUCKET_SECTION_STARTS.has(b)) sections.push([])
    sections.at(-1).push(b)
  }
  assert.deepEqual(sections, [['all'], ['within_7', 'days_7_15', 'days_15_30', 'over_30'], ['custom']])
})

test('fixed buckets turn into [from, to) windows by age in local days', () => {
  assert.deepEqual(bucketWindow('within_7', now), { from: bound(7), to: null })
  assert.deepEqual(bucketWindow('days_7_15', now), { from: bound(15), to: bound(7) })
  assert.deepEqual(bucketWindow('days_15_30', now), { from: bound(30), to: bound(15) })
  assert.deepEqual(bucketWindow('over_30', now), { from: null, to: bound(30) })
  assert.deepEqual(bucketWindow('all', now), { from: null, to: null })
})

test('adjacent buckets share a bound, so a moment falls in exactly one', () => {
  const windows = ['within_7', 'days_7_15', 'days_15_30', 'over_30'].map((b) => bucketWindow(b, now))
  const holds = (w, iso) => (w.from === null || iso >= w.from) && (w.to === null || iso < w.to)
  for (const at of [ago(0), ago(7), ago(10), ago(15), ago(30), ago(31), ago(400)]) {
    assert.equal(windows.filter((w) => holds(w, at)).length, 1, at)
  }
  // Exactly 7 days old is in "7–15 days"; 1 ms younger is "within 7 days".
  assert.ok(holds(windows[1], ago(7)))
  assert.ok(holds(windows[0], new Date(agoDate(7).getTime() + 1).toISOString()))
  // Exactly 15 / 30 days old is in the older bucket too.
  assert.ok(holds(windows[2], ago(15)))
  assert.ok(holds(windows[3], ago(30)))
})

test('custom covers both picked days whole in local time', () => {
  assert.deepEqual(bucketWindow('custom', now, { from: '2026-11-01', to: '2026-11-03' }), {
    from: localIso(2026, 11, 1),
    to: localIso(2026, 11, 4),
  })
  assert.deepEqual(bucketWindow('custom', now, { from: '2026-11-05', to: '2026-11-05' }), {
    from: localIso(2026, 11, 5),
    to: localIso(2026, 11, 6),
  })
})

test('custom from after to is refused; an empty side is open', () => {
  assert.deepEqual(bucketWindow('custom', now, { from: '2026-11-06', to: '2026-11-05' }), { error: 'order' })
  assert.deepEqual(bucketWindow('custom', now, { from: '', to: '2026-11-05' }), { from: null, to: localIso(2026, 11, 6) })
  assert.deepEqual(bucketWindow('custom', now, { from: '2026-11-05' }), { from: localIso(2026, 11, 5), to: null })
  assert.deepEqual(bucketWindow('custom', now, { from: 'nope', to: null }), { from: null, to: null })
})

const controls = (over = {}) => ({ engine: '', projectId: '', bucket: 'over_30', from: '', to: '', ...over })

test('controls match on engine, project and bucket; custom days only under "custom"', () => {
  assert.ok(sameControls(controls(), controls()))
  assert.ok(sameControls(controls({ from: '2026-11-01' }), controls()))
  assert.ok(!sameControls(controls({ engine: 'claude' }), controls()))
  assert.ok(!sameControls(controls({ projectId: 'p1' }), controls()))
  assert.ok(!sameControls(controls({ bucket: 'custom' }), controls()))
  const custom = controls({ bucket: 'custom', from: '2026-11-01', to: '2026-11-05' })
  assert.ok(sameControls(custom, { ...custom }))
  assert.ok(!sameControls(custom, { ...custom, to: '2026-11-06' }))
})

test('the table can be cleaned from only when it was read with the controls shown now', () => {
  const shown = controls()
  const ok = { controls: controls(), shown, loading: false, loadFailed: false }
  assert.ok(tableIsCurrent(ok))
  assert.ok(!tableIsCurrent({ ...ok, shown: null }))
  assert.ok(!tableIsCurrent({ ...ok, loading: true }))
  assert.ok(!tableIsCurrent({ ...ok, loadFailed: true }))
  // Switched to a custom range the wrong way round: the "over 30 days" table is stale.
  assert.ok(!tableIsCurrent({ ...ok, controls: controls({ bucket: 'custom', from: '2026-12-01', to: '2026-11-01' }) }))
  assert.ok(!tableIsCurrent({ ...ok, controls: controls({ engine: 'codex' }) }))
  const custom = controls({ bucket: 'custom', from: '2026-11-01', to: '2026-11-05' })
  assert.ok(tableIsCurrent({ ...ok, controls: custom, shown: { ...custom } }))
})

const row = (id, enabled = true) => ({ id, enabled, size_bytes: 0, file_count: 0, disabled_reason: null, estimated: false, kept_items: 0, kept_reason: null })
const groups = [
  { id: 'sessions', rows: [row('claude_sessions'), row('codex_sessions')] },
  { id: 'not_linked', rows: [row('claude_unlinked'), row('app_logs', false)] },
  { id: 'shown_only', rows: [row('database')] },
]

test('only enabled rows outside "shown only" are selectable', () => {
  assert.deepEqual(selectableIds(groups), ['claude_sessions', 'codex_sessions', 'claude_unlinked'])
})

test('select-all is none, some or all over the selectable rows', () => {
  const ids = selectableIds(groups)
  assert.equal(selectAllState(ids, []), 'none')
  assert.equal(selectAllState(ids, ['codex_sessions']), 'some')
  assert.equal(selectAllState(ids, ids), 'all')
  // A stale id (now disabled) does not count.
  assert.equal(selectAllState(ids, ['app_logs']), 'none')
  assert.equal(selectAllState([], []), 'none')
})

test('select-all checks every selectable row, then clears them', () => {
  const ids = selectableIds(groups)
  assert.deepEqual(toggleAll(ids, []), ids)
  assert.deepEqual(toggleAll(ids, ['claude_sessions']), ids)
  assert.deepEqual(toggleAll(ids, ids), [])
})

test("a group's checkbox checks its selectable rows, then clears only them", () => {
  const [sessions, notLinked] = groups
  assert.deepEqual(toggleGroup(sessions, ['claude_unlinked']), ['claude_unlinked', 'claude_sessions', 'codex_sessions'])
  assert.deepEqual(toggleGroup(sessions, ['codex_sessions']), ['claude_sessions', 'codex_sessions'])
  assert.deepEqual(toggleGroup(sessions, ['claude_unlinked', 'claude_sessions', 'codex_sessions']), ['claude_unlinked'])
  // A disabled row is never added; the group is "all" without it.
  assert.deepEqual(toggleGroup(notLinked, []), ['claude_unlinked'])
  assert.deepEqual(toggleGroup(notLinked, ['claude_unlinked']), [])
})

test('a rescan drops rows the filter disabled from the selection', () => {
  assert.deepEqual(keepSelectable(['claude_sessions'], ['claude_sessions', 'app_logs']), ['claude_sessions'])
})

test('kept reasons are split, deduped, and unknown ones left out', () => {
  assert.deepEqual(keptReasons('archived,pinned,tree'), ['archived', 'pinned', 'tree'])
  assert.deepEqual(keptReasons('in_use,bogus,in_use'), ['in_use'])
  assert.deepEqual(keptReasons(null), [])
})

test('refusals of the cleanup map to their message keys', () => {
  assert.deepEqual(cleanErrorKey('busy'), { key: 'busy' })
  assert.deepEqual(cleanErrorKey('no_rows'), { key: 'noRows' })
  assert.deepEqual(cleanErrorKey('unknown_row:x'), { key: 'unknownRow', row: 'x' })
  assert.deepEqual(cleanErrorKey('not_cleanable:database'), { key: 'notCleanable', row: 'database' })
  assert.deepEqual(cleanErrorKey('row_disabled:app_logs:no_project'), { key: 'rowDisabled', row: 'app_logs', reason: 'no_project' })
  assert.deepEqual(cleanErrorKey('from is after to'), { key: 'failed', error: 'from is after to' })
})

// Location hints: the backend names where run logs and fetched issue / PR files
// are (`DataRoot::storage_locations`). In the project-folder layout every hint
// and the orphaned-files sentence read as they always did; in the home root
// they name it.
const LEGACY_LOCATIONS = { runs: '<project>/.puppeteer/runs', tasks: '<project>/.puppeteer/tasks', tasks_in_text: '.puppeteer/tasks' }
const HOME_LOCATIONS = { runs: '~/.puppeteer/runs', tasks: '~/.puppeteer/projects/…/tasks', tasks_in_text: '~/.puppeteer/projects/…/tasks' }

test('row paths stay as they were in the project-folder layout and name the home root after the move', () => {
  assert.deepEqual(rowPaths(LEGACY_LOCATIONS), ROW_PATHS)
  assert.equal(ROW_PATHS.orphan_attachments, '<app data>/pastes · <project>/.puppeteer/runs')
  assert.equal(ROW_PATHS.puppeteer_task_orphans, '<project>/.puppeteer/tasks')
  assert.equal(rowPaths(undefined), ROW_PATHS)
  const home = rowPaths(HOME_LOCATIONS)
  assert.equal(home.orphan_attachments, '<app data>/pastes · ~/.puppeteer/runs')
  assert.equal(home.puppeteer_task_orphans, '~/.puppeteer/projects/…/tasks')
  assert.deepEqual({ ...home, orphan_attachments: '', puppeteer_task_orphans: '' }, { ...ROW_PATHS, orphan_attachments: '', puppeteer_task_orphans: '' })
})

test('the orphaned-files description names the location it is given', () => {
  const today = {
    en: 'Issue / PR files under .puppeteer/tasks that no Session points at.',
    vi: 'File Issue / PR trong .puppeteer/tasks mà không Session nào trỏ tới.',
  }
  for (const lang of ['en', 'vi']) {
    const json = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/storageCleanup.json`, import.meta.url), 'utf8'))
    const text = json.selection.row.puppeteer_task_orphans.description
    assert.equal(text.split('{location}').length, 2, lang)
    assert.equal(text.replace('{location}', LEGACY_LOCATIONS.tasks_in_text), today[lang], lang)
    assert.ok(text.replace('{location}', HOME_LOCATIONS.tasks_in_text).includes('~/.puppeteer/projects/…/tasks'), lang)
  }
})

test('the Freed column: what a not-linked row deletes, nothing for Sessions moved to the Trash, "—" while disabled', () => {
  const row = (over) => ({ id: 'x', size_bytes: 500, file_count: 3, enabled: true, disabled_reason: null, estimated: false, kept_items: 0, kept_reason: null, ...over })
  assert.equal(rowFreedBytes('not_linked', row()), 500)
  assert.equal(rowFreedBytes('sessions', row()), 0)
  assert.equal(rowFreedBytes('not_linked', row({ enabled: false, disabled_reason: 'no_project', size_bytes: 0 })), null)
  assert.equal(rowFreedBytes('sessions', row({ enabled: false, disabled_reason: 'no_engine', size_bytes: 0 })), null)
})
