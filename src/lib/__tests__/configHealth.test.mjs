// Unit tests for lib/configHealth.ts (the /health page, popup, badge, fix flow).
// The shared fixture is the one the Rust side serializes against
// (src-tauri/src/config_health/tests.rs), so a shape change breaks both.
// Run: node --test src/lib/__tests__/configHealth.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createI18n } from 'vue-i18n'
import {
  canDismiss, counts, emptyPopup, popupReady, filterByProject, filterBySeverity, fixIssue, groupIssues, healthBadge,
  isIssueResolved, issueKeys, mergePopup, popupCountLine, popupRows, popupTarget, POPUP_SNOOZE_MS, projectIssueCount,
  releaseSnoozed, seenOnPage, SEVERITY_TONE, shouldPopup, takePending,
} from '../configHealth.ts'
import { backendErrorText } from '../backendError.ts'

const fixture = JSON.parse(readFileSync(new URL('./fixtures/config-health.json', import.meta.url), 'utf8'))
const ROOT = fileURLToPath(new URL('../../../', import.meta.url))
const issues = fixture.report.issues
const projects = [{ id: 'p1', name: 'Shop' }, { id: 'p2', name: 'Docs' }]

const issue = (id, severity, projectId, extra = {}) => ({
  id, check: id.split(':')[0], severity, project_id: projectId,
  entity: { kind: 'project', id: projectId ?? 'x', label: 'L' },
  message_key: `configHealth.issue.${id.split(':')[0]}`, params: {}, fix: null, open_target: null, ...extra,
})

// --- Grouping, counts, filter, popup rule ---

test('groupIssues: app-wide group first, then projects by name, unknown names last, order kept', () => {
  const list = [
    issue('a:1', 'error', 'p1'), issue('b:1', 'warn', null), issue('c:1', 'warn', 'gone'),
    issue('d:1', 'info', 'p2'), issue('e:1', 'info', 'p1'),
  ]
  const groups = groupIssues(list, projects)
  assert.deepEqual(groups.map((g) => [g.projectId, g.name]), [[null, null], ['p2', 'Docs'], ['p1', 'Shop'], ['gone', null]])
  assert.deepEqual(groups[2].issues.map((i) => i.id), ['a:1', 'e:1'])
})

test('groupIssues on the shared fixture', () => {
  const groups = groupIssues(issues, projects)
  assert.deepEqual(groups.map((g) => g.projectId), [null, 'p2', 'p1'])
  assert.deepEqual(groups[0].issues.map((i) => i.check), ['style_default_missing', 'dangling_project_ref'])
})

test('counts per severity and the severity filter', () => {
  assert.deepEqual(counts(issues), { error: 1, warn: 2, info: 1 })
  assert.deepEqual(counts([]), { error: 0, warn: 0, info: 0 })
  assert.equal(filterBySeverity(issues, 'all').length, 4)
  assert.deepEqual(filterBySeverity(issues, 'warn').map((i) => i.severity), ['warn', 'warn'])
  assert.deepEqual(filterBySeverity(issues, 'error').map((i) => i.id), ['account_project_pin_missing:p1:claude'])
  assert.equal(filterBySeverity(issues, 'info').length, 1)
})

test('shouldPopup / mergePopup: new ids of any severity from an automatic scan open the popup; a manual scan does not', () => {
  assert.equal(shouldPopup(fixture.changed), true)
  assert.equal(shouldPopup({ ...fixture.changed, manual: true }), false)
  assert.equal(shouldPopup({ ...fixture.changed, new_issue_ids: [] }), false)
  const ids = ['style_default_missing:global', 'dangling_project_ref:old-p']
  assert.deepEqual(mergePopup(emptyPopup(), { manual: false, new_issue_ids: ids }).pending, ids)
  const none = emptyPopup()
  assert.equal(mergePopup(none, { manual: true, new_issue_ids: ids }), none)
})

