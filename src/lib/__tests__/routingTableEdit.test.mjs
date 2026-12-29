// Unit tests for lib/routingTableEdit.ts (Settings › Routing › table edit):
// ladders, disabled Minimum options, clearing a conflicting Minimum, the
// "Choose…" cells and the dots of the current version. Plus the table's wording.
// Run: node --test src/lib/__tests__/routingTableEdit.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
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
const {
  CHOOSE, CHOOSE_VALUE, ENGINE_FIELDS, NONE, changedCells, chooseCount, claudeLadder, codexLadder, compareTiers,
  disabledMinimumEfforts, disabledMinimumModels, draftTable, effortChoices, modelChoices, pickCell, pickInRow, rowDraft,
  rowRule, selectValue, sideText, keepEffort, keepInRow, EDITED_FIELDS, chooseCountByEngine, draftChanged, draftSnapshot,
} = await import('../routingTableEdit.ts')

const tier = (model, effort) => ({ model, effort })
const side = (model, effort) => ({ model, effort })
const options = (over = {}) => ({
  claude: ['haiku', 'sonnet', 'opus'],
  claude_efforts: ['low', 'medium', 'high'],
  codex: [{ slug: 'gpt-a', efforts: ['medium', 'high'] }, { slug: 'gpt-b', efforts: ['low', 'medium', 'high', 'xhigh'] }],
  ...over,
})
const row = (kind, t, floor = null, codex) => ({ kind, tier: t, floor, ...(codex !== undefined && { codex }) })
const CLAUDE = ['haiku', 'sonnet', 'opus']
const EFFORTS = ['low', 'medium', 'high']
const at = (s, cell) => ({ side: s, cell })
const pick = (pair, s, cell, value) => pickCell(claudeLadder, pair, at(s, cell), value, keepEffort)

test('the Claude ladder ranks the model first, then the effort', () => {
  assert.ok(compareTiers(claudeLadder, tier('opus', 'low'), tier('sonnet', 'high')) > 0)
  assert.ok(compareTiers(claudeLadder, tier('sonnet', 'low'), tier('sonnet', 'medium')) < 0)
  assert.equal(compareTiers(claudeLadder, tier('sonnet', 'medium'), tier('sonnet', 'medium')), 0)
  assert.equal(compareTiers(claudeLadder, tier('mythos', 'low'), tier('sonnet', 'low')), null, 'an unknown model')
  assert.equal(compareTiers(claudeLadder, tier('sonnet', 'max'), tier('sonnet', 'low')), null, 'an unknown effort on the same model')
})

test('the Codex ladder ranks a slug by its place in the list, then the effort by level', () => {
  const l = codexLadder(options())
  assert.ok(compareTiers(l, tier('gpt-a', 'medium'), tier('gpt-b', 'xhigh')) > 0, 'earlier in the list is higher')
  assert.ok(compareTiers(l, tier('gpt-b', 'high'), tier('gpt-b', 'xhigh')) < 0)
  assert.equal(compareTiers(l, tier('gpt-off', 'high'), tier('gpt-b', 'low')), null, 'a slug not listed')
  assert.equal(compareTiers(l, tier('gpt-b', 'ultra'), tier('gpt-b', 'low')), null, 'an effort outside the levels')
})

test('Minimum models above a complete Default are disabled', () => {
  assert.deepEqual(disabledMinimumModels(claudeLadder, side('sonnet', 'medium'), CLAUDE), ['opus'])
  assert.deepEqual(disabledMinimumModels(claudeLadder, side('haiku', 'low'), CLAUDE), ['sonnet', 'opus'])
  assert.deepEqual(disabledMinimumModels(claudeLadder, null, CLAUDE), [], 'the agent picks')
  assert.deepEqual(disabledMinimumModels(claudeLadder, side('sonnet', CHOOSE), CLAUDE), [], 'Default effort to choose')
  assert.deepEqual(disabledMinimumModels(claudeLadder, side(CHOOSE, 'low'), CLAUDE), [], 'Default model to choose')
  assert.deepEqual(disabledMinimumModels(claudeLadder, side('mythos', 'low'), CLAUDE), [], 'not comparable')
})

