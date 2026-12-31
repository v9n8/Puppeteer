// Unit tests for lib/scheduleProposal.ts (the agent proposal card on the Schedules list).
// Run: node --test src/lib/__tests__/scheduleProposal.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { approvedToast, dismissProposal, previewFirstRun, proposalMeta, proposalSource } from '../scheduleProposal.ts'
import { readFileSync } from 'node:fs'
import { leavesDrawer } from '../scheduleView.ts'
import { formatDateTime } from '../dateFormat.ts'

const proposal = (over = {}) => ({ project_id: 'p1', proposed_by_run_id: 'r1', proposed_by_run_title: 'Clean old PRs', ...over })

test('the source Session links to its run screen, with its title', () => {
  assert.deepEqual(proposalSource(proposal()), { kind: 'session', title: 'Clean old PRs', route: '/projects/p1/run/r1' })
})

test('an untitled Session still links, without a title', () => {
  for (const title of ['', '   ']) {
    assert.deepEqual(proposalSource(proposal({ proposed_by_run_title: title })), { kind: 'session', title: null, route: '/projects/p1/run/r1' })
  }
})

test('a Session that is gone shows as text, and no run id shows no source', () => {
  assert.deepEqual(proposalSource(proposal({ proposed_by_run_title: null })), { kind: 'gone' })
  assert.equal(proposalSource(proposal({ proposed_by_run_id: null, proposed_by_run_title: null })), null)
  assert.equal(proposalSource(proposal({ proposed_by_run_id: '' })), null)
})

test('the summary takes the mode label and risk keys and the first run once the preview came', () => {
  const at = '2026-12-31T02:00:00Z'
  const keys = { modeKey: 'schedules.mode.plan', riskKey: 'schedules.permission.risk.plan' }
  assert.deepEqual(proposalMeta({ permission_mode: 'plan' }, [at, '2027-01-01T02:00:00Z']), { ...keys, firstRun: formatDateTime(at) })
  assert.deepEqual(proposalMeta({ permission_mode: 'plan' }, null), { ...keys, firstRun: null }, 'not asked yet')
  assert.deepEqual(proposalMeta({ permission_mode: 'plan' }, []), { ...keys, firstRun: null }, 'nothing left')
  // Both keys exist in each language: the card reads "Read and plan only (Safe)".
  for (const lang of ['en', 'vi']) {
    const file = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/schedules.json`, import.meta.url), 'utf8'))
    assert.equal(typeof file.mode.plan, 'string', lang)
    assert.equal(typeof file.permission.risk.plan, 'string', lang)
  }
  const card = readFileSync(new URL('../../components/schedules/ScheduleProposalCard.vue', import.meta.url), 'utf8')
  assert.match(card, /`\$\{t\(meta\.value\.modeKey\)\} \(\$\{t\(meta\.value\.riskKey\)\}\)`/)
})

test('the proposal time is relative, with the full time on hover', () => {
  const card = readFileSync(new URL('../../components/schedules/ScheduleProposalCard.vue', import.meta.url), 'utf8')
  assert.match(card, /updatedAgo\(props\.schedule\.created_at, props\.now\)/)
  assert.match(card, /<span :title="formatDateTime\(schedule\.created_at\)">· \{\{ t\(ago\.key, ago\.params\) \}\}<\/span>/)
})

test('discarding a proposal the drawer shows leaves the drawer first, and stops when the user keeps it', async () => {
  const steps = []
  const deps = (openId, leave) => ({
    openId,
    leaveDrawer: async () => (steps.push('leave'), leave),
    trash: async () => void steps.push('trash'),
  })
  assert.equal(await dismissProposal(deps('other', true), { id: 's1' }), true)
  assert.deepEqual(steps.splice(0), ['trash'], 'another one open: only the Trash')
  assert.equal(await dismissProposal(deps(null, true), { id: 's1' }), true)
  assert.deepEqual(steps.splice(0), ['trash'])
  assert.equal(await dismissProposal(deps('s1', true), { id: 's1' }), true)
  assert.deepEqual(steps.splice(0), ['leave', 'trash'], 'its drawer closes before it goes')
  assert.equal(await dismissProposal(deps('s1', false), { id: 's1' }), false)
  assert.deepEqual(steps.splice(0), ['leave'], 'kept edits: nothing is trashed')
})

test("the list's Discard leaves the drawer through the route, so the view's unsaved-changes guard runs", () => {
  const actions = readFileSync(new URL('../../components/schedules/useScheduleActions.ts', import.meta.url), 'utf8')
  // The list runs the card's actions itself; the backend's schedules:changed reloads the view.
  const list = readFileSync(new URL('../../components/schedules/ScheduleList.vue', import.meta.url), 'utf8')
  assert.match(list, /const \{ approving, approve, dismiss \} = useProposalActions\(\)/)
  assert.match(actions, /openId: queryValue\(route\.query, 'id'\)/)
  assert.match(actions, /leaveDrawer: async \(\) => !\(await router\.replace\(\{ query: withSchedulesQuery\(route\.query, \{ id: undefined \}\) \}\)\)/)
  // Dropping the id is a way out of the drawer: the view's guard asks about unsaved edits.
  assert.equal(leavesDrawer({}, { id: 's1' }), true)
  const view = readFileSync(new URL('../../views/SchedulesView.vue', import.meta.url), 'utf8')
  assert.match(view, /onBeforeRouteUpdate\(\(to, from\) => \(leavesDrawer\(to\.query, from\.query\) && drawer\.value \? drawer\.value\.confirmDiscard\(\) : true\)\)/)
})

test('the toast after switching on names it and its next run', () => {
  const at = '2026-12-31T02:00:00Z'
  assert.deepEqual(approvedToast({ name: 'PR report', next_run_at: at }), { name: 'PR report', at: formatDateTime(at) })
  assert.deepEqual(approvedToast({ name: 'PR report', next_run_at: null }), { name: 'PR report', at: '—' })
})

test('the first run comes from preview_schedule, asked for one slot', async () => {
  const calls = []
  const timing = { kind: 'daily', times: ['09:00'] }
  const slots = await previewFirstRun({ invoke: async (cmd, args) => (calls.push([cmd, args]), ['2026-12-31T02:00:00Z']) }, timing)
  assert.deepEqual(calls, [['preview_schedule', { timing, count: 1 }]])
  assert.deepEqual(slots, ['2026-12-31T02:00:00Z'])
})