// --- One popup, each id listed once per session unless a Later releases it, mark_seen once ---

test('mergePopup: same ids again leave it unchanged; a new id joins the open popup', () => {
  const first = mergePopup(emptyPopup(), { manual: false, new_issue_ids: ['e1'] })
  assert.deepEqual(first.pending, ['e1'])
  assert.equal(mergePopup(first, { manual: false, new_issue_ids: ['e1'] }), first)
  const merged = mergePopup(first, { manual: false, new_issue_ids: ['e1', 'e2'] })
  assert.deepEqual(merged.pending, ['e1', 'e2'])
  assert.equal(mergePopup(merged, { manual: true, new_issue_ids: ['e3'] }), merged)
  assert.equal(mergePopup(merged, { manual: false, new_issue_ids: [] }), merged)
})

test('takePending: the ids once, then nothing; taken ids stay out of the popup this session until a Later releases them', () => {
  const open = mergePopup(emptyPopup(), { manual: false, new_issue_ids: ['e1', 'e2'] })
  const closed = takePending(open)
  assert.deepEqual(closed.ids, ['e1', 'e2'])
  assert.deepEqual(closed.next.pending, [])
  assert.deepEqual(takePending(closed.next).ids, [])
  // mark_seen failed: the backend still reports them, the session does not reopen.
  assert.equal(mergePopup(closed.next, { manual: false, new_issue_ids: ['e2'] }), closed.next)
})

test('startup: the first automatic scan opens the popup, its echo event does not add to it', () => {
  const report = fixture.report
  const opened = mergePopup(emptyPopup(), { manual: false, new_issue_ids: report.new_issue_ids })
  assert.deepEqual(opened.pending, ['account_project_pin_missing:p1:claude'])
  assert.equal(mergePopup(opened, fixture.changed), opened)
})

test('popupReady: opens only once a pending issue is loaded, then stays open while scans run', () => {
  const loaded = [issue('a:1', 'error', 'p1')]
  assert.equal(popupReady([], loaded), false)
  // Event first, refresh still running or failed, issue not in the list: never an empty popup.
  assert.equal(popupReady(['a:1'], []), false)
  assert.equal(popupReady(['a:9'], loaded), false)
  assert.equal(popupReady(['a:1'], loaded), true)
  // A new id merged while a row shows keeps it open.
  assert.equal(popupReady(['a:1', 'a:2'], loaded), true)
})

test('popupRows: every pending issue is listed (no cap), grouped by project; an id not loaded is left out', () => {
  const list = [
    issue('a:1', 'error', 'p1'), issue('b:1', 'warn', null), issue('c:1', 'info', 'p2'), issue('d:1', 'warn', 'p1'),
    issue('e:1', 'info', null), issue('f:1', 'warn', 'p2'), issue('g:1', 'error', 'p1'), issue('h:1', 'warn', 'p1'),
  ]
  const pending = ['a:1', 'b:1', 'c:1', 'd:1', 'e:1', 'f:1', 'g:1', 'missing:1']
  const rows = popupRows(pending, list)
  assert.deepEqual(rows.map((i) => i.id), ['a:1', 'b:1', 'c:1', 'd:1', 'e:1', 'f:1', 'g:1'])
  const groups = groupIssues(rows, projects)
  assert.deepEqual(groups.map((g) => g.projectId), [null, 'p2', 'p1'])
  assert.deepEqual(groups[2].issues.map((i) => i.id), ['a:1', 'd:1', 'g:1'])
  assert.deepEqual(popupRows([], list), [])
})

const popupLocale = (lang) => JSON.parse(readFileSync(join(ROOT, `src/i18n/locales/${lang}/configHealth.json`), 'utf8'))

test('SEVERITY_TONE: error → error, warn → warning, info → neutral; every severity has an en and vi label', () => {
  assert.deepEqual(SEVERITY_TONE, { error: 'error', warn: 'warning', info: 'neutral' })
  for (const lang of ['en', 'vi']) {
    for (const s of Object.keys(SEVERITY_TONE)) assert.equal(typeof popupLocale(lang).severity[s], 'string', `${lang} ${s}`)
  }
})

