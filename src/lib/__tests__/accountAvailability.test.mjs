// The composer's account menu lists every account of the session's engine and
// locks the ones that cannot run the session's exact model (lib/accountMenu +
// lib/sessionSelection). Run: node --test src/lib/__tests__/accountAvailability.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { accountMenuRows, accountReasonId, engineAccountChoices } from '../accountMenu.ts'
import { accountLock, accountRunsModel } from '../sessionSelection.ts'

const sol = 'gpt-6.2-sol'
const luna = 'gpt-6-luna'
const oldLuna = 'gpt-5.6-luna'
const opus = 'claude-opus-5-5'
const opusLong = 'claude-opus-5-5[1m]'

const codexAccounts = [{ id: 'cx-a', label: 'Account A' }, { id: 'cx-b', label: 'Account B' }]
const claudeAccounts = [{ id: 'ca-1', label: 'Claude One' }, { id: 'ca-2', label: 'Claude Two' }]

// `lists`: `<engine>:<account>` → model ids; `allowed`: the project's allow-list
// per engine (absent = every model); `statuses`: a source still scanning or
// failed. Mutable, as the store's state is. `status` mirrors lib/modelCatalog
// sourceStatus: no entry 'none', a scanned list 'ready' (or 'empty').
function fakeCatalog(lists, allowed = {}, statuses = {}) {
  return {
    lists,
    allowed,
    statuses,
    defaultModel: () => null,
    status(engine, _project, account) {
      const key = `${engine}:${account}`
      return this.statuses[key] ?? (key in this.lists ? (this.lists[key].length ? 'ready' : 'empty') : 'none')
    },
    offered(engine, _current, _project, account) {
      const only = this.allowed[engine]
      return (this.lists[`${engine}:${account}`] ?? []).filter((m) => !only || only.includes(m)).map((value) => ({ value, label: value }))
    },
  }
}
const incident = () => fakeCatalog({ 'codex:cx-a': [sol, luna, oldLuna], 'codex:cx-b': [luna, oldLuna] })
const selection = (engine, accountId, model) => ({ runId: 'r', projectId: 'p', engine, accountId, model, locked: false, ready: !!model })

// The menu as the composer builds it: choices of one engine, then rows.
function menu({ engine = 'codex', accounts = codexAccounts, picked = null, defaultId = 'cx-a', model, catalog, expired = () => false }) {
  const choice = selection(engine, picked || defaultId, model)
  const choices = engineAccountChoices(engine, accounts, picked, 'Deleted account', (id) => accountLock(choice, catalog, id))
  return accountMenuRows(choices, defaultId, picked ?? '', expired)
}
const MODEL = 'run.accountMenu.modelUnavailable'
const NO_MODEL = 'run.accountMenu.noModel'
const UNKNOWN = 'run.accountMenu.modelsUnknown'
const reasons = (rows) => rows.map((r) => r.reasonKey)
const marks = (rows) => rows.map((r) => `${r.label}:${r.isCurrent ? '✓' : ''}${r.isDefault ? '★' : ''}${r.expired ? '🔒' : ''}${r.unavailable ? '⛔' : ''}`)

test('an account that does not offer the exact model is listed but locked', () => {
  const rows = menu({ model: sol, catalog: incident() })
  assert.deepEqual(marks(rows), ['Account A:✓★', 'Account B:⛔'])
  assert.deepEqual(rows.map((r) => r.pick), [null, null], 'neither row switches the account')
  assert.deepEqual(reasons(rows), [null, MODEL])
  assert.deepEqual(rows.map((r) => r.usageKey), ['codex:cx-a', 'codex:cx-b'])
})

test('a model both accounts offer makes the other account a choice', () => {
  let rows = menu({ model: luna, catalog: incident() })
  assert.deepEqual(marks(rows), ['Account A:✓★', 'Account B:'])
  assert.deepEqual(reasons(rows), [null, null])
  assert.equal(rows[1].pick, 'cx-b')
  rows = menu({ picked: 'cx-b', model: luna, catalog: incident() })
  assert.deepEqual(marks(rows), ['Account A:★', 'Account B:✓'])
  assert.equal(rows[0].pick, '', 'back to the inherited default clears the pick')
})

test('the default account keeps its star while locked and is the way back once eligible', () => {
  const catalog = fakeCatalog({ 'codex:cx-a': [luna], 'codex:cx-b': [luna, oldLuna] })
  let rows = menu({ picked: 'cx-b', model: oldLuna, catalog })
  assert.deepEqual(marks(rows), ['Account A:★⛔', 'Account B:✓'])
  assert.equal(rows[0].pick, null)
  rows = menu({ picked: 'cx-b', model: luna, catalog })
  assert.deepEqual(marks(rows), ['Account A:★', 'Account B:✓'])
  assert.equal(rows[0].pick, '')
})