test('Minimum efforts above the Default are disabled only on the same model', () => {
  assert.deepEqual(disabledMinimumEfforts(claudeLadder, side('sonnet', 'medium'), side('sonnet', 'low'), EFFORTS), ['high'])
  assert.deepEqual(disabledMinimumEfforts(claudeLadder, side('sonnet', 'medium'), side('haiku', 'high'), EFFORTS), [])
  assert.deepEqual(disabledMinimumEfforts(claudeLadder, side('sonnet', 'medium'), null, EFFORTS), [])
  assert.deepEqual(disabledMinimumEfforts(claudeLadder, null, side('sonnet', 'low'), EFFORTS), [])
  assert.deepEqual(disabledMinimumEfforts(claudeLadder, side('sonnet', CHOOSE), side('sonnet', 'low'), EFFORTS), [])
})

test('the Codex ladder disables by list place and level', () => {
  const o = options()
  const l = codexLadder(o)
  assert.deepEqual(disabledMinimumModels(l, side('gpt-b', 'high'), modelChoices('codex', o)), ['gpt-a'])
  assert.deepEqual(disabledMinimumModels(l, side('gpt-a', 'high'), modelChoices('codex', o)), [])
  assert.deepEqual(disabledMinimumEfforts(l, side('gpt-a', 'medium'), side('gpt-a', 'medium'), effortChoices('codex', o, 'gpt-a')), ['high'])
  assert.deepEqual(disabledMinimumModels(l, side('gpt-off', 'high'), modelChoices('codex', o)), [], 'a slug not listed')
  assert.deepEqual(disabledMinimumEfforts(l, side('gpt-b', 'ultra'), side('gpt-b', 'low'), effortChoices('codex', o, 'gpt-b')), [])
})

test('a Default below the Minimum clears the whole Minimum, once', () => {
  const opus = side('opus', 'medium')
  let r = pick({ tier: opus, floor: opus }, 'tier', 'model', 'sonnet')
  assert.deepEqual(r.pair, { tier: side('sonnet', 'medium'), floor: side(CHOOSE, CHOOSE) })
  assert.deepEqual(r.cleared, { what: 'pair', before: 'opus / medium' })

  r = pick({ tier: side('sonnet', 'high'), floor: side('sonnet', 'medium') }, 'tier', 'effort', 'low')
  assert.deepEqual(r.pair.floor, side(CHOOSE, CHOOSE))
  assert.deepEqual(r.cleared, { what: 'pair', before: 'sonnet / medium' })

  r = pick({ tier: opus, floor: side('opus', CHOOSE) }, 'tier', 'model', 'sonnet')
  assert.deepEqual(r.cleared, { what: 'pair', before: 'opus' }, 'only the cells that had a value')

  r = pick({ tier: opus, floor: side('sonnet', 'low') }, 'tier', 'model', 'sonnet')
  assert.equal(r.cleared, null, 'no conflict')
  assert.deepEqual(r.pair.floor, side('sonnet', 'low'))

  r = pick({ tier: side('mythos', 'low'), floor: side('sonnet', 'low') }, 'tier', 'effort', 'medium')
  assert.equal(r.cleared, null, 'not comparable')

  r = pick({ tier: opus, floor: opus }, 'tier', 'model', NONE)
  assert.deepEqual(r.pair, { tier: null, floor: opus }, 'the agent picks: nothing to compare')
  assert.equal(r.cleared, null)
})

test('a Minimum model equal to the Default with a higher effort clears only that effort', () => {
  const r = pick({ tier: side('sonnet', 'medium'), floor: side('haiku', 'high') }, 'floor', 'model', 'sonnet')
  assert.deepEqual(r.pair.floor, side('sonnet', CHOOSE))
  assert.deepEqual(r.cleared, { what: 'effort', before: 'high' })
  const ok = pick({ tier: side('sonnet', 'medium'), floor: side('haiku', 'low') }, 'floor', 'model', 'sonnet')
  assert.deepEqual(ok.pair.floor, side('sonnet', 'low'))
  assert.equal(ok.cleared, null)
})

test('a cleared Minimum does not come back', () => {
  const opus = side('opus', 'medium')
  const first = pick({ tier: opus, floor: opus }, 'tier', 'model', 'sonnet')
  const back = pick(first.pair, 'tier', 'model', 'opus')
  assert.deepEqual(back.pair.floor, side(CHOOSE, CHOOSE))
  assert.equal(back.cleared, null)
})