test('popupCountLine: only severities with issues, in error · warn · info order, en singular and plural, vi', () => {
  const i18n = createI18n({
    legacy: false, locale: 'en',
    messages: { en: { configHealth: popupLocale('en') }, vi: { configHealth: popupLocale('vi') } },
  })
  const { t } = i18n.global
  // Same call shape as ConfigHealthPopup.vue.
  const text = (s, n) => t(`configHealth.popup.count.${s}`, { n }, n)
  const rows = (spec) => spec.flatMap(([s, n]) => Array.from({ length: n }, (_, k) => issue(`${s}:${k}`, s, null)))
  assert.equal(popupCountLine(rows([['warn', 3], ['error', 1]]), text), '1 error · 3 warnings')
  assert.equal(popupCountLine(rows([['error', 1], ['warn', 1], ['info', 1]]), text), '1 error · 1 warning · 1 info')
  assert.equal(popupCountLine(rows([['error', 2], ['warn', 2], ['info', 2]]), text), '2 errors · 2 warnings · 2 info')
  assert.equal(popupCountLine(rows([['info', 2]]), text), '2 info')
  assert.equal(popupCountLine([], text), '')
  i18n.global.locale.value = 'vi'
  assert.equal(popupCountLine(rows([['error', 1], ['warn', 3]]), text), '1 lỗi · 3 cảnh báo')
  assert.equal(popupCountLine(rows([['info', 2]]), text), '2 thông tin')
})

test('popupTarget: one non-null project → /health?project=<id>; app-wide, mixed or no row → /health', () => {
  assert.deepEqual(popupTarget([issue('a:1', 'error', 'p1'), issue('b:1', 'warn', 'p1')]), { path: '/health', query: { project: 'p1' } })
  assert.deepEqual(popupTarget([issue('a:1', 'error', null)]), { path: '/health' })
  assert.deepEqual(popupTarget([issue('a:1', 'error', null), issue('b:1', 'warn', 'p1')]), { path: '/health' })
  assert.deepEqual(popupTarget([issue('a:1', 'error', 'p1'), issue('b:1', 'warn', 'p2')]), { path: '/health' })
  assert.deepEqual(popupTarget([]), { path: '/health' })
})

test('Later: the ids stay closed until releaseSnoozed, then the next automatic scan shows them again', () => {
  assert.equal(POPUP_SNOOZE_MS, 4 * 60 * 60 * 1000)
  const open = mergePopup(emptyPopup(), { manual: false, new_issue_ids: ['a', 'b'] })
  const { next: snoozed, ids } = takePending(open)
  assert.deepEqual(ids, ['a', 'b'])
  // Not seen, so every scan still reports them: no reopen during the snooze.
  assert.equal(mergePopup(snoozed, { manual: false, new_issue_ids: ['a', 'b'] }), snoozed)
  const released = releaseSnoozed(snoozed, ids)
  // The release alone opens nothing; it waits for a scan.
  assert.deepEqual(released.pending, [])
  assert.deepEqual(mergePopup(released, { manual: false, new_issue_ids: ['a', 'b'] }).pending, ['a', 'b'])
  // Fixed or dismissed meanwhile: the backend no longer reports it.
  assert.deepEqual(mergePopup(released, { manual: false, new_issue_ids: ['b'] }).pending, ['b'])
  assert.equal(mergePopup(released, { manual: false, new_issue_ids: [] }), released)
  // A manual scan after the release still opens nothing.
  assert.equal(mergePopup(released, { manual: true, new_issue_ids: ['a'] }), released)
  // Restart: the session state starts empty, the startup scan shows them.
  assert.deepEqual(mergePopup(emptyPopup(), { manual: false, new_issue_ids: ['a', 'b'] }).pending, ['a', 'b'])
})