test('a [1m] variant locks the other Claude account and lists no Codex account', () => {
  const catalog = fakeCatalog({ 'claude:ca-1': [opus], 'claude:ca-2': [opusLong, opus], 'codex:cx-a': [sol] })
  const rows = menu({ engine: 'claude', accounts: claudeAccounts, defaultId: 'ca-2', model: opusLong, catalog })
  assert.deepEqual(marks(rows), ['Claude One:⛔', 'Claude Two:✓★'])
  assert.ok(rows.every((r) => r.usageKey.startsWith('claude:')))
  assert.deepEqual(marks(menu({ engine: 'claude', accounts: claudeAccounts, defaultId: 'ca-2', model: opus, catalog })), ['Claude One:', 'Claude Two:✓★'])
})

test('an expired login stays expired, compatible or not', () => {
  const expired = (key) => key === 'codex:cx-b'
  for (const model of [luna, sol]) {
    const rows = menu({ model, catalog: incident(), expired })
    assert.deepEqual(marks(rows), ['Account A:✓★', 'Account B:🔒'], model)
    assert.equal(rows[1].pick, null, model)
    assert.equal(rows[1].reasonKey, null, `${model}: the expired label explains the row`)
  }
})

test('a picked account that no longer exists stays the current row', () => {
  const choices = engineAccountChoices('codex', codexAccounts, 'cx-gone', 'Deleted account', () => 'model')
  assert.deepEqual(choices[0], { value: 'cx-gone', label: 'Deleted account', usageKey: null })
  const rows = accountMenuRows(choices, 'cx-a', 'cx-gone')
  assert.deepEqual(marks(rows), ['Deleted account:✓', 'Account A:★⛔', 'Account B:⛔'])
  // No account set up and no pick: nothing to list (the chip hides).
  assert.deepEqual(engineAccountChoices('codex', [], null, 'Deleted account', () => null), [])
})

test('the current account stays current and usable after its model disappears', () => {
  const catalog = fakeCatalog({ 'codex:cx-a': [luna], 'codex:cx-b': [sol] })
  const rows = menu({ picked: 'cx-a', model: sol, catalog })
  assert.deepEqual(marks(rows), ['Account A:✓★', 'Account B:'])
  assert.deepEqual(reasons(rows), [null, null])
  assert.equal(rows[0].pick, null)
})

test('the native login row is unchanged', () => {
  const rows = accountMenuRows([{ value: null, label: 'Global ~/.claude', usageKey: 'claude' }], '', '')
  assert.deepEqual(rows.map((r) => [r.isCurrent, r.isDefault, r.unavailable, r.reasonKey, r.pick]), [[true, false, false, null, null]])
})

test('with no model yet, an account that offers models is a choice', () => {
  const rows = menu({ model: '', catalog: incident() })
  assert.deepEqual(marks(rows), ['Account A:✓★', 'Account B:'])
  assert.deepEqual(reasons(rows), [null, null])
  assert.equal(rows[1].pick, 'cx-b')
  assert.equal(accountLock(selection('codex', 'cx-a', ''), incident(), 'cx-b'), null)
  // A synced session whose default account lists nothing: the other account is the way out.
  const claude = fakeCatalog({ 'claude:ca-1': [opus] })
  const claudeRows = menu({ engine: 'claude', accounts: claudeAccounts, defaultId: 'ca-2', model: '', catalog: claude })
  assert.deepEqual(marks(claudeRows), ['Claude One:', 'Claude Two:✓★'])
  assert.equal(claudeRows[0].pick, 'ca-1')
})