test('a model on an empty side asks for its effort; Codex derives it', () => {
  assert.deepEqual(pick({ tier: null, floor: null }, 'tier', 'model', 'sonnet').pair.tier, side('sonnet', CHOOSE))
  assert.deepEqual(pick({ tier: null, floor: null }, 'floor', 'model', 'sonnet').pair.floor, side('sonnet', CHOOSE))
  const o = options()
  const codexRow = (codex) => rowDraft(row('plan', tier('opus', 'medium'), null, codex), o)
  let r = pickInRow(codexRow(null), 'codex', at('tier', 'model'), 'gpt-a', o)
  assert.deepEqual(r.row.codex, side('gpt-a', 'medium'))
  r = pickInRow(codexRow(tier('gpt-b', 'xhigh')), 'codex', at('tier', 'model'), 'gpt-a', o)
  assert.deepEqual(r.row.codex, side('gpt-a', 'high'), 'nearest effort the slug takes')
  r = pickInRow(codexRow(tier('gpt-b', 'xhigh')), 'codex', at('tier', 'model'), NONE, o)
  assert.equal(r.row.codex, null)
  assert.equal(r.cleared, null)
  r = pickInRow(codexRow(tier('gpt-b', 'xhigh')), 'codex', at('tier', 'effort'), 'low', o)
  assert.deepEqual(r.row.codex, side('gpt-b', 'low'))
  assert.deepEqual(r.row.tier, side('opus', 'medium'), 'the Claude cells are left alone')
})

test('a Claude pick in a row goes through the Claude pair', () => {
  const o = options()
  const d = rowDraft(row('review', tier('opus', 'medium'), tier('opus', 'medium')), o)
  const r = pickInRow(d, 'claude', at('tier', 'model'), 'sonnet', o)
  assert.deepEqual(r.row.floor, side(CHOOSE, CHOOSE))
  assert.deepEqual(r.cleared, { what: 'pair', before: 'opus / medium' })
  assert.deepEqual(d.floor, side('opus', 'medium'), 'the row picked from is not changed')
})

test('cells to choose block the table on both engines', () => {
  const o = options()
  const a = { ...rowDraft(row('review', tier('opus', 'medium'), null, tier('gpt-a', 'high')), o), floor: side(CHOOSE, CHOOSE) }
  const b = { ...rowDraft(row('plan', tier('opus', 'medium'), null, tier('gpt-a', 'high')), o), codex: side(CHOOSE, 'high') }
  assert.equal(chooseCount([a, b]), 3)
  assert.equal(draftTable([a, b]), null)
  assert.equal(rowRule(a), null)
  const full = [{ ...a, floor: side('sonnet', 'low') }, { ...b, codex: side('gpt-b', 'high') }]
  assert.equal(chooseCount(full), 0)
  assert.deepEqual(draftTable(full), [
    { ...row('review', tier('opus', 'medium'), tier('sonnet', 'low'), tier('gpt-a', 'high')), codex_floor: null },
    { ...row('plan', tier('opus', 'medium'), null, tier('gpt-b', 'high')), codex_floor: null },
  ])
})

test('editing starts a model that is off at "Choose…"', () => {
  const o = options({ claude: ['sonnet', 'opus'] })
  const d = rowDraft(row('search', tier('haiku', 'low'), tier('sonnet', 'low')), o)
  assert.deepEqual(d.tier, side(CHOOSE, 'low'), 'the effort is kept')
  assert.deepEqual(d.floor, side('sonnet', 'low'))
  assert.deepEqual(rowDraft(row('plan', null, null, tier('gpt-off', 'medium')), o).codex, side(CHOOSE, 'medium'))
  assert.deepEqual(
    rowDraft(row('plan', null, null, tier('gpt-off', 'medium')), options({ codex: [] })).codex,
    side('gpt-off', 'medium'),
    'an empty Codex list may be unknown: kept',
  )
  assert.deepEqual(rowDraft(row('search', tier('haiku', 'low'))).tier, side('haiku', 'low'), 'view: as stored')
  const other = rowDraft(row('other', null, null))
  assert.deepEqual([other.tier, other.floor, other.codex], [null, null, null])
})