test('Later, then a new issue: the popup opens with only the new one; each snooze releases only its own ids', () => {
  const { next: snoozed } = takePending(mergePopup(emptyPopup(), { manual: false, new_issue_ids: ['a'] }))
  const withNew = mergePopup(snoozed, { manual: false, new_issue_ids: ['a', 'b'] })
  assert.deepEqual(withNew.pending, ['b'])
  assert.deepEqual(withNew.shown, ['a', 'b'])
  // Later again: two timers, each frees its own ids and keeps the other snoozed.
  const { next: both } = takePending(withNew)
  const firstDone = releaseSnoozed(both, ['a'])
  assert.deepEqual(firstDone.shown, ['b'])
  assert.deepEqual(mergePopup(firstDone, { manual: false, new_issue_ids: ['a', 'b'] }).pending, ['a'])
  assert.deepEqual(releaseSnoozed(firstDone, ['b']).shown, [])
})

test('seenOnPage: pending ids on /health are marked seen; other routes or nothing pending are not', () => {
  assert.equal(seenOnPage(['a'], '/health'), true)
  assert.equal(seenOnPage(['a'], '/settings'), false)
  assert.equal(seenOnPage([], '/health'), false)
  // A second batch while still on the page is marked too.
  const first = takePending(mergePopup(emptyPopup(), { manual: false, new_issue_ids: ['a'] })).next
  assert.equal(seenOnPage(first.pending, '/health'), false)
  const second = mergePopup(first, { manual: false, new_issue_ids: ['a', 'b'] })
  assert.equal(seenOnPage(second.pending, '/health'), true)
})

test('popup strings: en and vi hold exactly the popup keys and texts; the old ones are gone', () => {
  const expected = {
    en: {
      title: 'New configuration problems found',
      lead: 'Puppeteer just found the problems below. Runs that use these settings may misbehave or fail.',
      count: { error: '{n} error | {n} errors', warn: '{n} warning | {n} warnings', info: '{n} info | {n} info' },
      handle: 'Resolve',
      later: 'Later',
      laterTitle: 'Remind me again in 4 hours',
      ignore: 'Ignore',
      ignoreTitle: "Don't remind me about these again. They stay on the Config health page.",
    },
    vi: {
      title: 'Phát hiện vấn đề cấu hình mới',
      lead: 'Puppeteer vừa phát hiện các vấn đề dưới đây. Run dùng các cài đặt này có thể chạy sai hoặc lỗi.',
      count: { error: '{n} lỗi | {n} lỗi', warn: '{n} cảnh báo | {n} cảnh báo', info: '{n} thông tin | {n} thông tin' },
      handle: 'Xử lý',
      later: 'Để sau',
      laterTitle: 'Nhắc lại sau 4 giờ',
      ignore: 'Bỏ qua',
      ignoreTitle: 'Không nhắc lại những vấn đề này. Chúng vẫn nằm trong trang Sức khoẻ cấu hình.',
    },
  }
  for (const lang of ['en', 'vi']) assert.deepEqual(popupLocale(lang).popup, expected[lang], lang)
})

// --- Fix flow ---

const plan = (items) => ({ ...fixture.fix_result.applied, items })
const anItem = { kind: 'run', id: 'r1', label: 'R', project_id: 'p1', action: { type: 'clear' }, detail_key: null, params: {} }