test('the lock reasons read in en and vi; the neutral ones name no model', () => {
  const locale = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/run.json`, import.meta.url), 'utf8'))
  for (const lang of ['en', 'vi']) {
    const { accountMenu } = locale(lang)
    assert.match(accountMenu.modelUnavailable, /\{model\}/, lang)
    for (const key of ['noModel', 'modelsUnknown']) {
      assert.equal(typeof accountMenu[key], 'string', `${lang} ${key}`)
      assert.doesNotMatch(accountMenu[key], /\{/, `${lang} ${key}: neutral copy names no model`)
    }
  }
})

test('with no model yet, an account without eligible models says why', () => {
  // A finished scan that found nothing, or nothing the project allows: no usable model.
  const scannedEmpty = fakeCatalog({ 'codex:cx-a': [sol], 'codex:cx-b': [] })
  assert.deepEqual(reasons(menu({ model: '', catalog: scannedEmpty })), [null, NO_MODEL])
  const allowedOut = fakeCatalog({ 'codex:cx-a': [sol], 'codex:cx-b': [luna] }, { codex: [sol] })
  const rows = menu({ model: '', catalog: allowedOut })
  assert.deepEqual(marks(rows), ['Account A:✓★', 'Account B:⛔'])
  assert.deepEqual(reasons(rows), [null, NO_MODEL])
  assert.equal(rows[1].pick, null)
  // Never scanned, or not finished: not known yet.
  assert.deepEqual(reasons(menu({ model: '', catalog: fakeCatalog({ 'codex:cx-a': [sol] }) })), [null, UNKNOWN])
  for (const status of ['scanning', 'failed', 'loading']) {
    const catalog = fakeCatalog({ 'codex:cx-a': [sol], 'codex:cx-b': [] }, {}, { 'codex:cx-b': status })
    assert.deepEqual(reasons(menu({ model: '', catalog })), [null, UNKNOWN], status)
  }
  // Still scanning but it already lists a model: a choice.
  const early = fakeCatalog({ 'codex:cx-a': [sol], 'codex:cx-b': [luna] }, {}, { 'codex:cx-b': 'scanning' })
  assert.deepEqual(reasons(menu({ model: '', catalog: early })), [null, null])
})

test('a model the project switches off locks every other account', () => {
  const catalog = incident()
  catalog.allowed.codex = [luna, oldLuna]
  const rows = menu({ model: luna, catalog })
  assert.deepEqual(marks(rows), ['Account A:✓★', 'Account B:'])
  catalog.allowed.codex = [oldLuna]
  const locked = menu({ model: luna, catalog })
  assert.deepEqual(marks(locked), ['Account A:✓★', 'Account B:⛔'])
  assert.deepEqual(reasons(locked), [null, MODEL], 'a known list the project narrows: model-specific')
})

test('availability follows a catalog change', () => {
  const catalog = incident()
  assert.deepEqual(marks(menu({ model: sol, catalog })), ['Account A:✓★', 'Account B:⛔'])
  catalog.lists['codex:cx-b'] = [sol, luna]
  assert.deepEqual(marks(menu({ model: sol, catalog })), ['Account A:✓★', 'Account B:'])
})

test('the exact full ID decides, [1m] variants included', () => {
  const lists = fakeCatalog({ 'claude:project-claude': [opusLong, opus], 'claude:other': [opus], 'claude:third': [opusLong] })
  const ids = ['project-claude', 'other', 'third']
  const runs = (model) => ids.filter((id) => accountRunsModel(selection('claude', 'project-claude', model), lists, id))
  assert.deepEqual(runs(opusLong), ['project-claude', 'third'])
  assert.deepEqual(runs(opus), ['project-claude', 'other'])
})

test('an account whose model list is not known yet gets neutral copy, not a claim', () => {
  for (const status of ['scanning', 'failed', 'loading']) {
    const catalog = incident()
    catalog.statuses['codex:cx-b'] = status
    const rows = menu({ model: sol, catalog })
    assert.deepEqual(marks(rows), ['Account A:✓★', 'Account B:⛔'], status)
    assert.deepEqual(reasons(rows), [null, UNKNOWN], status)
  }
  // Just added, never scanned: no entry at all.
  const added = menu({ model: sol, catalog: fakeCatalog({ 'codex:cx-a': [sol, luna] }) })
  assert.deepEqual(reasons(added), [null, UNKNOWN])
  // A finished scan that verified no model at all is known: it lacks the model.
  const scannedEmpty = menu({ model: sol, catalog: fakeCatalog({ 'codex:cx-a': [sol, luna], 'codex:cx-b': [] }) })
  assert.deepEqual(reasons(scannedEmpty), [null, MODEL])
  // Still scanning but it already offers the model: a choice, no reason.
  const catalog = incident()
  catalog.statuses['codex:cx-b'] = 'scanning'
  assert.deepEqual(reasons(menu({ model: luna, catalog })), [null, null])
})

test('a locked row names its reason by an id of its own', () => {
  const ids = [0, 1, 2].map((i) => accountReasonId('v-0', i))
  assert.equal(new Set(ids).size, 3)
  // Not shaped like another useId() (v-0-1), so aria-describedby names this row's reason only.
  for (const id of ids) assert.doesNotMatch(id, /^v-\d+-\d+$/)
})