test('saving writes the Codex Minimum with the other edited fields', () => {
  const extra = { model: 'gpt-a', effort: 'medium' }
  const out = rowRule(rowDraft({ ...row('plan', tier('opus', 'medium'), null, tier('gpt-a', 'high')), codex_floor: extra }, options()))
  assert.deepEqual(out, { kind: 'plan', tier: tier('opus', 'medium'), floor: null, codex: tier('gpt-a', 'high'), codex_floor: extra })
  assert.deepEqual(rowRule(rowDraft(row('other', null, null))), { kind: 'other', tier: null, floor: null, codex: null, codex_floor: null })
})

test('select values and side text', () => {
  assert.equal(selectValue(null, 'model'), NONE)
  assert.equal(selectValue(side(CHOOSE, 'low'), 'model'), CHOOSE_VALUE)
  assert.equal(selectValue(side('opus', 'low'), 'effort'), 'low')
  assert.equal(sideText(side('opus', 'medium')), 'opus / medium')
  assert.equal(sideText(side('opus', CHOOSE)), 'opus')
  assert.equal(sideText(side(CHOOSE, 'high')), 'high')
  assert.equal(sideText(tier('sonnet', 'low')), 'sonnet / low')
  assert.equal(sideText(null), '')
})

test('the dots come from the current version only', () => {
  const s = tier('sonnet', 'low')
  const v3 = { version: 3, created_at: '', source: 'model_off', text: '', changes: [{ kind: 'search', from: s, to: s, basis: null, floor: s }] }
  assert.deepEqual(changedCells(v3), { search: { floor: {} } }, 'dev DB v3: only search Minimum')
  const moved = { ...v3, changes: [{ kind: 'test', from: tier('sonnet', 'medium'), to: s, basis: null }] }
  assert.deepEqual(changedCells(moved), { test: { tier: { before: tier('sonnet', 'medium') } } })
  const codex = { ...v3, changes: [{ kind: 'plan', from: null, to: null, basis: null, codex: { from: null, to: tier('gpt-a', 'medium') } }] }
  assert.deepEqual(changedCells(codex), { plan: { codex: { before: null } } })
  const removed = { ...v3, changes: [{ kind: 'docs', from: s, to: s, basis: null }] }
  assert.deepEqual(changedCells(removed), { docs: { floor: {} } }, 'a removed floor')
  assert.deepEqual(changedCells(undefined), {})
})

// ---- The table's wording (Default / Minimum / No minimum) ----