function stubs({ preview = async () => plan([anItem]), fix = async () => fixture.fix_result, agree = true, confirmStatus } = {}) {
  const calls = { preview: [], fix: [], confirm: 0 }
  const deps = {
    opLabel: 'Clear',
    preview: async (id) => { calls.preview.push(id); return preview(id) },
    fix: async (id, fp) => { calls.fix.push([id, fp]); return fix(id, fp) },
    // Behaves like useImpactConfirm: empty plan → 'empty'; errors → 'failed' (already toasted).
    confirmImpact: async (opts) => {
      calls.confirm += 1
      if (confirmStatus) return { status: confirmStatus }
      let p
      try { p = await opts.preview() } catch (e) { return { status: 'failed', error: String(e) } }
      if (p.items.length === 0) return { status: 'empty', fingerprint: p.fingerprint }
      if (!agree) return { status: 'cancelled' }
      try { return { status: 'applied', result: await opts.apply(p.fingerprint) } } catch (e) { return { status: 'failed', error: String(e) } }
    },
  }
  return { calls, deps }
}

const withFix = (impact) => issue('account_project_pin_missing:p1:claude', 'error', 'p1', {
  fix: { kind: 'clear_project_account_pin', label_key: 'configHealth.fix.clear_project_account_pin', impact },
})

test('fix without impact calls config_health_fix directly', async () => {
  const { calls, deps } = stubs()
  const out = await fixIssue(withFix(false), deps)
  assert.equal(out.status, 'applied')
  assert.deepEqual(calls.fix, [['account_project_pin_missing:p1:claude', null]])
  assert.equal(calls.confirm, 0)
})

test('fix with impact goes through the impact dialog and applies with its fingerprint', async () => {
  const { calls, deps } = stubs()
  const out = await fixIssue(withFix(true), deps)
  assert.equal(out.status, 'applied')
  assert.equal(calls.confirm, 1)
  assert.deepEqual(calls.fix, [['account_project_pin_missing:p1:claude', fixture.fix_result.applied.fingerprint]])
})

test('fix with impact and an empty plan applies without a dialog, with the empty plan\'s fingerprint', async () => {
  const { calls, deps } = stubs({ preview: async () => plan([]) })
  assert.equal((await fixIssue(withFix(true), deps)).status, 'applied')
  assert.deepEqual(calls.fix, [['account_project_pin_missing:p1:claude', fixture.fix_result.applied.fingerprint]])
})

// The empty plan's fix is refused once (something got linked since the preview); the
// next preview returns `next`.
function racedFix(next, { fixAgain = async () => fixture.fix_result, agree = true } = {}) {
  let previews = 0
  return stubs({
    agree,
    preview: async () => (previews++ === 0 ? plan([]) : next),
    fix: async (id, fp) => {
      if (fp === fixture.fix_result.applied.fingerprint) throw 'impact_changed: the plan changed'
      return fixAgain(id, fp)
    },
  })
}

test('impact_changed on the empty plan\'s fix shows the dialog again with the new plan', async () => {
  const id = 'account_project_pin_missing:p1:claude'
  const { calls, deps } = racedFix({ ...plan([anItem]), fingerprint: 'fp-new' })
  assert.equal((await fixIssue(withFix(true), deps)).status, 'applied')
  assert.equal(calls.confirm, 2)
  assert.deepEqual(calls.fix, [[id, fixture.fix_result.applied.fingerprint], [id, 'fp-new']])
})

test('a second empty plan fixes with its own fingerprint; a second refusal is a plain failure', async () => {
  const id = 'account_project_pin_missing:p1:claude'
  const again = racedFix({ ...plan([]), fingerprint: 'fp-empty-2' })
  assert.equal((await fixIssue(withFix(true), again.deps)).status, 'applied')
  assert.deepEqual(again.calls.fix, [[id, fixture.fix_result.applied.fingerprint], [id, 'fp-empty-2']])

  const twice = racedFix({ ...plan([]), fingerprint: 'fp-empty-2' }, { fixAgain: async () => { throw 'impact_changed: again' } })
  assert.deepEqual(await fixIssue(withFix(true), twice.deps), { status: 'failed', error: 'impact_changed: again', shown: false })
  assert.equal(twice.calls.confirm, 2)
})

