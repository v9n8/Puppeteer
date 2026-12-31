// Unit tests for lib/scheduleRunWith.ts (Schedules drawer "Runs with" + issue chips).
// Run: node --test src/lib/__tests__/scheduleRunWith.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { emptyForm } from '../schedules.ts'
import {
  accountPinMissing,
  bannerDetail,
  checkedEngine,
  dropGoneModel,
  fieldStillUsable,
  issueFieldCount,
  issuesByField,
  issueView,
  patchForEngine,
  pinsForEngine,
  visibleIssues,
  withModelLabels,
} from '../scheduleRunWith.ts'

const issue = (code, field, params = {}, severity = 'warning') => ({ code, severity, field, params })
const engineIssue = (reason, engine = 'codex') => issue('schedule_engine_unavailable', 'engine', { engine, reason, schedule: 'S' }, 'error')
const pinMissing = issue('schedule_account_pin_missing', 'account', { account: '6f1c-uuid', engine: 'claude' })
const needsLogin = issue('schedule_account_needs_login', 'account', { account: 'Work', source: 'schedule' })
const modelGone = (replacement) => issue('schedule_model_unlisted', 'model', { model: 'claude-opus-4-1', replacement, source: 'schedule' })

test('issueView: each code gets its chip and field words, an error reads destructive, a warning warning', () => {
  for (const reason of ['cli_missing', 'unknown_engine', 'no_model']) {
    const v = issueView(engineIssue(reason))
    assert.equal(v.tone, 'destructive')
    assert.deepEqual(v.chip, { key: 'schedules.issues.schedule_engine_unavailable.chip', params: { engine: 'Codex' } })
    assert.deepEqual(v.field, { key: `schedules.issues.schedule_engine_unavailable.field.${reason}`, params: { engine: 'Codex' } })
  }
  assert.equal(issueView(engineIssue('cli_missing', 'gemini')).chip.params.engine, 'gemini', 'an unknown engine keeps its value')
  assert.equal(issueView(engineIssue('later_reason')).field.key, 'schedules.issues.schedule_engine_unavailable.field.cli_missing')

  const missing = issueView(pinMissing)
  assert.equal(missing.tone, 'warning')
  assert.deepEqual(missing.chip, { key: 'schedules.issues.schedule_account_pin_missing.chip', params: {} })
  assert.deepEqual(missing.field.params, {}, 'the dangling id is never shown')
  assert.equal(missing.relogin, false)

  const login = issueView(needsLogin)
  assert.deepEqual(login.chip, { key: 'schedules.issues.schedule_account_needs_login.chip', params: { account: 'Work' } })
  assert.deepEqual(login.field, { key: 'schedules.issues.schedule_account_needs_login.field', params: { account: 'Work' } })
  assert.equal(login.relogin, true)

  const replaced = issueView(modelGone('claude-opus-4-5'))
  assert.deepEqual(replaced.chip, { key: 'schedules.issues.schedule_model_unlisted.chip', params: { model: 'claude-opus-4-1', replacement: 'claude-opus-4-5' } })
  assert.equal(replaced.field.key, 'schedules.issues.schedule_model_unlisted.field')
  const none = issueView(modelGone(''))
  assert.equal(none.chip.key, 'schedules.issues.schedule_model_unlisted.chipNoReplacement')
  assert.equal(none.field.key, 'schedules.issues.schedule_model_unlisted.fieldNoReplacement')

  const unknown = issueView(issue('schedule_effort_later', 'effort', {}, 'error'))
  assert.deepEqual([unknown.chip.key, unknown.field.key, unknown.tone], ['schedules.issues.unknown.chip', 'schedules.issues.unknown.field', 'destructive'])
})

test('issuesByField: findings grouped per field, the worst tone wins; the banner counts fields', () => {
  const list = [pinMissing, needsLogin, engineIssue('cli_missing')]
  const by = issuesByField(list)
  assert.equal(by.account.tone, 'warning')
  assert.equal(by.account.items.length, 2)
  assert.equal(by.engine.tone, 'destructive')
  assert.equal(by.model, undefined)
  assert.equal(issueFieldCount(list), 2)
  assert.equal(issueFieldCount([]), 0)
  const mixed = issuesByField([issue('x', 'model'), issue('y', 'model', {}, 'error')])
  assert.equal(mixed.model.tone, 'destructive', 'an error after a warning still wins')
  // A field this editor does not know is not outlined, but the banner still counts it.
  const later = [issue('z', 'sandbox'), issue('w', 'constructor')]
  assert.deepEqual(issuesByField(later), {})
  assert.equal(issueFieldCount(later), 2)
})