const locale = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/routing.json`, import.meta.url), 'utf8'))
// Placeholders (`{floor}`) are names, not words the user reads.
const strings = (node) => (typeof node === 'string' ? [node.replace(/\{\w+\}/g, '')] : Object.values(node).flatMap(strings))
const fill = (text, params) => text.replace(/\{(\w+)\}/g, (_, k) => params[k])

test('the table says Default / Minimum, never tier or floor', () => {
  const vi = locale('vi').table
  const en = locale('en').table
  for (const s of strings(vi)) {
    assert.doesNotMatch(s, /(^|[^\p{L}])(bậc|sàn)(?=[^\p{L}]|$)/iu, s)
    assert.ok(!s.includes('Không có sàn'), s)
  }
  for (const s of strings(en)) assert.doesNotMatch(s, /\b(floor|tiers?|no floor)\b/i, s)
  assert.equal(vi.noFloor, 'Không giới hạn')
  assert.equal(en.noFloor, 'No minimum')
  assert.deepEqual(vi.groups, { default: 'Mặc định', minimum: 'Tối thiểu' })
  assert.deepEqual(en.groups, { default: 'Default', minimum: 'Minimum' })
  for (const t of [vi, en]) {
    assert.equal(t.problems.below_floor, undefined)
    assert.equal(t.columns.source, undefined)
  }
})

test('the toasts, warnings and the refused save read as agreed', () => {
  const vi = locale('vi').table
  const en = locale('en').table
  assert.equal(fill(vi.clearedMinimum, { kind: 'review', value: 'opus / medium' }), 'review: đã bỏ mức Tối thiểu opus / medium vì cao hơn mức Mặc định vừa chọn. Chọn lại để lưu.')
  assert.equal(fill(en.clearedMinimum, { kind: 'review', value: 'opus / medium' }), 'review: cleared the Minimum opus / medium because it is above the Default you picked. Pick it again to save.')
  assert.equal(fill(vi.clearedMinimumEffort, { kind: 'review', value: 'high' }), 'review: đã bỏ effort Tối thiểu high vì cao hơn effort Mặc định. Chọn lại để lưu.')
  assert.equal(fill(en.clearedMinimumEffort, { kind: 'review', value: 'high' }), 'review: cleared the Minimum effort high because it is above the Default effort. Pick it again to save.')
  assert.equal(vi.warnApp, '{kind}: thấp hơn mức Tối thiểu của app {floor}.')
  assert.equal(en.warnApp, "{kind}: below the app's Minimum {floor}.")
  assert.equal(vi.errors.routing_below_floor, 'Mức Mặc định của dòng {kind} thấp hơn mức Tối thiểu của nó.')
  assert.equal(en.errors.routing_below_floor, "The {kind} row's Default is below its Minimum.")
  assert.equal(vi.chooseLeft, 'Còn {n} ô chưa chọn | Còn {n} ô chưa chọn')
  assert.equal(en.chooseLeft, '{n} cell left to choose | {n} cells left to choose')
})

// ---- The Codex Minimum (per-row Codex floor) ----

const codexOptions = () =>
  options({
    codex: [
      { slug: 'gpt-a', efforts: ['medium', 'high'] },
      { slug: 'gpt-b', efforts: ['low', 'medium', 'high', 'xhigh'] },
      { slug: 'gpt-c', efforts: ['low', 'medium', 'high', 'xhigh'] },
    ],
  })
const codexDraft = (codex, codexFloor, o = options()) =>
  rowDraft({ ...row('review', tier('opus', 'medium'), null, codex), codex_floor: codexFloor }, o)

test('the Codex Minimum is an edited field of the Codex engine', () => {
  assert.ok(EDITED_FIELDS.includes('codex_floor'))
  assert.equal(ENGINE_FIELDS.codex.floor, 'codex_floor')
})

test('editing starts a Codex Minimum that is off at "Choose…", unless the list is unknown', () => {
  assert.deepEqual(codexDraft(tier('gpt-a', 'high'), tier('gpt-off', 'medium')).codex_floor, side(CHOOSE, 'medium'))
  assert.deepEqual(codexDraft(tier('gpt-a', 'high'), tier('gpt-off', 'medium'), options({ codex: [] })).codex_floor, side('gpt-off', 'medium'))
  assert.deepEqual(rowDraft({ ...row('review', null, null, tier('gpt-a', 'high')), codex_floor: tier('gpt-off', 'medium') }).codex_floor, side('gpt-off', 'medium'), 'view')
  assert.equal(rowDraft(row('review', null, null, tier('gpt-a', 'high'))).codex_floor, null, 'absent')
})

test('a Codex Minimum to choose blocks the save and is counted', () => {
  const d = { ...codexDraft(tier('gpt-a', 'high'), tier('gpt-a', 'medium')), codex_floor: side('gpt-b', CHOOSE) }
  assert.equal(rowRule(d), null)
  assert.equal(chooseCount([d]), 1)
  assert.deepEqual(rowRule(codexDraft(tier('gpt-a', 'high'), tier('gpt-a', 'medium'))).codex_floor, tier('gpt-a', 'medium'))
})

test('the Codex Minimum is limited by the Codex Default on the list order', () => {
  const o = codexOptions()
  const l = codexLadder(o)
  const models = modelChoices('codex', o)
  assert.deepEqual(disabledMinimumModels(l, side('gpt-b', 'high'), models), ['gpt-a'])
  assert.deepEqual(disabledMinimumEfforts(l, side('gpt-a', 'medium'), side('gpt-a', null), effortChoices('codex', o, 'gpt-a')), ['high'])
  assert.deepEqual(disabledMinimumEfforts(l, side('gpt-b', 'medium'), side('gpt-b', 'low'), effortChoices('codex', o, 'gpt-b')), ['high', 'xhigh'])
  assert.deepEqual(disabledMinimumModels(l, side('gpt-off', 'medium'), models), [], 'a Default slug not listed')
})

test('a Codex pick clears a Minimum the new Default is below', () => {
  let o = options()
  let r = pickInRow(codexDraft(tier('gpt-a', 'high'), tier('gpt-a', 'medium'), o), 'codex', at('tier', 'model'), 'gpt-b', o)
  assert.deepEqual(r.row.codex_floor, side(CHOOSE, CHOOSE))
  assert.deepEqual(r.cleared, { what: 'pair', before: 'gpt-a / medium' })
  o = codexOptions()
  r = pickInRow(codexDraft(tier('gpt-b', 'medium'), tier('gpt-c', 'xhigh'), o), 'codex', at('floor', 'model'), 'gpt-b', o)
  assert.deepEqual(r.row.codex_floor, side('gpt-b', CHOOSE))
  assert.deepEqual(r.cleared, { what: 'effort', before: 'xhigh' })
  r = pickInRow(codexDraft(tier('gpt-b', 'medium'), tier('gpt-off', 'xhigh'), o), 'codex', at('tier', 'effort'), 'low', o)
  assert.equal(r.cleared, null, 'a Minimum slug not listed cannot be compared')
})

test('a new Codex Default brings its Minimum; no Codex drops it', () => {
  const o = options()
  let r = pickInRow(codexDraft(null, null, o), 'codex', at('tier', 'model'), 'gpt-a', o)
  assert.deepEqual(r.row.codex, side('gpt-a', 'medium'))
  assert.deepEqual(r.row.codex_floor, side('gpt-a', 'medium'))
  assert.notEqual(r.row.codex_floor, r.row.codex, 'a copy')
  assert.equal(r.cleared, null)
  r = pickInRow(codexDraft(tier('gpt-b', 'high'), tier('gpt-b', 'medium'), o), 'codex', at('tier', 'model'), NONE, o)
  assert.deepEqual([r.row.codex, r.row.codex_floor], [null, null])
  r = pickInRow(codexDraft(tier('gpt-b', 'high'), tier('gpt-b', 'medium'), o), 'codex', at('tier', 'model'), 'gpt-a', o)
  assert.deepEqual(r.row.codex_floor, side('gpt-b', 'medium'), 'a higher Default leaves the Minimum')
  assert.equal(r.cleared, null)
})

test('an empty Codex Minimum on the Default slug takes the Default effort', () => {
  const o = codexOptions()
  let r = pickInRow(codexDraft(tier('gpt-b', 'low'), null, o), 'codex', at('floor', 'model'), 'gpt-b', o)
  assert.deepEqual(r.row.codex_floor, side('gpt-b', 'low'))
  assert.equal(r.cleared, null)
  r = pickInRow(codexDraft(tier('gpt-b', 'low'), null, o), 'codex', at('floor', 'model'), 'gpt-c', o)
  assert.deepEqual(r.row.codex_floor, side('gpt-c', 'medium'))
  assert.equal(r.cleared, null)
})

test('with the Codex list unknown a Codex cell is kept or cleared, the Minimum with its Default', () => {
  const d = codexDraft(tier('gpt-a', 'high'), tier('gpt-a', 'medium'), options({ codex: [] }))
  let r = keepInRow(d, 'codex', '')
  assert.deepEqual([r.codex, r.codex_floor], [null, null])
  r = keepInRow(d, 'codex_floor', '')
  assert.deepEqual([r.codex, r.codex_floor], [side('gpt-a', 'high'), null])
  r = keepInRow(r, 'codex_floor', 'gpt-a/medium')
  assert.deepEqual(r.codex_floor, side('gpt-a', 'medium'))
  assert.deepEqual(d.codex_floor, side('gpt-a', 'medium'), 'the row kept from is not changed')
})

test('the dots mark a Codex Minimum move and a Codex Default only when it moved', () => {
  const c = tier('gpt-6.3-astra', 'medium')
  const T = tier('opus', 'medium')
  const version = (changes) => ({ version: 4, created_at: '', source: 'app', text: '', changes })
  const floorOnly = (kind) => ({ kind, from: T, to: T, basis: null, codex: { from: c, to: c, floor: { from: null, to: c } } })
  assert.deepEqual(changedCells(version([floorOnly('implement')])), { implement: { codex_floor: { before: null } } })
  const both = { kind: 'review', from: null, to: null, basis: null, codex: { from: tier('gpt-x', 'high'), to: tier('gpt-y', 'high'), floor: { from: tier('gpt-x', 'medium'), to: tier('gpt-y', 'medium') } } }
  assert.deepEqual(changedCells(version([both])), { review: { codex: { before: tier('gpt-x', 'high') }, codex_floor: { before: tier('gpt-x', 'medium') } } })
  const moveOnly = { kind: 'plan', from: null, to: null, basis: null, codex: { from: tier('gpt-x', 'high'), to: tier('gpt-y', 'high') } }
  assert.deepEqual(changedCells(version([moveOnly])), { plan: { codex: { before: tier('gpt-x', 'high') } } })
  // A dev database after the startup seeding: seeded rows have from == to.
  const seeded = { kind: 'review', from: null, to: null, basis: null, codex: { from: c, to: c, floor: { from: null, to: c } } }
  assert.deepEqual(changedCells(version([floorOnly('implement'), seeded, { ...seeded, kind: 'plan' }])), {
    implement: { codex_floor: { before: null } },
    review: { codex_floor: { before: null } },
    plan: { codex_floor: { before: null } },
  })
})

test('the Codex Minimum wording: refused save, the app-floor warning, the unknown list', () => {
  const vi = locale('vi').table
  const en = locale('en').table
  assert.equal(vi.errors.routing_codex_below_floor, 'Mức Mặc định Codex của dòng {kind} thấp hơn mức Tối thiểu của nó.')
  assert.equal(en.errors.routing_codex_below_floor, "The {kind} row's Codex Default is below its Minimum.")
  assert.equal(vi.warnCodex, '{kind}: Codex thấp hơn mức Tối thiểu của app {floor}.')
  assert.equal(en.warnCodex, "{kind}: Codex below the app's Minimum {floor}.")
  assert.equal(
    vi.codexUnknown,
    'Không có model Codex nào đang bật, hoặc Codex chưa liệt kê model (Cài đặt › Model): các ô Codex chỉ giữ nguyên hoặc xoá. Nếu mọi model Codex đều tắt, giữ ô Codex có ghi model sẽ khiến Lưu bị từ chối.',
  )
  assert.equal(
    en.codexUnknown,
    'No Codex model is on, or Codex has not listed its models yet (Settings › Model): the Codex cells can only be kept or cleared. If every Codex model is off, a kept cell that names a model makes Save fail.',
  )
})

test('cells left to choose are counted per engine; the sum is the total', () => {
  const codexRow = { kind: 'review', tier: tier('opus', 'high'), floor: null, codex: tier('gpt-a', 'high'), codex_floor: null }
  const d = rowDraft(codexRow)
  const rows = [
    { ...d, tier: side(CHOOSE, 'high'), floor: side('sonnet', CHOOSE), codex: side(CHOOSE, 'high'), codex_floor: side('gpt-b', CHOOSE) },
    rowDraft(row('plan', tier('sonnet', 'medium'))),
  ]
  assert.deepEqual(chooseCountByEngine(rows), { claude: 2, codex: 2 })
  assert.equal(chooseCountByEngine(rows).claude + chooseCountByEngine(rows).codex, chooseCount(rows))
  assert.deepEqual(chooseCountByEngine([rowDraft(codexRow)]), { claude: 0, codex: 0 })
})

test('a draft is changed only when it differs from what is stored, or from its start while a cell is to choose', () => {
  const stored = [row('plan', tier('sonnet', 'medium'), tier('haiku', 'low')), row('review', tier('opus', 'high'))]
  const start = (rows) => rows.map((r) => rowDraft(r))
  const same = start(stored)
  assert.equal(draftChanged(same, stored, ''), false, 'untouched complete draft')
  const one = start(stored)
  one[0] = { ...one[0], tier: side('opus', 'medium') }
  assert.equal(draftChanged(one, stored, ''), true, 'one cell changed')
  one[0] = { ...one[0], tier: side('sonnet', 'medium') }
  assert.equal(draftChanged(one, stored, ''), false, 'changed back')
  // A model turned off became CHOOSE at edit start: opening the edit is not a change.
  const opened = start(stored)
  opened[1] = { ...opened[1], tier: side(CHOOSE, 'high') }
  const snap = draftSnapshot(opened)
  assert.equal(draftChanged(opened, stored, snap), false, 'CHOOSE draft equal to its start')
  const edited = opened.map((r) => ({ ...r }))
  edited[0] = { ...edited[0], floor: null }
  assert.equal(draftChanged(edited, stored, snap), true, 'CHOOSE draft with another cell changed')
})

// ---- Effort-only Codex cells ("Same as the session") ----

const { CODEX_SESSION, codexKeepOrClear } = await import('../routing.ts')
const { keepLabel } = await import('../routingTableEdit.ts')
const effortOnly = (effort) => ({ effort })
const SESSION = 'Same as the session'
const searchRow = (codex) => ({ kind: 'search', tier: tier('sonnet', 'low'), floor: null, codex, codex_floor: null })

test('an effort-only cell drafts as the session choice and saves without a model', () => {
  for (const o of [undefined, options(), options({ codex: [] })]) {
    assert.deepEqual(rowDraft(searchRow(effortOnly('low')), o).codex, side(CODEX_SESSION, 'low'))
  }
  const saved = rowRule(rowDraft(searchRow(effortOnly('low')), options()))
  assert.deepEqual(saved.codex, effortOnly('low'))
  assert.equal(saved.codex_floor, null)
  assert.deepEqual(effortChoices('codex', options(), CODEX_SESSION), ['low', 'medium', 'high', 'xhigh'])
})

test('a slug turns an effort-only cell into a normal one; the session choice turns it back', () => {
  const o = options()
  let r = pickInRow(rowDraft(searchRow(effortOnly('low')), o), 'codex', at('tier', 'model'), 'gpt-b', o)
  assert.deepEqual([r.row.codex, r.row.codex_floor], [side('gpt-b', 'low'), null], 'the Minimum stays empty')
  r = pickInRow(r.row, 'codex', at('floor', 'model'), 'gpt-b', o)
  assert.deepEqual(r.row.codex_floor, side('gpt-b', 'low'))
  r = pickInRow(r.row, 'codex', at('tier', 'model'), CODEX_SESSION, o)
  assert.deepEqual([r.row.codex, r.row.codex_floor, r.cleared], [side(CODEX_SESSION, 'low'), null, null])
  assert.deepEqual(rowRule(r.row).codex, effortOnly('low'))
  r = pickInRow(r.row, 'codex', at('tier', 'effort'), 'xhigh', o)
  assert.deepEqual(rowRule(r.row).codex, effortOnly('xhigh'))
  // An empty cell: effort medium, no Minimum.
  r = pickInRow(rowDraft(row('test', tier('sonnet', 'medium')), o), 'codex', at('tier', 'model'), CODEX_SESSION, o)
  assert.deepEqual([r.row.codex, r.row.codex_floor], [side(CODEX_SESSION, 'medium'), null])
})

test('the dots and the side text show an effort-only cell by the session label', () => {
  const head = tier('gpt-head', 'low')
  const change = { kind: 'search', from: null, to: null, basis: null, codex: { from: head, to: effortOnly('low'), floor: { from: head, to: null } } }
  const version = { version: 5, created_at: '', source: 'app', text: '', changes: [change] }
  assert.deepEqual(changedCells(version), { search: { codex: { before: head }, codex_floor: { before: head } } })
  const back = { ...change, codex: { from: effortOnly('low'), to: head } }
  assert.deepEqual(changedCells({ ...version, changes: [back] }), { search: { codex: { before: effortOnly('low') } } })
  assert.equal(sideText(effortOnly('low'), SESSION), 'Same as the session / low')
  assert.equal(sideText(side(CODEX_SESSION, 'low'), SESSION), 'Same as the session / low')
  assert.equal(sideText(head, SESSION), 'gpt-head / low')
})

test('with the Codex list unknown an effort-only cell is kept or cleared, by the session label', () => {
  const keep = codexKeepOrClear(effortOnly('low'))
  assert.equal(keep.length, 1)
  assert.equal(keepLabel(keep[0], SESSION), 'Same as the session / low')
  assert.equal(keepLabel('gpt-a/high', SESSION), 'gpt-a/high')
  const d = rowDraft(searchRow(effortOnly('low')), options({ codex: [] }))
  let r = keepInRow(d, 'codex', '')
  assert.deepEqual([r.codex, r.codex_floor], [null, null])
  r = keepInRow(r, 'codex', keep[0])
  assert.deepEqual(r.codex, side(CODEX_SESSION, 'low'))
  assert.deepEqual(rowRule(r).codex, effortOnly('low'))
  assert.deepEqual(codexKeepOrClear(null), [], 'an empty cell: nothing to create')
})
