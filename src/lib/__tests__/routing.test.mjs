// Unit tests for lib/routing.ts (Settings › Routing, QO-06).
// Run: node --test src/lib/__tests__/routing.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { adoptionRates, percent, routingReportCells, switchOn } = await import('../routing.ts')

const group = (over = {}) => ({
  engine: 'claude',
  task_kind: 'test',
  model: 'sonnet',
  effort: 'medium',
  runs: 5,
  counted: 4,
  successes: 2,
  avg_tokens: 1501,
  retried: 1,
  by_agent: 3,
  ...over,
})

test('QO-AC49: a report line shows runs, success, average tokens, retries and the agent share', () => {
  assert.deepEqual(routingReportCells(group()), {
    engine: 'claude',
    kind: 'test',
    model: 'sonnet',
    effort: 'medium',
    runs: '5',
    strong: '4',
    success: '50%',
    avgTokens: '1.5k',
    retried: '20%',
    byAgent: '60%',
  })
})

test('QO-AC83: a Codex line shows its engine and the slug as stored', () => {
  const cells = routingReportCells(group({ engine: 'codex', model: 'gpt-5.6-sol', effort: 'xhigh' }))
  assert.equal(cells.engine, 'codex')
  assert.equal(cells.model, 'gpt-5.6-sol')
  assert.equal(cells.effort, 'xhigh')
})

test('QO-FR08-02: the strong-signal column is the base of the success rate', () => {
  const cells = routingReportCells(group({ runs: 30, counted: 0, successes: 0 }))
  assert.equal(cells.strong, '0', 'sub-agents that only finished')
  assert.equal(cells.success, '—')
})

test('parts that are not known show a dash', () => {
  const cells = routingReportCells(group({ model: '', effort: '', counted: 0, successes: 0, avg_tokens: null }))
  assert.equal(cells.model, '—')
  assert.equal(cells.effort, '—')
  assert.equal(cells.success, '—', 'no run counted: no rate')
  assert.equal(cells.avgTokens, '—')
})

test('percentages round and never divide by zero', () => {
  assert.equal(percent(19, 20), '95%')
  assert.equal(percent(2, 3), '67%')
  assert.equal(percent(0, 4), '0%')
  assert.equal(percent(1, 0), '—')
})

test('QO-NFR13: the three adoption rates', () => {
  assert.deepEqual(adoptionRates({ calls: 4, with_model: 2, with_effort: 3, with_both: 1 }), {
    model: '50%',
    effort: '75%',
    both: '25%',
  })
  assert.deepEqual(adoptionRates({ calls: 0, with_model: 0, with_effort: 0, with_both: 0 }), {
    model: '—',
    effort: '—',
    both: '—',
  })
})

test('a switch is on unless it says false', () => {
  assert.equal(switchOn(undefined), true)
  assert.equal(switchOn(''), true)
  assert.equal(switchOn('true'), true)
  assert.equal(switchOn('false'), false)
  assert.equal(switchOn(' false '), false)
})

const { changeText, isNewNotice, noticeSummary, noticeToastKey, proposalHintKey, recomputedToastKey, sourceLabelKey, tierText } =
  await import('../routing.ts')

const change = (kind, from, to, basis = null) => ({ kind, from, to, basis })
const tier = (model, effort) => ({ model, effort })

test('QO-AC63: the toast sums up every move of the new version', () => {
  const changes = [
    change('test', tier('sonnet', 'medium'), tier('sonnet', 'low'), { samples: 20, successes: 19, failures: 1 }),
    change('review', tier('sonnet', 'medium'), tier('sonnet', 'high')),
  ]
  assert.equal(noticeSummary(changes), 'test: sonnet/medium → sonnet/low; review: sonnet/medium → sonnet/high')
  assert.equal(noticeSummary([]), '')
})

test('a kind with no tier reads as a dash', () => {
  assert.equal(tierText(null), '—')
  assert.equal(changeText(change('other', null, tier('haiku', 'low'))), 'other: — → haiku/low')
})