test('visibleIssues: a finding goes once its field, the engine, or the followed Project changes; back again shows it', () => {
  const saved = { ...emptyForm('p1'), engine: 'claude', account_id: 'acc', model: 'claude-opus-4-1', effort: 'high' }
  const followModel = issue('schedule_model_unlisted', 'model', { model: 'x', replacement: 'y', source: 'project' })
  const list = [engineIssue('cli_missing', 'claude'), pinMissing, modelGone('y')]
  assert.deepEqual(visibleIssues(list, saved, saved), list)
  assert.deepEqual(visibleIssues(undefined, saved, saved), [], 'a save result has none')
  assert.deepEqual(visibleIssues(list, { ...saved, model: 'claude-sonnet-4-5' }, saved), [list[0], list[1]])
  assert.deepEqual(visibleIssues(list, { ...saved, account_id: '' }, saved), [list[0], list[2]])
  assert.deepEqual(visibleIssues(list, { ...saved, engine: 'codex', account_id: '', model: '' }, saved), [], 'the engine changed: every finding goes')
  assert.deepEqual(visibleIssues(list, { ...saved, model: 'claude-opus-4-1' }, saved), list, 'changed back')
  const following = { ...saved, model: '' }
  assert.deepEqual(visibleIssues([followModel], { ...following, project_id: 'p2' }, following), [], 'it followed the old Project')
  assert.deepEqual(visibleIssues([pinMissing], { ...saved, project_id: 'p2' }, saved), [pinMissing], 'an own pin stays')
  assert.deepEqual(visibleIssues([issue('z', 'sandbox')], { ...saved, engine: 'codex' }, saved).length, 1, 'an unknown field is kept')
})

test('fieldStillUsable: only a pinned field with no finding, while another choice has one', () => {
  assert.equal(fieldStillUsable([needsLogin], 'effort', 'high'), true)
  assert.equal(fieldStillUsable([needsLogin], 'effort', ''), false, 'it follows the Project')
  assert.equal(fieldStillUsable([needsLogin], 'account', 'acc'), false, 'it has the finding')
  assert.equal(fieldStillUsable([], 'effort', 'high'), false, 'no banner, no line')
})

test('patchForEngine: another engine resets account and model to follow, keeps an effort it takes', () => {
  const form = { ...emptyForm('p1'), engine: 'claude', account_id: 'acc', model: 'claude-opus-4-1', effort: 'max' }
  assert.deepEqual(patchForEngine(form, 'codex'), { engine: 'codex', account_id: '', model: '', effort: '' }, 'Codex has no max')
  assert.deepEqual(patchForEngine({ ...form, effort: 'high' }, 'codex'), { engine: 'codex', account_id: '', model: '', effort: 'high' })
  assert.deepEqual(patchForEngine(form, 'claude'), {}, 'the same engine changes nothing')
  assert.deepEqual(patchForEngine({ ...form, engine: 'codex', effort: 'xhigh' }, 'claude'), { engine: 'claude', account_id: '', model: '', effort: 'xhigh' })
  // Away and back: the pins stay on "Follow Project", they are not restored.
  const away = { ...form, ...patchForEngine(form, 'codex') }
  const back = { ...away, ...patchForEngine(away, 'claude') }
  assert.deepEqual([back.engine, back.account_id, back.model], ['claude', '', ''])
  assert.deepEqual(patchForEngine({ ...form, engine: '' }, 'claude').engine, 'claude', 'a proposal picks its first engine')
})

test('pinsForEngine: a change of the shown engine with none picked clears the other engine\'s pins, never pins the engine', () => {
  const form = { ...emptyForm('p1'), account_id: 'work', model: 'claude-opus-4-6', effort: 'max' }
  // New schedule on a Claude Project, switched to a Codex one: account and model would be refused there.
  assert.deepEqual(pinsForEngine(form, 'codex'), { account_id: '', model: '', effort: '' })
  assert.deepEqual(pinsForEngine({ ...form, effort: 'high' }, 'codex'), { account_id: '', model: '' }, 'Codex takes high')
  assert.deepEqual(pinsForEngine(emptyForm('p1'), 'codex'), {}, 'nothing pinned: nothing to change')
  assert.equal('engine' in pinsForEngine(form, 'codex'), false)
})

test('checkedEngine: the form\'s engine, else the effective one; none for an unknown stored engine with its finding', () => {
  assert.equal(checkedEngine({ engine: 'codex' }, 'claude', []), 'codex')
  assert.equal(checkedEngine({ engine: '' }, 'claude', []), 'claude')
  assert.equal(checkedEngine({ engine: '' }, null, []), null)
  assert.equal(checkedEngine({ engine: '' }, 'claude', [engineIssue('unknown_engine', 'gemini')]), null, 'a click on Claude is then a change')
  assert.equal(checkedEngine({ engine: 'claude' }, 'claude', [engineIssue('cli_missing', 'claude')]), 'claude')
})

