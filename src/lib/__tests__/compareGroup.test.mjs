// Unit tests for lib/compareGroup.ts (Compare across models: the start form,
// the cost warning and the Compare screen's columns, Claude and Codex members).
// Run: node --test src/lib/__tests__/compareGroup.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

const {
  MAX_MEMBERS, MIN_MEMBERS, compareGate, compareGroupsOf, compareRows, costWarning, formatCost, formatCount,
  formatDuration, memberLabel, memberSpecs, pickConfirmText, validateCompareForm,
} = await import('../compareGroup.ts')

// A translator that shows the key, its params and the plural count, so the test reads the structure.
const t = (key, p, plural) => `${key}${p ? JSON.stringify(p) : ''}${plural === undefined ? '' : `#${plural}`}`

const claude = { engine: 'claude', model: 'claude-opus-4-1', effort: 'high' }
const codex = { engine: 'codex', model: 'gpt-5', effort: null }

function member(over) {
  return {
    id: 'm1', project_id: 'p1', engine: 'claude', model: 'claude-opus-4-1', effort: null, status: 'done',
    started_at: '2026-12-22T10:00:00Z', finished_at: '2026-12-22T10:01:05Z', archived_at: null,
    worktree_path: '/wt/m1', compare_error: null, starting: false, cost_usd: 0.42, total_tokens: 12345,
    ...over,
  }
}

test('validateCompareForm: 2 to 4 known engines and a prompt', () => {
  assert.equal(MIN_MEMBERS, 2)
  assert.equal(MAX_MEMBERS, 4)
  const form = (members, prompt = 'fix the bug') => validateCompareForm({ prompt, members })
  assert.deepEqual(form([]), { ok: false, reasonKey: 'compare.start.tooFew' })
  assert.deepEqual(form([claude]), { ok: false, reasonKey: 'compare.start.tooFew' })
  assert.deepEqual(form([claude, codex]), { ok: true, reasonKey: null })
  assert.deepEqual(form([claude, codex, claude, codex]), { ok: true, reasonKey: null })
  assert.deepEqual(form([claude, codex, claude, codex, claude]), { ok: false, reasonKey: 'compare.start.tooMany' })
  assert.deepEqual(form([claude, codex], '   '), { ok: false, reasonKey: 'compare.start.noPrompt' })
  assert.deepEqual(form([claude, { engine: '', model: null }]), { ok: false, reasonKey: 'compare.start.pickEngine' })
  // A pair with no model runs on the engine's default.
  assert.deepEqual(form([claude, { engine: 'codex', model: null }]), { ok: true, reasonKey: null })
})

test('compareGate: hidden while worktrees are off, explained in a project that cannot branch', () => {
  const prep = (unavailable) => ({ unavailable, accounts: { claude: null, codex: null } })
  assert.deepEqual(compareGate(false, null), { visible: false, disabledReasonKey: null })
  assert.deepEqual(compareGate(true, prep('feature_off')), { visible: false, disabledReasonKey: null })
  assert.deepEqual(compareGate(true, prep('not_git')), { visible: true, disabledReasonKey: 'compare.gate.notGit' })
  assert.deepEqual(compareGate(true, prep(null)), { visible: true, disabledReasonKey: null })
  assert.deepEqual(compareGate(true, null), { visible: true, disabledReasonKey: null })
})