test('QO-AC74: a new floor reads as the kind at or above it', () => {
  const opus = tier('opus', 'medium')
  assert.equal(changeText({ ...change('implement', opus, opus), floor: opus }), 'implement ≥ opus/medium')
  assert.equal(
    changeText({ ...change('implement', tier('sonnet', 'low'), opus), floor: opus }),
    'implement: sonnet/low → opus/medium, ≥ opus/medium',
  )
  assert.equal(changeText({ ...change('test', opus, opus), floor: null }), 'test: opus/medium → opus/medium', 'no floor: the move only')
})

test('a notice is shown once, even when the start-up read and the event race', () => {
  const notice = { version: 3, changes: [] }
  assert.equal(isNewNotice(notice, 0), true)
  assert.equal(isNewNotice(notice, 3), false, 'already shown')
  assert.equal(isNewNotice(null, 0), false, 'take_routing_notice gave nothing: it was taken before')
  assert.equal(isNewNotice(undefined, 0), false)
})

test('a version with no tier move (instructions only) has a toast without a summary', () => {
  assert.equal(noticeToastKey({ version: 4, changes: [] }), 'routing.notice.updatedText')
  assert.equal(noticeToastKey({ version: 4, changes: [change('test', tier('sonnet', 'medium'), tier('sonnet', 'low'))] }), 'routing.notice.updated')
})

test('version sources have labels; an unknown one is shown as stored', () => {
  assert.equal(sourceLabelKey('default'), 'routing.versions.sources.default')
  assert.equal(sourceLabelKey('auto'), 'routing.versions.sources.auto')
  assert.equal(sourceLabelKey('revert'), 'routing.versions.sources.revert')
  assert.equal(sourceLabelKey('app'), 'routing.versions.sources.app')
  assert.equal(sourceLabelKey('manual'), null)
})

test('QO-AC81: an unproven step down says why it was not applied', () => {
  assert.equal(recomputedToastKey({ result: 'proposed', changes: [], unproven: true }), 'routing.update.unproven')
  assert.equal(recomputedToastKey({ result: 'proposed', changes: [], unproven: false }), 'routing.update.proposed')
  assert.equal(recomputedToastKey({ result: 'unchanged' }), 'routing.update.unchanged')
  assert.equal(recomputedToastKey({ result: 'skipped' }), null)
  assert.equal(recomputedToastKey({ result: 'created', version: 2, changes: [] }), null, 'the app-wide notice tells')
  const proposal = (unproven) => ({ based_on: 1, created_at: '', changes: [], unproven })
  assert.equal(proposalHintKey(proposal(true)), 'routing.proposal.unprovenHint')
  assert.equal(proposalHintKey(proposal(false)), 'routing.proposal.hint')
})

test('QO-FR08-09: a Codex move reads with its engine, after the Claude part when both moved', () => {
  const codex = (from, to) => ({ from, to })
  assert.equal(
    changeText({ ...change('implement', null, null), codex: codex(tier('gpt-5', 'medium'), tier('gpt-5', 'high')) }),
    'implement (codex): gpt-5/medium → gpt-5/high',
  )
  const opus = tier('opus', 'medium')
  assert.equal(
    changeText({ ...change('implement', opus, opus), floor: opus, codex: codex(null, tier('gpt-5', 'medium')) }),
    'implement ≥ opus/medium, codex — → gpt-5/medium',
    'the app version: floor and Codex seed',
  )
  assert.equal(
    changeText({ ...change('plan', opus, opus), floor: tier('sonnet', 'medium'), codex: codex(tier('gpt-5', 'medium'), null) }),
    'plan ≥ sonnet/medium, codex gpt-5/medium → —',
    'going back to a version without a Codex section',
  )
  assert.equal(changeText({ ...change('test', opus, opus), codex: null }), 'test: opus/medium → opus/medium', 'no Codex move')
})