test('dropGoneModel: a model no longer offered is cleared once the account, engine or Project changed, kept otherwise', () => {
  const saved = { ...emptyForm('p1'), engine: 'claude', account_id: 'a1', model: 'claude-opus-4-1' }
  const offered = ['claude-opus-4-6']
  assert.deepEqual(dropGoneModel(saved, saved, offered, true), {}, 'unchanged: an unchanged save is allowed')
  assert.deepEqual(dropGoneModel({ ...saved, account_id: 'a2' }, saved, offered, true), { model: '' })
  assert.deepEqual(dropGoneModel({ ...saved, account_id: '' }, saved, offered, true), { model: '' })
  assert.deepEqual(dropGoneModel({ ...saved, project_id: 'p2' }, saved, offered, true), { model: '' })
  assert.deepEqual(dropGoneModel({ ...saved, account_id: 'a2' }, saved, offered, false), {}, 'list not known yet')
  assert.deepEqual(dropGoneModel({ ...saved, account_id: 'a2', model: 'claude-opus-4-6' }, saved, offered, true), {}, 'offered')
  assert.deepEqual(dropGoneModel({ ...saved, account_id: 'a2', model: '' }, saved, offered, true), {})
})

test('accountPinMissing: a pin the loaded list lacks, also when that engine has no account left', () => {
  assert.equal(accountPinMissing('gone', [], true), true, 'no Codex account left: still "no longer exists", not a blank select')
  assert.equal(accountPinMissing('gone', [{ id: 'a1' }], true), true)
  assert.equal(accountPinMissing('a1', [{ id: 'a1' }], true), false)
  assert.equal(accountPinMissing('gone', [], false), false, 'not loaded yet')
  assert.equal(accountPinMissing('', [], true), false)
})

test('withModelLabels: the drawer names a finding\'s models as the Model select does', () => {
  const label = (id) => ({ 'claude-opus-4-6': 'Opus' })[id] ?? id
  assert.deepEqual(withModelLabels({ model: 'claude-opus-4-1', replacement: 'claude-opus-4-6', source: 'schedule' }, label), {
    model: 'claude-opus-4-1',
    replacement: 'Opus',
    source: 'schedule',
  })
  assert.deepEqual(withModelLabels({ replacement: '' }, label), { replacement: '' })
})

test('bannerDetail: an error says the next run fails, a warning that it runs; the time when known', () => {
  assert.deepEqual(bannerDetail([needsLogin], '12:00'), { key: 'schedules.issues.detail.warning', params: { at: '12:00' }, tone: 'warning' })
  assert.deepEqual(bannerDetail([needsLogin, engineIssue('no_model')], '12:00'), { key: 'schedules.issues.detail.error', params: { at: '12:00' }, tone: 'destructive' })
  assert.deepEqual(bannerDetail([needsLogin], null), { key: 'schedules.issues.detail.warningNoTime', params: {}, tone: 'warning' })
  assert.deepEqual(bannerDetail([engineIssue('no_model')], null), { key: 'schedules.issues.detail.errorNoTime', params: {}, tone: 'destructive' })
})

test('every key the section and the chips use has words in en and vi, with the same placeholders', () => {
  const msgs = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/schedules.json`, import.meta.url), 'utf8'))
  const lookup = (m, key) => key.split('.').slice(1).reduce((o, k) => o?.[k], m)
  const holes = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((x) => x[1]).sort()
  const keys = new Set()
  const list = [
    ...['cli_missing', 'unknown_engine', 'no_model'].map((r) => engineIssue(r)),
    pinMissing,
    needsLogin,
    modelGone('y'),
    modelGone(''),
    issue('later', 'model'),
  ]
  for (const i of list) {
    const v = issueView(i)
    keys.add(v.chip.key)
    keys.add(v.field.key)
  }
  for (const k of ['warning', 'warningNoTime', 'error', 'errorNoTime']) keys.add(`schedules.issues.detail.${k}`)
  for (const k of ['banner', 'update', 'updateLabel', 'more', 'blocked', 'openBlocking']) keys.add(`schedules.issues.${k}`)
  for (const k of ['account', 'model', 'effort', 'follow', 'globalLogin', 'engineDecides', 'accountMissing', 'accountNeedsLogin', 'modelGone', 'stillUsable', 'relogin']) {
    keys.add(`schedules.runWith.${k}`)
  }
  const en = msgs('en')
  const vi = msgs('vi')
  for (const key of keys) {
    const e = lookup(en, key)
    const v = lookup(vi, key)
    assert.ok(typeof e === 'string' && e.trim(), `en ${key}`)
    assert.ok(typeof v === 'string' && v.trim(), `vi ${key}`)
    assert.deepEqual([...new Set(holes(v))], [...new Set(holes(e))], key)
  }
})