test('empty plan: issue_resolved or another error of the fix is no re-run; a cancelled re-run fixes nothing more', async () => {
  const id = 'account_project_pin_missing:p1:claude'
  const gone = stubs({ preview: async () => plan([]), fix: async () => { throw 'issue_resolved: gone' } })
  assert.deepEqual(await fixIssue(withFix(true), gone.deps), { status: 'resolved' })
  assert.equal(gone.calls.confirm, 1)

  const boom = stubs({ preview: async () => plan([]), fix: async () => { throw 'db locked' } })
  assert.deepEqual(await fixIssue(withFix(true), boom.deps), { status: 'failed', error: 'db locked', shown: false })
  assert.equal(boom.calls.confirm, 1)

  const cancelled = racedFix({ ...plan([anItem]), fingerprint: 'fp-new' }, { agree: false })
  assert.deepEqual(await fixIssue(withFix(true), cancelled.deps), { status: 'cancelled' })
  assert.equal(cancelled.calls.confirm, 2)
  assert.deepEqual(cancelled.calls.fix, [[id, fixture.fix_result.applied.fingerprint]])
})

test('issue_resolved from the preview or from the fix ends as resolved, no raw error', async () => {
  const gone = async () => { throw 'issue_resolved: x is no longer reported' }
  for (const [s, impact] of [[stubs({ preview: gone }), true], [stubs({ fix: gone }), true], [stubs({ fix: gone }), false]]) {
    assert.deepEqual(await fixIssue(withFix(impact), s.deps), { status: 'resolved' })
  }
  assert.equal(isIssueResolved(new Error('issue_resolved: y')), true)
  assert.equal(isIssueResolved('impact_changed: z'), false)
})

test('a failed direct fix is not toasted yet; a failure inside the dialog already was; cancel is cancel', async () => {
  const boom = async () => { throw 'db locked' }
  assert.deepEqual(await fixIssue(withFix(false), stubs({ fix: boom }).deps), { status: 'failed', error: 'db locked', shown: false })
  const inDialog = await fixIssue(withFix(true), stubs({ fix: boom }).deps)
  assert.equal(inDialog.status, 'failed')
  assert.equal(inDialog.shown, true)
  assert.deepEqual(await fixIssue(withFix(true), stubs({ agree: false }).deps), { status: 'cancelled' })
  const none = stubs()
  assert.deepEqual(await fixIssue(issue('x:1', 'warn', null), none.deps), { status: 'cancelled' })
  assert.equal(none.calls.fix.length + none.calls.confirm, 0)
})

// --- Dismiss, project filter, badge ---

test('canDismiss: warn and info only', () => {
  assert.deepEqual(issues.map((i) => [i.severity, canDismiss(i)]), [['error', false], ['warn', true], ['warn', true], ['info', true]])
})

test('filterByProject keeps that project only; unknown id → nothing; no id → all', () => {
  const groups = groupIssues(issues, projects)
  assert.deepEqual(filterByProject(groups, 'p1').map((g) => g.projectId), ['p1'])
  assert.deepEqual(filterByProject(groups, 'nope'), [])
  assert.equal(filterByProject(groups, null), groups)
})

test('healthBadge and projectIssueCount count errors + warnings, never info', () => {
  assert.deepEqual(healthBadge([]), { count: 0, tone: 'warning' })
  assert.deepEqual(healthBadge([issue('a:1', 'warn', null), issue('a:2', 'warn', 'p1'), issue('a:3', 'warn', 'p2'), issue('a:4', 'info', null)]), { count: 3, tone: 'warning' })
  assert.deepEqual(healthBadge(issues), { count: 3, tone: 'danger' })
  assert.equal(projectIssueCount(issues, 'p1'), 1)
  assert.equal(projectIssueCount(issues, 'p2'), 1)
  assert.equal(projectIssueCount([issue('a:1', 'info', 'p3')], 'p3'), 0)
})

// --- Message keys ---