const {
  costCell, costStepParams, groupCostOf, heldReasonKey, referenceAccount, routingCostCells, unitOptions, usdText, windowK,
} = await import('../routing.ts')

const groupCost = (over = {}) => ({
  engine: 'claude',
  task_kind: 'test',
  model: 'sonnet',
  effort: 'medium',
  chains: 10,
  resolved: 9,
  accepted: 8,
  cost_usd: 4.52,
  cost_per_accepted: 0.566,
  rounds_per_accepted: 1.25,
  coverage_pct: 92,
  ...over,
})
const win = (window, dollars_per_point, cycles = 4, uncertain = false) => ({ window, dollars_per_point, cycles, uncertain })
const account = (over = {}) => ({ engine: 'claude', account_id: 'a1', label: 'Work', is_default: true, windows: [], ...over })

test('QO-AC98: a report line finds its cost by engine, kind, model and effort', () => {
  const costs = [groupCost({ effort: 'high' }), groupCost(), groupCost({ engine: 'codex' })]
  assert.equal(groupCostOf(costs, group()), costs[1])
  assert.equal(groupCostOf(costs, group({ model: 'opus' })), null, 'no cost line: none recorded')
  assert.equal(groupCostOf(undefined, group()), null, 'costs not loaded')
})

test('QO-AC98: cost per accepted reads in ce$ or as a % of a calibrated window', () => {
  assert.equal(costCell(0.566, 'usd', null), '$0.57')
  assert.equal(costCell(0.004, 'usd', null), '<$0.01')
  assert.equal(costCell(0, 'usd', null), '$0.00')
  assert.equal(costCell(null, 'usd', null), '—', 'nothing accepted')
  assert.equal(costCell(0.6, 'five_hour', 0.75), '0.8 %', '$0.60 at $0.75 per point')
  assert.equal(costCell(0.6, 'seven_day', null), '—', 'not calibrated')
  assert.equal(costCell(null, 'five_hour', 0.75), '—')
})

test('QO-AC98: rounds and resolved chains with their coverage', () => {
  assert.deepEqual(routingCostCells(groupCost(), 'usd', null), { cpa: '$0.57', rounds: '1.3', resolved: '9/10 · 92%' })
  assert.deepEqual(
    routingCostCells(groupCost({ cost_per_accepted: null, rounds_per_accepted: null, accepted: 0 }), 'usd', null),
    { cpa: '—', rounds: '—', resolved: '9/10 · 92%' },
  )
  assert.deepEqual(routingCostCells(null, 'usd', null), { cpa: '—', rounds: '—', resolved: '—' })
})

test('QO-AC98: the % options are disabled while no reference account is calibrated', () => {
  const disabled = (cal) => Object.fromEntries(unitOptions(cal).map((o) => [o.value, o.disabled]))
  assert.deepEqual(disabled([]), { usd: false, five_hour: true, seven_day: true })
  assert.deepEqual(disabled(undefined), { usd: false, five_hour: true, seven_day: true })
  assert.deepEqual(
    disabled([account({ windows: [win('five_hour', null, 2), win('seven_day', 1.9)] })]),
    { usd: false, five_hour: true, seven_day: false },
  )
  assert.deepEqual(
    disabled([
      account({ is_default: true, windows: [win('five_hour', null, 1)] }),
      account({ account_id: 'a2', is_default: false, windows: [win('five_hour', 0.4)] }),
    ]),
    { usd: false, five_hour: true, seven_day: true },
    'only the reference (default) account counts',
  )
})

test('the reference account is the default one, else the legacy login', () => {
  const legacy = account({ account_id: null, is_default: false, label: 'Login' })
  const other = account({ account_id: 'a2', is_default: false })
  const def = account({ account_id: 'a3' })
  assert.equal(referenceAccount([legacy, other, def], 'claude'), def)
  assert.equal(referenceAccount([other, legacy], 'claude'), legacy)
  assert.equal(referenceAccount([other], 'claude'), null)
  assert.equal(referenceAccount([def], 'codex'), null, 'another engine')
  assert.equal(windowK(account({ windows: [win('five_hour', 0.4)] }), 'five_hour'), 0.4)
  assert.equal(windowK(account({ windows: [win('five_hour', 0)] }), 'five_hour'), null)
  assert.equal(windowK(null, 'five_hour'), null)
})