test('costWarning: the run count and whose quota each engine uses', () => {
  const both = { unavailable: null, accounts: { claude: 'Work', codex: 'Home' } }
  assert.equal(
    costWarning([claude, codex, claude], both, t),
    'compare.start.costWarning{"n":3,"accounts":"compare.start.account{\\"label\\":\\"Work\\",\\"engine\\":\\"Claude\\"}'
      + 'compare.start.andcompare.start.account{\\"label\\":\\"Home\\",\\"engine\\":\\"Codex\\"}"}#3',
  )
  // No Codex account: the CLI's own login on this computer.
  const noCodex = { unavailable: null, accounts: { claude: 'Work', codex: null } }
  const text = costWarning([claude, codex], noCodex, t)
  assert.match(text, /compare\.start\.cliLogin\{\\"engine\\":\\"Codex\\"\}/)
  assert.match(text, /#2$/)
  // Claude only: one account named once.
  assert.equal(
    costWarning([claude, claude], both, t),
    'compare.start.costWarning{"n":2,"accounts":"compare.start.account{\\"label\\":\\"Work\\",\\"engine\\":\\"Claude\\"}"}#2',
  )
})

test('compareRows: a Claude member with cost and a Codex member with tokens only', () => {
  const rows = compareRows(
    [
      member({ id: 'c1', effort: 'high' }),
      member({ id: 'x1', engine: 'codex', model: 'gpt-5', cost_usd: null, total_tokens: 900, worktree_path: '/wt/x1' }),
    ],
    { c1: 3, x1: 0 },
    Date.parse('2026-12-22T11:00:00Z'),
    t,
  )
  assert.deepEqual(rows[0], {
    id: 'c1', projectId: 'p1', label: 'Claude · claude-opus-4-1 · high', status: 'done', durationMs: 65000,
    costUsd: 0.42, tokens: 12345, filesChanged: 3, error: null, archived: false, canDiff: true, canPick: true,
  })
  assert.equal(rows[1].label, 'Codex · gpt-5')
  assert.equal(rows[1].costUsd, null, 'no price is unknown, not $0')
  assert.equal(rows[1].tokens, 900)
  assert.equal(rows[1].filesChanged, 0, 'a real zero stays zero')
})

test('compareRows: missing values are null, never 0', () => {
  const [row] = compareRows(
    [member({ status: 'fetched', started_at: null, finished_at: null, cost_usd: null, total_tokens: null, model: null })],
    {},
    0,
    t,
  )
  assert.equal(row.durationMs, null)
  assert.equal(row.costUsd, null)
  assert.equal(row.tokens, null)
  assert.equal(row.filesChanged, null)
  assert.equal(row.status, 'not_started')
  assert.equal(row.label, 'Claude · compare.screen.defaultModel')
  assert.equal(formatDuration(row.durationMs), '—')
  assert.equal(formatCost(row.costUsd), '—')
  assert.equal(formatCount(row.tokens), '—')
})

test('compareRows: one failed member keeps its error; the others stay pickable', () => {
  const now = Date.parse('2026-12-22T10:00:30Z')
  const rows = compareRows(
    [
      member({ id: 'a' }),
      member({ id: 'b', engine: 'codex', status: 'fetched', started_at: null, finished_at: null, compare_error: 'Worktree setup failed: `pnpm install` exited with code 1' }),
      member({ id: 'c', status: 'running', finished_at: null }),
      member({ id: 'd', status: 'fetched', starting: true, started_at: null, finished_at: null }),
    ],
    {},
    now,
    t,
  )
  assert.deepEqual(rows.map((r) => r.status), ['done', 'failed', 'running', 'starting'])
  assert.match(rows[1].error, /setup failed/)
  assert.deepEqual(rows.map((r) => r.canPick), [true, true, false, false])
  assert.equal(rows[2].durationMs, 30000, 'a running member counts up to now')
})

test('compareRows: an archived member or one without a worktree cannot be picked', () => {
  const rows = compareRows([member({ archived_at: 'x' }), member({ id: 'n', worktree_path: null })], {}, 0, t)
  assert.deepEqual(rows.map((r) => [r.archived, r.canDiff, r.canPick]), [[true, true, false], [false, false, false]])
})

test('compareGroupsOf: groups History rows by compare_group_id', () => {
  const groups = compareGroupsOf([
    { compare_group_id: 'g1' }, { compare_group_id: 'g1' }, { compare_group_id: null }, {}, { compare_group_id: 'g2' },
  ])
  assert.deepEqual([...groups.values()], [{ groupId: 'g1', size: 2 }, { groupId: 'g2', size: 1 }])
})

test('memberLabel / memberSpecs / formatters', () => {
  assert.equal(memberLabel({ engine: 'codex', model: 'gpt-5', effort: 'low' }, t), 'Codex · gpt-5 · low')
  assert.deepEqual(memberSpecs([{ engine: 'claude', model: ' ', effort: '' }, codex]), [
    { engine: 'claude', model: null, effort: null },
    { engine: 'codex', model: 'gpt-5', effort: null },
  ])
  assert.equal(formatDuration(65000), '1m 5s')
  assert.equal(formatDuration(3_720_000), '1h 2m')
  assert.equal(formatCost(0), '$0.00')
  assert.equal(formatCount(12345), '12,345')
})

test('pickConfirmText: says the other runs are archived and a running one is stopped', () => {
  const totals = { files: 2, added: 5, deleted: 1 }
  const text = pickConfirmText('Codex · gpt-5', totals, { total: 2, running: 1 }, t)
  assert.equal(text.title, 'compare.pick.confirmTitle')
  assert.equal(text.confirmLabel, 'compare.screen.pick')
  assert.deepEqual(text.message.split('\n'), [
    'compare.pick.confirmMessage{"label":"Codex · gpt-5","files":"conductor.merge.fileCount{\\"n\\":2}#2","added":5,"deleted":1}',
    'compare.pick.archiveOthers{"n":2}#2',
    'compare.pick.stopRunning{"n":1}#1',
  ])
  // Nothing running: no stop line; no other run left: no archive line either.
  assert.equal(pickConfirmText('x', totals, { total: 1, running: 0 }, t).message.split('\n').length, 2)
  assert.equal(pickConfirmText('x', totals, { total: 0, running: 0 }, t).message.split('\n').length, 1)
})
