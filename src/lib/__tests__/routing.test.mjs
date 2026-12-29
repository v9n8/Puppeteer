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

test('a report line shows runs, success, average tokens, retries and the agent share', () => {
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

test('a Codex line shows its engine and the slug as stored', () => {
  const cells = routingReportCells(group({ engine: 'codex', model: 'gpt-5.6-sol', effort: 'xhigh' }))
  assert.equal(cells.engine, 'codex')
  assert.equal(cells.model, 'gpt-5.6-sol')
  assert.equal(cells.effort, 'xhigh')
})

test('the strong-signal column is the base of the success rate', () => {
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

test('the three adoption rates', () => {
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

test('the toast sums up every move of the new version', () => {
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

test('a new floor reads as the kind at or above it', () => {
  const opus = tier('opus', 'medium')
  assert.equal(changeText({ ...change('implement', opus, opus), floor: opus }), 'implement ≥ opus/medium')
  assert.equal(
    changeText({ ...change('implement', tier('sonnet', 'low'), opus), floor: opus }),
    'implement: sonnet/low → opus/medium, ≥ opus/medium',
  )
  assert.equal(
    changeText({ ...change('test', tier('sonnet', 'medium'), opus), floor: null }),
    'test: sonnet/medium → opus/medium',
    'no floor: the move only',
  )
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
  assert.equal(sourceLabelKey('bogus'), null)
})

test('an unproven step down says why it was not applied', () => {
  assert.equal(recomputedToastKey({ result: 'proposed', changes: [], unproven: true }), 'routing.update.unproven')
  assert.equal(recomputedToastKey({ result: 'proposed', changes: [], unproven: false }), 'routing.update.proposed')
  assert.equal(recomputedToastKey({ result: 'unchanged' }), 'routing.update.unchanged')
  assert.equal(recomputedToastKey({ result: 'skipped' }), null)
  assert.equal(recomputedToastKey({ result: 'created', version: 2, changes: [] }), null, 'the app-wide notice tells')
  const proposal = (unproven) => ({ based_on: 1, created_at: '', changes: [], unproven })
  assert.equal(proposalHintKey(proposal(true)), 'routing.proposal.unprovenHint')
  assert.equal(proposalHintKey(proposal(false)), 'routing.proposal.hint')
})

test('a Codex move reads with its engine, after the Claude part when both moved', () => {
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
  assert.equal(changeText({ ...change('test', tier('sonnet', 'medium'), opus), codex: null }), 'test: sonnet/medium → opus/medium', 'no Codex move')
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

test('a report line finds its cost by engine, kind, model and effort', () => {
  const costs = [groupCost({ effort: 'high' }), groupCost(), groupCost({ engine: 'codex' })]
  assert.equal(groupCostOf(costs, group()), costs[1])
  assert.equal(groupCostOf(costs, group({ model: 'opus' })), null, 'no cost line: none recorded')
  assert.equal(groupCostOf(undefined, group()), null, 'costs not loaded')
})

test('cost per accepted reads in ce$ or as a % of a calibrated window', () => {
  assert.equal(costCell(0.566, 'usd', null), '$0.57')
  assert.equal(costCell(0.004, 'usd', null), '<$0.01')
  assert.equal(costCell(0, 'usd', null), '$0.00')
  assert.equal(costCell(null, 'usd', null), '—', 'nothing accepted')
  assert.equal(costCell(0.6, 'five_hour', 0.75), '0.8 %', '$0.60 at $0.75 per point')
  assert.equal(costCell(0.6, 'seven_day', null), '—', 'not calibrated')
  assert.equal(costCell(null, 'five_hour', 0.75), '—')
})

test('rounds and resolved chains with their coverage', () => {
  assert.deepEqual(routingCostCells(groupCost(), 'usd', null), { cpa: '$0.57', rounds: '1.3', resolved: '9/10 · 92%' })
  assert.deepEqual(
    routingCostCells(groupCost({ cost_per_accepted: null, rounds_per_accepted: null, accepted: 0 }), 'usd', null),
    { cpa: '—', rounds: '—', resolved: '9/10 · 92%' },
  )
  assert.deepEqual(routingCostCells(null, 'usd', null), { cpa: '—', rounds: '—', resolved: '—' })
})

test('the % options are disabled while no reference account is calibrated', () => {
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

test('a held step down names its reason; a step that passed shows both costs', () => {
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

// ---- Current routing table (Settings › Routing card) ----

const {
  codexEffortChoices, codexKeepOrClear, codexEffortFor, codexSlugChoices, floorWarnings, parseTierValue, routingTableErrorKey,
  rowProblems, sameTable, tierValue,
} = await import('../routing.ts')

const options = (over = {}) => ({
  claude: ['haiku', 'sonnet', 'opus'],
  claude_efforts: ['low', 'medium', 'high'],
  codex: [{ slug: 'gpt-a', efforts: ['medium', 'high'] }, { slug: 'gpt-b', efforts: ['low', 'medium', 'high', 'xhigh'] }],
  ...over,
})
const row = (kind, t, floor = null, codex) => ({ kind, tier: t, floor, ...(codex !== undefined && { codex }) })

test('the new sources have labels', () => {
  assert.equal(sourceLabelKey('manual'), 'routing.versions.sources.manual')
  assert.equal(sourceLabelKey('reset'), 'routing.versions.sources.reset')
  assert.equal(sourceLabelKey('model_off'), 'routing.versions.sources.model_off')
})

test('the Codex efforts follow the slug', () => {
  assert.deepEqual(codexSlugChoices(options()), ['gpt-a', 'gpt-b'])
  assert.deepEqual(codexEffortChoices(options(), 'gpt-a'), ['medium', 'high'])
  assert.deepEqual(codexEffortChoices(options(), 'gpt-b'), ['low', 'medium', 'high', 'xhigh'])
  assert.deepEqual(codexEffortChoices(options(), 'gpt-off'), [], 'a slug that is not on')
  assert.deepEqual(codexSlugChoices(options({ codex: [] })), [])
})

test('a new slug keeps the effort or takes the nearest, tie up', () => {
  assert.equal(codexEffortFor(['medium', 'high'], 'high'), 'high')
  assert.equal(codexEffortFor(['low', 'high'], 'medium'), 'high')
  assert.equal(codexEffortFor(['low', 'medium'], 'xhigh'), 'medium')
  assert.equal(codexEffortFor(['low', 'medium'], null), 'medium')
  assert.equal(codexEffortFor(['high'], null), 'high')
  assert.equal(codexEffortFor([], 'medium'), null)
})

test('a tier value round-trips', () => {
  assert.equal(tierValue(null), '')
  assert.equal(tierValue(undefined), '')
  assert.equal(tierValue(tier('opus', 'high')), 'opus/high')
  assert.equal(parseTierValue(''), null)
  assert.deepEqual(parseTierValue('opus/high'), tier('opus', 'high'))
})

test('a tier below its floor is no longer a row problem (the draft clears it; the backend still checks)', () => {
  assert.deepEqual(rowProblems([row('docs', tier('sonnet', 'low'), tier('sonnet', 'medium'))], options()), {})
  assert.deepEqual(rowProblems([row('docs', tier('haiku', 'high'), tier('sonnet', 'low'))], options()), {})
  assert.deepEqual(rowProblems([row('docs', null, tier('sonnet', 'medium'))], options()), {})
})

test('a model that is off blocks the save', () => {
  const o = options({ claude: ['sonnet', 'opus'] })
  assert.deepEqual(rowProblems([row('search', tier('haiku', 'low'))], o), { search: 'model_off' })
  assert.deepEqual(rowProblems([row('search', tier('sonnet', 'low'), tier('haiku', 'low'))], o), { search: 'model_off' }, 'the floor too')
  assert.deepEqual(rowProblems([row('plan', tier('opus', 'medium'), null, tier('gpt-off', 'medium'))], o), { plan: 'codex_off' })
  assert.deepEqual(rowProblems([row('plan', tier('opus', 'medium'), null, tier('gpt-a', 'low'))], o), { plan: 'codex_effort' })
  assert.deepEqual(rowProblems([row('plan', tier('opus', 'medium'), null, tier('gpt-a', 'high'))], o), {})
  assert.deepEqual(rowProblems([row('plan', tier('opus', 'medium'), null, null)], o), {}, 'no Codex cell')
  assert.deepEqual(
    rowProblems([row('plan', tier('opus', 'medium'), null, tier('gpt-off', 'medium'))], options({ codex: [] })),
    {},
    'an empty Codex list may be unknown: the backend decides',
  )
})

test('below the app or Codex floor only warns', () => {
  const opus = tier('opus', 'medium')
  const appFloor = { implement: opus, review: opus, plan: opus }
  const codexFloor = tier('gpt-a', 'medium')
  const warn = (rows, cf = codexFloor) => floorWarnings(rows, appFloor, cf)
  assert.deepEqual(warn([row('implement', tier('sonnet', 'high'), null)]), [{ kind: 'implement', engine: 'claude', floor: opus }])
  assert.deepEqual(warn([row('implement', opus, tier('sonnet', 'medium'))]), [{ kind: 'implement', engine: 'claude', floor: opus }], 'a lower floor')
  assert.deepEqual(warn([row('implement', opus, null)]), [{ kind: 'implement', engine: 'claude', floor: opus }], 'no floor')
  assert.deepEqual(warn([row('implement', null, null)]), [{ kind: 'implement', engine: 'claude', floor: opus }], 'the agent picks')
  assert.deepEqual(warn([row('implement', tier('opus', 'high'), opus)]), [])
  assert.deepEqual(warn([row('other', null, null), row('search', tier('haiku', 'low'))]), [], 'no app floor on these kinds')
  assert.deepEqual(warn([row('test', tier('sonnet', 'low'), null, tier('gpt-b', 'high'))]), [{ kind: 'test', engine: 'codex', floor: codexFloor }])
  assert.deepEqual(warn([row('test', tier('sonnet', 'low'), null, tier('gpt-a', 'low'))]), [{ kind: 'test', engine: 'codex', floor: codexFloor }])
  assert.deepEqual(warn([row('test', tier('sonnet', 'low'), null, tier('gpt-a', 'xhigh'))]), [])
  assert.deepEqual(warn([row('test', tier('sonnet', 'low'), null, tier('gpt-b', 'low'))], null), [], 'no Codex floor')
  for (const kind of ['search', 'docs']) {
    assert.deepEqual(warn([row(kind, tier('sonnet', 'low'), null, tier('gpt-a', 'low'))]), [], `${kind}: the app seeds it below the Codex floor`)
    assert.deepEqual(warn([row(kind, tier('sonnet', 'low'), null, tier('gpt-b', 'high'))]), [], kind)
  }
})

test('an unchanged draft is the same table', () => {
  const a = [row('search', tier('sonnet', 'low'), tier('haiku', 'low')), row('plan', tier('opus', 'medium'), null, tier('gpt-a', 'medium'))]
  const b = JSON.parse(JSON.stringify(a))
  assert.equal(sameTable(a, b), true)
  assert.equal(sameTable([row('other', null, null)], [row('other', null, null, null)]), true, 'Codex absent is none')
  b[0].tier = tier('haiku', 'low')
  assert.equal(sameTable(a, b), false)
  assert.equal(sameTable(a, a.slice(0, 1)), false)
})

test('a refused save reads in the UI language', () => {
  assert.deepEqual(routingTableErrorKey('routing_below_floor:plan: The plan row’s tier sonnet/low is below its floor opus/medium.'), {
    key: 'routing.table.errors.routing_below_floor',
    kind: 'plan',
  })
  assert.deepEqual(routingTableErrorKey(new Error('routing_codex_off:test: The test row…')), { key: 'routing.table.errors.routing_codex_off', kind: 'test' })
  assert.deepEqual(routingTableErrorKey('routing_table_invalid: The table is not a list of task kind rows: x'), {
    key: 'routing.table.errors.routing_table_invalid',
    kind: '',
  })
  assert.equal(routingTableErrorKey('routing_unknown_code:plan: …'), null)
  assert.equal(routingTableErrorKey('model_disabled:claude-x: …'), null)
  assert.equal(routingTableErrorKey('database is locked'), null)
})

test('a removed floor reads as the kind at no floor', () => {
  const opus = tier('opus', 'medium')
  assert.equal(changeText(change('test', opus, opus)), 'test ≥ —')
  assert.equal(changeText(change('other', null, null)), 'other ≥ —', 'a kind with no tier')
  assert.equal(
    changeText({ ...change('implement', opus, opus), codex: { from: tier('gpt-a', 'medium'), to: tier('gpt-a', 'high') } }),
    'implement (codex): gpt-a/medium → gpt-a/high',
    'a Codex move keeps its form: the stored change cannot tell a removed floor beside it',
  )
})

test('with no Codex model on, a Codex cell can only be kept or cleared', () => {
  assert.deepEqual(codexKeepOrClear(tier('gpt-a', 'medium')), ['gpt-a/medium'])
  assert.deepEqual(codexKeepOrClear(null), [], 'no cell: nothing to keep')
  assert.deepEqual(codexKeepOrClear(undefined), [])
})

// ---- The per-row Codex floor (Codex Minimum) ----

test('a Codex floor move reads after the Codex part, in symbols', () => {
  const c = tier('gpt-6.3-astra', 'medium')
  const opus = tier('opus', 'medium')
  const floorMove = (from, to) => ({ from, to })
  assert.equal(
    changeText({ ...change('implement', opus, opus), codex: { from: c, to: c, floor: floorMove(null, c) } }),
    'implement (codex) ≥ gpt-6.3-astra/medium',
    'floor only (startup seeding, a save)',
  )
  assert.equal(
    changeText({
      ...change('review', null, null),
      codex: { from: tier('gpt-x', 'high'), to: tier('gpt-y', 'high'), floor: floorMove(tier('gpt-x', 'medium'), tier('gpt-y', 'medium')) },
    }),
    'review (codex): gpt-x/high → gpt-y/high, ≥ gpt-y/medium',
    'a model turned off moves both',
  )
  assert.equal(changeText({ ...change('docs', opus, opus), codex: { from: c, to: c, floor: floorMove(c, null) } }), 'docs (codex) ≥ —', 'removed')
  const g5 = tier('gpt-5', 'medium')
  assert.equal(
    changeText({ ...change('implement', opus, opus), floor: opus, codex: { from: null, to: g5, floor: floorMove(null, g5) } }),
    'implement ≥ opus/medium, codex — → gpt-5/medium, ≥ gpt-5/medium',
    'a new Codex section merged into the app floor change',
  )
  assert.equal(
    changeText({ ...change('plan', opus, opus), floor: tier('sonnet', 'medium'), codex: { from: g5, to: null, floor: floorMove(g5, null) } }),
    'plan ≥ sonnet/medium, codex gpt-5/medium → —',
    'the floor goes with its Codex cell',
  )
  const seeded = { ...change('review', null, null), codex: { from: c, to: c, floor: floorMove(null, c) } }
  assert.equal(
    noticeSummary([{ ...change('implement', null, null), codex: seeded.codex }, seeded]),
    'implement (codex) ≥ gpt-6.3-astra/medium; review (codex) ≥ gpt-6.3-astra/medium',
  )
})

test('a Codex floor edit is a table change', () => {
  const a = [{ ...row('plan', tier('opus', 'medium'), null, tier('gpt-a', 'high')), codex_floor: tier('gpt-a', 'medium') }]
  const b = [{ ...row('plan', tier('opus', 'medium'), null, tier('gpt-a', 'high')), codex_floor: tier('gpt-b', 'high') }]
  assert.equal(sameTable(a, b), false)
  assert.equal(sameTable([row('plan', null, null, tier('gpt-a', 'high'))], [{ ...row('plan', null, null, tier('gpt-a', 'high')), codex_floor: null }]), true, 'absent is none')
})

test('a Codex row below its own floor reads as a refused save', () => {
  assert.deepEqual(
    routingTableErrorKey("routing_codex_below_floor:review: The review row's Codex tier gpt-a / medium is below its Codex floor gpt-a / high."),
    { key: 'routing.table.errors.routing_codex_below_floor', kind: 'review' },
  )
})

test('a Codex floor on a slug that is off or an effort it lacks blocks the save', () => {
  const o = options()
  const r = (codexFloor, codex = tier('gpt-a', 'high')) => ({ ...row('plan', tier('opus', 'medium'), null, codex), codex_floor: codexFloor })
  assert.deepEqual(rowProblems([r(tier('gpt-off', 'medium'))], o), { plan: 'codex_off' })
  assert.deepEqual(rowProblems([r(tier('gpt-a', 'low'))], o), { plan: 'codex_effort' })
  assert.deepEqual(rowProblems([r(tier('gpt-off', 'medium'))], options({ codex: [] })), {}, 'an unknown list')
  assert.deepEqual(rowProblems([r(tier('gpt-b', 'low'))], o), {})
  assert.deepEqual(rowProblems([r(tier('gpt-off', 'medium'), tier('gpt-a', 'low'))], o), { plan: 'codex_effort' }, 'the cell first')
})

// ---- Effort-only Codex cells (no model: the sub-agent runs on the session's model) ----

const { CODEX_LEVELS, CODEX_SESSION, CODEX_SESSION_TEXT } = await import('../routing.ts')
const effortOnly = (effort) => ({ effort })

test('an effort-only Codex move reads with the session token, never undefined or a bare effort', () => {
  const head = tier('gpt-head', 'low')
  const converted = { ...change('search', null, null), codex: { from: head, to: effortOnly('low'), floor: { from: head, to: null } } }
  const text = changeText(converted)
  assert.equal(text, 'search (codex): gpt-head/low → (session)/low, ≥ —')
  assert.doesNotMatch(text, /undefined|[ >]\/low/)
  assert.notEqual(text, changeText({ ...change('search', null, null), codex: { from: head, to: head, floor: { from: head, to: null } } }))
  assert.equal(CODEX_SESSION_TEXT, '(session)')
  assert.equal(noticeSummary([{ ...change('docs', null, null), codex: { from: null, to: effortOnly('low') } }]), 'docs (codex): — → (session)/low')
})

test('an effort-only cell is a table value of its own', () => {
  assert.notEqual(tierValue(effortOnly('low')), tierValue(tier('gpt-head', 'low')))
  assert.notEqual(tierValue(effortOnly('low')), '')
  assert.deepEqual(parseTierValue(tierValue(effortOnly('low'))), effortOnly('low'))
  const one = (codex) => [row('search', tier('sonnet', 'low'), null, codex)]
  assert.equal(sameTable(one(effortOnly('low')), one(tier('gpt-head', 'low'))), false)
  assert.equal(sameTable(one(effortOnly('low')), one(effortOnly('low'))), true)
  assert.deepEqual(codexKeepOrClear(effortOnly('low')), [tierValue(effortOnly('low'))])
})

test('an effort-only cell is no row problem; an effort outside the levels is', () => {
  const o = options()
  assert.deepEqual(rowProblems([row('search', tier('sonnet', 'low'), null, effortOnly('low'))], o), {})
  assert.deepEqual(rowProblems([row('implement', tier('opus', 'medium'), null, effortOnly('xhigh'))], o), {})
  assert.deepEqual(rowProblems([row('search', tier('sonnet', 'low'), null, effortOnly('minimal'))], o), { search: 'codex_effort' })
  const codexFloor = tier('gpt-a', 'medium')
  const warn = (rows) => floorWarnings(rows, {}, codexFloor)
  assert.deepEqual(warn([row('search', null, null, effortOnly('low')), row('docs', null, null, effortOnly('low'))]), [])
  assert.deepEqual(warn([row('implement', null, null, effortOnly('high'))]), [{ kind: 'implement', engine: 'codex', floor: codexFloor }], 'a warning, not a block')
  assert.deepEqual(codexEffortChoices(o, CODEX_SESSION), CODEX_LEVELS)
})