test('QO-AC98: a held step down names its reason; a step that passed shows both costs', () => {
  const held = (reason) => ({ ...change('test', tier('sonnet', 'medium'), tier('sonnet', 'low')), held: reason })
  assert.equal(heldReasonKey(held('cost_not_lower')), 'routing.cost.held.cost_not_lower')
  assert.equal(heldReasonKey(held('cost_data_missing')), 'routing.cost.held.cost_data_missing')
  assert.equal(heldReasonKey(held('title')), null, 'not a reason key')
  assert.equal(heldReasonKey(held(null)), null)
  assert.equal(heldReasonKey(change('test', null, null)), null)
  const cost = { from_cpa_micros: 600_000, to_cpa_micros: 566_000, from_chains: 10, to_chains: 10, from_coverage_pct: 100, to_coverage_pct: 95 }
  assert.deepEqual(costStepParams(cost), { from: '$0.60', to: '$0.57' })
  assert.deepEqual(costStepParams({ ...cost, from_cpa_micros: null }), { from: '—', to: '$0.57' })
  assert.equal(usdText(undefined), '—')
})

const { scheduleParts } = await import('../routing.ts')
const { formatDateTime } = await import('../dateFormat.ts')

const schedule = (over = {}) => ({
  last_recompute_at: '2026-12-23T01:56:23+00:00',
  counted_since: 3,
  due: false,
  check_every_hours: 6,
  min_hours_between: 24,
  min_new_results: 20,
  ...over,
})
const keys = (parts) => parts.map((p) => p.key.replace('routing.schedule.', ''))

test('the schedule line waits for the hours and the results after a recompute', () => {
  const parts = scheduleParts(schedule(), true, 'Update now')
  assert.deepEqual(keys(parts), ['every', 'last', 'waiting', 'skip'])
  assert.deepEqual(parts[0].params, { hours: 6 })
  assert.deepEqual(parts[1].params, { at: formatDateTime('2026-12-23T01:56:23+00:00') })
  assert.deepEqual(parts[2].params, { hours: 24, need: 20, n: 3 })
  assert.deepEqual(parts[3].params, { button: 'Update now' })
})

test('never recomputed: only the results condition, no hours', () => {
  const parts = scheduleParts(schedule({ last_recompute_at: null, counted_since: 5 }), true, 'Update now')
  assert.deepEqual(keys(parts), ['every', 'never', 'waitingFirst', 'skip'])
  assert.deepEqual(parts[2].params, { need: 20, n: 5 })
})

test('both conditions met: the next check recomputes, no count shown as waiting', () => {
  assert.deepEqual(keys(scheduleParts(schedule({ counted_since: 25, due: true }), true, 'b')), ['every', 'last', 'due', 'skip'])
  const early = scheduleParts(schedule({ counted_since: 25, due: false }), true, 'b')
  assert.deepEqual(early[2], { key: 'routing.schedule.waiting', params: { hours: 24, need: 20, n: 25 } }, 'the hours are not up yet')
})

test('with automatic updates off a recompute only makes a proposal', () => {
  assert.deepEqual(keys(scheduleParts(schedule(), false, 'b')), ['every', 'last', 'waiting', 'proposalOnly', 'skip'])
  assert.ok(!keys(scheduleParts(schedule(), true, 'b')).includes('proposalOnly'))
})

test('the numbers come from the status, none are fixed in the line', () => {
  const parts = scheduleParts(schedule({ check_every_hours: 4, min_hours_between: 12, min_new_results: 7, counted_since: 1 }), true, 'b')
  assert.deepEqual(parts[0].params, { hours: 4 })
  assert.deepEqual(parts[2].params, { hours: 12, need: 7, n: 1 })
})
