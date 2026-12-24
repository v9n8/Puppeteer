// Remote controller: the composer's engine / model / account come from the
// Host's verified catalog with the desktop's rules. A draft follows its project
// (else the app), a started session keeps its engine, only eligible models of
// the session's account are offered, and accounts are filtered by the model.
// Run: node --test src/lib/__tests__/controllerSessionPicker.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { accountsForModel, modelGroups, resolveSelection, selectionProblem } from '../../controller/sessionPicker.ts'

const large = 'claude-opus-5-5[1m]', opus = 'claude-opus-5-5', sol = 'gpt-6.2-sol'
const rows = (ids) => ids.map((value) => ({ value, label: value }))
const source = (engine, account_id, ids, default_model = ids[0] ?? null) => ({ engine, account_id, models: rows(ids), default_model, reported_default: null })
const catalog = (o = {}) => ({
  sources: [source('claude', 'ca-1', [opus]), source('claude', 'ca-2', [large, opus], opus), source('codex', 'cx-1', [sol])],
  projectDefaults: { p: { engine: 'claude', model_claude: large, model_codex: null, claude_account_id: 'ca-2', codex_account_id: null } },
  defaultEngine: 'codex',
  accounts: {
    claude: [{ id: 'ca-1', label: 'Work', is_default: true }, { id: 'ca-2', label: 'Personal', is_default: false }],
    codex: [{ id: 'cx-1', label: 'Codex team', is_default: true }],
  },
  enabled: null,
  ...o,
})
const draft = (o = {}) => ({ projectId: 'p', lockedEngine: null, accountPicks: { claude: '', codex: '' }, engine: '', model: '', ...o })
const values = (menu) => menu.filter((o) => !o.header).map((o) => o.value)

test('a new draft shows and sends the project defaults, not the last run', () => {
  // The previous run on screen was Codex / Sol; the draft's picks were reset.
  assert.deepEqual(resolveSelection(draft(), catalog()), { engine: 'claude', model: large, accountId: 'ca-2' })
  // A project without overrides follows the app: Codex on its default account.
  assert.deepEqual(resolveSelection(draft({ projectId: 'other' }), catalog()), { engine: 'codex', model: sol, accountId: 'cx-1' })
  // A cleared project model inherits the source's default for that account.
  const cleared = catalog({ projectDefaults: { p: { engine: 'claude', model_claude: null, model_codex: null, claude_account_id: 'ca-2', codex_account_id: null } } })
  assert.deepEqual(resolveSelection(draft(), cleared), { engine: 'claude', model: opus, accountId: 'ca-2' })
})

test('the menu has no Default row; a started session lists only its engine', () => {
  const menu = modelGroups(draft(), catalog(), { claude: 'Claude', codex: 'Codex' })
  assert.deepEqual(values(menu), [`claude:${large}`, `claude:${opus}`, `codex:${sol}`])
  assert.equal(menu.find((o) => o.isDefault)?.value, `claude:${large}`)
  for (const engine of ['claude', 'codex']) {
    const started = draft({ lockedEngine: engine, engine: engine === 'claude' ? 'codex' : 'claude', model: engine === 'claude' ? sol : large })
    assert.ok(values(modelGroups(started, catalog(), { claude: 'Claude', codex: 'Codex' })).every((v) => v.startsWith(`${engine}:`)))
    assert.equal(resolveSelection(started, catalog()).engine, engine)
  }
})

test('zero, one and two engines with eligible models', () => {
  assert.equal(resolveSelection(draft(), catalog({ sources: [] })), null)
  assert.deepEqual(modelGroups(draft(), catalog({ sources: [] }), { claude: 'Claude', codex: 'Codex' }), [])
  const codexOnly = catalog({ sources: [source('codex', 'cx-1', [sol])] })
  assert.deepEqual(resolveSelection(draft(), codexOnly), { engine: 'codex', model: sol, accountId: 'cx-1' })
  // A model turned off for the project is not offered.
  const off = catalog({ enabled: { claude: [opus], codex: null } })
  assert.deepEqual(values(modelGroups(draft(), off, { claude: 'C', codex: 'X' })), [`claude:${opus}`, `codex:${sol}`])
})

test('accounts offered are the ones that can run the model', () => {
  assert.deepEqual(accountsForModel('claude', large, 'ca-2', catalog()).map((a) => a.id), ['ca-2'])
  assert.deepEqual(accountsForModel('claude', opus, 'ca-2', catalog()).map((a) => a.id), ['ca-1', 'ca-2'])
})

test('a Codex source without an app account is not offered, even by an older host', () => {
  const data = catalog({
    sources: [source('claude', 'ca-1', [opus]), source('codex', null, [sol])],
    accounts: { claude: [{ id: 'ca-1', is_default: true }], codex: [] },
  })
  const session = draft({ projectId: 'other' })
  assert.deepEqual(resolveSelection(session, data), { engine: 'claude', model: opus, accountId: 'ca-1' })
  assert.deepEqual(values(modelGroups(session, data, { claude: 'Claude', codex: 'Codex' })), [`claude:${opus}`])
  const started = { ...session, lockedEngine: 'codex', engine: 'codex', model: sol }
  assert.equal(resolveSelection(started, data).engine, 'codex')
  assert.deepEqual(selectionProblem(started, data), { kind: 'unavailable', model: sol })
})

test('nothing eligible, or a model the account dropped, is a problem the composer shows', () => {
  // Zero eligible engines: no model to send, named by the engine the draft would use.
  assert.deepEqual(selectionProblem(draft(), catalog({ sources: [] })), { kind: 'noModel', engine: 'claude' })
  assert.deepEqual(selectionProblem(draft({ projectId: 'other' }), catalog({ sources: [] })), { kind: 'noModel', engine: 'codex' })
  // A started Claude run on ca-1 whose `[1m]` model ca-1 does not offer.
  const started = draft({ lockedEngine: 'claude', engine: 'claude', model: large, accountPicks: { claude: 'ca-1', codex: '' } })
  assert.deepEqual(selectionProblem(started, catalog()), { kind: 'unavailable', model: large })
  assert.equal(selectionProblem(draft(), catalog()), null)
})

test('the composer shows that problem and keeps Send off; the app refuses to send it', async () => {
  const { readFileSync } = await import('node:fs')
  const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
  const composer = read('../../controller/components/SessionComposer.vue')
  assert.match(composer, /pasteSaving\.value > 0 \|\| props\.selectionHint\) return true/)
  assert.match(composer, /<p :class="selectionHint \? '[^']*text-warning[^']*' : 'sr-only'" role="status" data-selection-hint>\{\{ selectionHint \}\}<\/p>/)
  assert.match(read('../../controller/components/SessionView.vue'), /:selection-hint="selectionHint"/)
  const app = read('../../controller/App.vue')
  assert.match(app, /:selection-hint="selectionHint"/)
  assert.match(app, /function onSend\(turn: ComposerTurn\): void \{\s*if \(selectionHint\.value\) \{/)
})

test('a remote start carries the account displayed by the picker', async () => {
  const { newSessionCmd, sendTurnCmd } = await import('../../controller/protocol.ts')
  const shown = resolveSelection(draft(), catalog())
  assert.equal(newSessionCmd('p', { expectedAccountId: shown.accountId }).expected_account_id, 'ca-2')
  assert.equal(sendTurnCmd('r', { expectedAccountId: '' }, false).expected_account_id, '')
  assert.equal(sendTurnCmd('r', { expectedAccountId: 'ca-2' }, true).expected_account_id, undefined)
  assert.equal(newSessionCmd('p', {}).expected_account_id, undefined)
})
