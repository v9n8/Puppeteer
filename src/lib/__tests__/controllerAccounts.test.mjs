// The Controller's run-settings account select, for Claude and Codex, and the
// wire fields that carry a Codex account both ways.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { accountPicker, parseAccountChoices } from '../../controller/accounts.ts'
import { parseStreamPayload, setRunMetaCmd } from '../../controller/protocol.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const labels = { globalClaude: 'Global', sharedCodex: 'Shared' }
const none = { choices: [], id: '' }
const codexAccounts = [
  { id: 'c1', label: 'Work', is_default: true, email: 'w@x.dev' },
  { id: 'c2', label: 'Home', is_default: false, email: null },
]

test('the Codex picker offers the CLI login with an auth file or when it is the default', () => {
  const claude = { choices: [{ id: 'k1', label: 'K', is_default: true }], id: 'k1' }
  const codex = { choices: codexAccounts, id: 'c1', sharedAuthFile: true }
  const p = accountPicker('codex', claude, codex, labels)
  assert.equal(p.field, 'codex')
  assert.deepEqual(p.options, [
    { value: '', label: 'Shared' },
    { value: 'c1', label: 'Work · w@x.dev', isDefault: true },
    { value: 'c2', label: 'Home' },
  ])
  assert.equal(p.shownId, 'c1')
  assert.equal(p.pickedLabel, 'Work')
  const hidden = accountPicker('codex', claude, { ...codex, sharedAuthFile: false, id: '' }, labels)
  assert.deepEqual(hidden.options.map((o) => o.value), ['c1', 'c2'])
  assert.equal(hidden.shownId, '', 'a run on the CLI login does not show the managed account as selected')
  const defaultsToCli = accountPicker('codex', claude, {
    choices: codexAccounts.map((a) => ({ ...a, is_default: false })),
    id: '',
  }, labels)
  assert.deepEqual(defaultsToCli.options[0], { value: '', label: 'Shared', isDefault: true })
  assert.equal(defaultsToCli.pickedLabel, 'Shared')
})

test('a Codex pick shows, and one the Host no longer lists still renders', () => {
  const picked = accountPicker('codex', none, { choices: codexAccounts, id: 'c2' }, labels)
  assert.equal(picked.shownId, 'c2')
  assert.equal(picked.pickedLabel, 'Home')
  const gone = accountPicker('codex', none, { choices: [], id: 'old' }, labels)
  assert.equal(gone.field, 'codex')
  assert.deepEqual(gone.options.map((o) => o.value), ['', 'old'])
  assert.equal(gone.shownId, 'old')
})

test('no accounts and no pick: no select, for either engine', () => {
  assert.equal(accountPicker('codex', { choices: codexAccounts, id: '' }, none, labels).field, null)
  assert.equal(accountPicker('claude', none, { choices: codexAccounts, id: '' }, labels).field, null)
})

test('Claude keeps its rules: default account starred, global row only without one', () => {
  const withDefault = accountPicker(
    'claude',
    { choices: [{ id: 'k1', label: 'A', is_default: false }, { id: 'k2', label: 'B', is_default: true, email: 'b@x' }], id: '' },
    { choices: codexAccounts, id: 'c1' },
    labels,
  )
  assert.equal(withDefault.field, 'claude')
  assert.deepEqual(withDefault.options, [{ value: 'k1', label: 'A' }, { value: 'k2', label: 'B · b@x', isDefault: true }])
  assert.equal(withDefault.shownId, 'k2')
  const noDefault = accountPicker('claude', { choices: [{ id: 'k1', label: 'A', is_default: false }], id: 'gone' }, none, labels)
  assert.deepEqual(noDefault.options.map((o) => o.value), ['', 'gone', 'k1'])
  assert.equal(noDefault.options[0].isDefault, true)
  assert.equal(noDefault.shownId, 'gone')
  // Any engine but Codex keys off Claude (the composer's fallback).
  assert.equal(accountPicker('', { choices: [{ id: 'k1', label: 'A', is_default: false }], id: '' }, none, labels).field, 'claude')
})

test('account rows keep only the four non-secret fields and drop malformed ones', () => {
  const rows = parseAccountChoices([
    { id: 'c1', label: 'W', is_default: true, email: 'w@x', home_dir: '/secret', auth_method: 'chatgpt' },
    { id: 2, label: 'bad' },
    null,
    { id: 'c2', label: 'H' },
  ])
  assert.deepEqual(rows, [
    { id: 'c1', label: 'W', is_default: true, email: 'w@x' },
    { id: 'c2', label: 'H', is_default: false, email: null },
  ])
  assert.deepEqual(parseAccountChoices(undefined), [])
})

test('engine_model_options and run_meta carry the Codex account; an older Host leaves them empty', () => {
  const opts = parseStreamPayload({ kind: 'engine_model_options', engines: [], shared_codex_login: true, codex_accounts: [{ id: 'c1', label: 'W', is_default: false }] })
  assert.equal(opts.shared_codex_login, true)
  assert.equal(parseStreamPayload({ kind: 'engine_model_options', engines: [] }).shared_codex_login, false)
  assert.deepEqual(opts.codex_accounts, [{ id: 'c1', label: 'W', is_default: false, email: null }])
  assert.deepEqual(parseStreamPayload({ kind: 'engine_model_options', engines: [] }).codex_accounts, [])
  assert.equal(parseStreamPayload({ kind: 'run_meta', run_id: 'r', codex_account_id: '' }).codex_account_id, '')
  assert.equal(parseStreamPayload({ kind: 'run_meta', run_id: 'r' }).codex_account_id, null)
})

test('set_run_meta sends the Codex account only when picked; "" is the shared login', () => {
  assert.equal(setRunMetaCmd('r', { codexAccountId: '' }).codex_account_id, '')
  assert.equal(setRunMetaCmd('r', { codexAccountId: 'c2' }).codex_account_id, 'c2')
  assert.ok(!('codex_account_id' in setRunMetaCmd('r', { claudeAccountId: 'k1' })))
})

test('the composer and App route a pick to the engine field', () => {
  const composer = read('../../controller/components/SessionComposer.vue')
  assert.match(composer, /accountPicker\(/)
  assert.match(composer, /emit\('update:codexAccountId', v\)/)
  assert.match(composer, /controller\.composer\.codexAccountSetting/)
  assert.match(read('../../controller/components/SessionView.vue'), /@update:codex-account-id="emit\('update:codexAccountId', \$event\)"/)
  const app = read('../../controller/App.vue')
  assert.match(app, /setRunMetaCmd\(id, \{ codexAccountId: v \}\)/)
  assert.match(app, /@update:codex-account-id="onCodexAccount"/)
})