test('issueKeys: title / impact under message_key with entity label + params; unknown key → generic line', () => {
  const has = (k) => k.startsWith('configHealth.issue.schedule_paused') || k.startsWith('configHealth.issue.style_default_missing_global')
  const keys = issueKeys(issues[2], has)
  assert.equal(keys.title.key, 'configHealth.issue.schedule_paused.title')
  assert.equal(keys.impact.key, 'configHealth.issue.schedule_paused.impact')
  assert.equal(keys.title.params.label, 'Nightly')
  assert.equal(keys.title.params.project, 'Docs')
  const trashed = { ...issues[1], params: { ...issues[1].params, in_trash: 'true' } }
  assert.equal(issueKeys(trashed, has).impact.key, 'configHealth.issue.style_default_missing_global.impactInTrash')
  assert.equal(issueKeys(issues[1], has).impact.key, 'configHealth.issue.style_default_missing_global.impact')
  assert.equal(issueKeys(issues[0], () => true).title.params.engine, 'Claude')
  const unknown = issueKeys(issues[0], () => false)
  assert.deepEqual(unknown.title, { key: 'configHealth.unknown.title', params: { check: 'account_project_pin_missing' } })
  assert.equal(unknown.impact.key, 'configHealth.unknown.impact')
})

test('issueKeys: a paused schedule\'s last error reads in the UI language, with no code and no path', () => {
  const paused = { ...issues[2], params: { ...issues[2].params, last_message: 'schedule_start_failed: Failed to spawn sidecar (/opt/node/bin/node): No such file or directory' } }
  for (const lang of ['en', 'vi']) {
    const errors = JSON.parse(readFileSync(join(ROOT, `src/i18n/locales/${lang}/errors.json`), 'utf8'))
    const t = (key) => errors[key.replace(/^errors\./, '')] ?? key
    const shown = issueKeys(paused, () => true, (error) => backendErrorText(error, t)).impact.params.last_message
    assert.equal(shown, errors.scheduleStartFailed, lang)
    assert.ok(!shown.includes('_') && !shown.includes('/opt/'), `${lang}: ${shown}`)
  }
  // An uncoded message is shown as it came; without a translator the param is left alone.
  assert.equal(issueKeys(issues[2], () => true, (error) => backendErrorText(error, (k) => k)).impact.params.last_message, 'Model not available')
  assert.equal(issueKeys(paused, () => true).impact.params.last_message, paused.params.last_message)
})

function rustKeys() {
  const dir = join(ROOT, 'src-tauri/src/config_health')
  const found = new Set()
  const walk = (d) => {
    for (const name of readdirSync(d)) {
      const path = join(d, name)
      if (statSync(path).isDirectory()) walk(path)
      // Test-only modules use made-up checks.
      else if (name.endsWith('.rs') && name !== 'tests.rs' && name !== 'test_support.rs') {
        for (const m of readFileSync(path, 'utf8').matchAll(/configHealth\.(?:issue|fix)\.[a-z_]+/g)) found.add(m[0])
      }
    }
  }
  walk(dir)
  return found
}

test('every issue / fix key the backend writes has en and vi strings', () => {
  const keys = rustKeys()
  for (const i of issues) {
    keys.add(i.message_key)
    if (i.fix) keys.add(i.fix.label_key)
  }
  assert.ok(keys.size >= 24, `found ${keys.size} keys`)
  for (const locale of ['en', 'vi']) {
    const msgs = { configHealth: JSON.parse(readFileSync(join(ROOT, `src/i18n/locales/${locale}/configHealth.json`), 'utf8')) }
    const get = (path) => path.split('.').reduce((o, k) => (o && typeof o === 'object' ? o[k] : undefined), msgs)
    for (const key of keys) {
      if (key.startsWith('configHealth.fix.')) assert.equal(typeof get(key), 'string', `${locale} ${key}`)
      else for (const leaf of ['title', 'impact']) assert.equal(typeof get(`${key}.${leaf}`), 'string', `${locale} ${key}.${leaf}`)
    }
  }
})
