// The model catalog contract (lib/modelCatalog.ts): only verified scans of the
// applicable source are offered, and defaults resolve from them.
// Run: node --test src/lib/__tests__/modelCatalog.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { catalogStateOf, eligibleOptions, otherScannedIds, pickDefault, pickSettingsSource, sourceKey, sourceStatus, unlistedValue, verifiedRows } from '../modelCatalog.ts'

const rows = (...ids) => ids.map((value) => ({ value, label: value }))
const scanned = (key, ids, extra = {}) => ({
  account_key: key, account_label: key, source: 's', refreshed_at: '2026-12-12T00:00:00Z', models: rows(...ids), lifetime: `${key}-1`, ...extra,
})
const state = (claude = {}, codex = {}, activeKey = { claude: 'default', codex: 'default' }) => ({
  byAccount: { claude, codex }, activeKey,
})
const values = (opts) => opts.map((o) => o.value)

test('no source, a pending scan or a legacy row offers nothing', () => {
  assert.deepEqual(eligibleOptions(state(), 'claude', 'default', null), [])
  const pending = state({ default: { ...scanned('default', ['claude-x']), refreshed_at: null, scanning: 'p' } })
  assert.deepEqual(eligibleOptions(pending, 'claude', 'default', null), [])
  assert.equal(sourceStatus(pending, 'claude', 'default', true), 'scanning')
  assert.equal(sourceStatus(state(), 'claude', 'default', true), 'none')
  assert.equal(sourceStatus(state(), 'claude', 'default', false), 'loading')
})

test('full IDs in engine order; only models turned off are left out, an old check report hides nothing', () => {
  // An old catalog object that still carries a check report.
  const s = {
    ...state({ a1: scanned('a1', ['claude-opus-5-5[1m]', 'claude-opus-5-5', 'claude-sonnet-5-5']) }, {}, { claude: 'a1', codex: 'default' }),
    validation: { a1: { account_key: 'a1', account_label: 'a1', checked_at: 't', results: [{ model: 'claude-sonnet-5-5', ok: false }] } },
  }
  assert.deepEqual(values(verifiedRows(s, 'claude', 'a1')), ['claude-opus-5-5[1m]', 'claude-opus-5-5', 'claude-sonnet-5-5'])
  assert.deepEqual(values(eligibleOptions(s, 'claude', 'a1', { claude: ['claude-opus-5-5[1m]'], codex: null })), ['claude-opus-5-5[1m]'])
})

test('a failed scan shows its error; a failure after a success keeps the list; empty is its own state', () => {
  const failed = state({}, { default: { ...scanned('default', []), refreshed_at: null, error: 'not logged in' } })
  assert.equal(sourceStatus(failed, 'codex', 'default', true), 'failed')
  const kept = state({}, { default: { ...scanned('default', ['gpt-6.2-sol']), error: 'timed out' } })
  assert.equal(sourceStatus(kept, 'codex', 'default', true), 'ready')
  assert.deepEqual(values(eligibleOptions(kept, 'codex', 'default', null)), ['gpt-6.2-sol'])
  assert.equal(sourceStatus(state({}, { default: scanned('default', []) }), 'codex', 'default', true), 'empty')
})

test('the applicable source: explicit account, project account, app source, native only when reachable', () => {
  const s = state({ a1: scanned('a1', ['claude-a']), a2: scanned('a2', ['claude-b']) }, {}, { claude: 'a1', codex: 'default' })
  assert.equal(sourceKey(s, 'claude', undefined), 'a1')
  assert.equal(sourceKey(s, 'claude', 'a2'), 'a2')
  assert.equal(sourceKey(s, 'claude', 'a2', 'a1'), 'a1')
  // Native is unreachable while a default managed account or a project account exists.
  assert.equal(sourceKey(s, 'claude', undefined, null), null)
  assert.equal(sourceKey(s, 'codex', 'x1', null), null)
  assert.equal(sourceKey(state(), 'claude', undefined, null), 'default')
  // A second account never borrows the first one's list.
  assert.deepEqual(values(eligibleOptions(s, 'claude', 'a3', null)), [])
})

test('a cached global Codex scan cannot become a selectable model source', () => {
  const s = state({}, { default: scanned('default', ['gpt-6.3-astra']), x1: scanned('x1', ['gpt-6.2-sol']) })
  for (const account of [undefined, null, 'default']) {
    const key = sourceKey(s, 'codex', undefined, account)
    assert.equal(key, null)
    assert.deepEqual(eligibleOptions(s, 'codex', key, null), [])
  }
  assert.equal(sourceKey(s, 'codex', 'x1'), 'x1')
})

test('defaults: first eligible choice in order, else first eligible, else null; a stale saved ID is skipped', () => {
  const ids = ['gpt-6.2-sol', 'gpt-6.3']
  assert.equal(pickDefault(ids, [null, 'gpt-5.5', 'gpt-6.3']), 'gpt-6.3')
  assert.equal(pickDefault(ids, ['gpt-6.3', 'gpt-6.2-sol']), 'gpt-6.3')
  assert.equal(pickDefault(ids, ['gpt-5.5', null]), 'gpt-6.2-sol')
  assert.equal(pickDefault([], ['gpt-5.5']), null)
})

test('defaults: a saved Claude alias counts as the id the scan maps it to; an unmapped one is skipped', () => {
  const ids = ['claude-opus-5-5', 'claude-sonnet-5-5', 'claude-haiku-5-5']
  const aliases = { opus: 'claude-opus-5-5', sonnet: 'claude-sonnet-5-5' }
  // Project `sonnet` wins over the app default, as the host's start picks it.
  assert.equal(pickDefault(ids, [' sonnet ', 'claude-haiku-5-5', 'claude-opus-5-5'], aliases), 'claude-sonnet-5-5')
  assert.equal(pickDefault(ids, ['opusplan', 'claude-haiku-5-5'], aliases), 'claude-haiku-5-5')
  assert.equal(pickDefault(ids, ['constructor', 'opus'], aliases), 'claude-opus-5-5')
  // No map (a Codex source, or no scan yet): exact ids only, as before.
  assert.equal(pickDefault(ids, ['sonnet', 'claude-haiku-5-5']), 'claude-haiku-5-5')
})

test('a saved value outside the scanned list is named, not offered', () => {
  const options = [{ value: '' }, { value: 'claude-opus-5-5' }]
  assert.equal(unlistedValue('sonnet', options), 'sonnet')
  assert.equal(unlistedValue(' claude-opus-5-5 ', options), null)
  assert.equal(unlistedValue('', options), null)
  assert.equal(unlistedValue(null, options), null)
})

test('a failed sign-in check keeps the verified list ready', () => {
  const s = state({ a1: scanned('a1', ['claude-a'], { check_error: 'auth status timed out' }) }, {}, { claude: 'a1', codex: 'default' })
  assert.equal(sourceStatus(s, 'claude', 'a1', true), 'ready')
  assert.deepEqual(values(eligibleOptions(s, 'claude', 'a1', null)), ['claude-a'])
})

// Settings › Model: whose list the page shows (pickSettingsSource).
const account = (id, status = 'ready', isDefault = false) => ({ id, label: id.toUpperCase(), status, is_default: isDefault })
const pick = (s, engine, accounts) => {
  const r = pickSettingsSource(s, engine, accounts)
  return { ...r, needsLogin: r.needsLogin?.id ?? null, other: r.other?.id ?? null }
}

test('the active source with an entry is shown as is', () => {
  const s = state({ a: scanned('a', ['claude-a']) }, {}, { claude: 'a', codex: 'default' })
  assert.deepEqual(pick(s, 'claude', [account('a', 'ready', true), account('b')]), {
    key: 'a', fallback: false, needsLogin: null, other: null, scanAccount: undefined, scannable: true,
  })
})

test('a default that needs a sign-in shows the first ready account with a list, and offers it', () => {
  // The backend keeps the default active but leaves it out of the catalog while it is not ready.
  const s = state({ b: scanned('b', ['claude-b']) }, {}, { claude: 'a', codex: 'default' })
  const accounts = [account('a', 'needs_login', true), account('b')]
  assert.deepEqual(pick(s, 'claude', accounts), {
    key: 'b', fallback: true, needsLogin: 'a', other: 'b', scanAccount: 'b', scannable: true,
  })
  // An `error` status counts as "sign in again" too.
  accounts[0] = account('a', 'error', true)
  assert.equal(pick(s, 'claude', accounts).needsLogin, 'a')
  assert.equal(pick(s, 'claude', accounts).key, 'b')
})

test('the first ready account WITH a list is shown; none with a list shows nothing and offers the first ready', () => {
  const accounts = [account('a', 'needs_login', true), account('b'), account('c'), account('d', 'needs_login')]
  const onlyC = state({ c: scanned('c', ['claude-c']), d: scanned('d', ['claude-d']) }, {}, { claude: 'a', codex: 'default' })
  assert.deepEqual(pick(onlyC, 'claude', accounts), {
    key: 'c', fallback: true, needsLogin: 'a', other: 'c', scanAccount: 'c', scannable: true,
  })
  // A ready account whose entry is not in yet (reconcile in flight): offered, not shown.
  assert.deepEqual(pick(state({}, {}, { claude: 'a', codex: 'default' }), 'claude', accounts), {
    key: null, fallback: false, needsLogin: 'a', other: 'b', scanAccount: undefined, scannable: false,
  })
})

test('no ready account besides the default: nothing to offer as the new default', () => {
  const s = state({}, {}, { claude: 'a', codex: 'a' })
  for (const engine of ['claude', 'codex']) {
    assert.deepEqual(pick(s, engine, [account('a', 'needs_login', true), account('b', 'needs_login')]), {
      key: null, fallback: false, needsLogin: 'a', other: null, scanAccount: undefined, scannable: false,
    })
    // Codex (or Claude) with its one account signed out.
    assert.deepEqual(pick(s, engine, [account('a', 'needs_login', true)]).other, null)
  }
})

test('no account at all: Codex has nothing to scan, the native Claude profile can still be scanned', () => {
  assert.deepEqual(pick(state(), 'codex', []), {
    key: null, fallback: false, needsLogin: null, other: null, scanAccount: undefined, scannable: false,
  })
  assert.deepEqual(pick(state(), 'claude', []), {
    key: null, fallback: false, needsLogin: null, other: null, scanAccount: undefined, scannable: true,
  })
  const native = state({ default: scanned('default', ['claude-n']) })
  assert.equal(pick(native, 'claude', []).key, 'default')
})

test('a ready default: no banner; the catalog catching up or a first scan still reach it', () => {
  // Codex default ready with its list: unchanged.
  const codex = state({}, { a: scanned('a', ['gpt-a']) }, { claude: 'default', codex: 'a' })
  assert.deepEqual(pick(codex, 'codex', [account('a', 'ready', true)]), {
    key: 'a', fallback: false, needsLogin: null, other: null, scanAccount: undefined, scannable: true,
  })
  // Just made the default: the catalog still names the old active source.
  const lag = state({ b: scanned('b', ['claude-b']) }, {}, { claude: 'a', codex: 'default' })
  assert.deepEqual(pick(lag, 'claude', [account('a', 'needs_login'), account('b', 'ready', true)]), {
    key: 'b', fallback: false, needsLogin: null, other: null, scanAccount: 'b', scannable: true,
  })
  // Ready but never scanned (just added): no other account's list, and Scan reaches it.
  const fresh = state({ b: scanned('b', ['claude-b']) }, {}, { claude: 'a', codex: 'default' })
  assert.deepEqual(pick(fresh, 'claude', [account('a', 'ready', true), account('b')]), {
    key: null, fallback: false, needsLogin: null, other: null, scanAccount: undefined, scannable: true,
  })
  const freshLag = state({}, {}, { claude: 'old', codex: 'default' })
  assert.deepEqual(pick(freshLag, 'claude', [account('a', 'ready', true)]), {
    key: null, fallback: false, needsLogin: null, other: null, scanAccount: 'a', scannable: true,
  })
})

test('accounts without a default follow the catalog active source', () => {
  const accounts = [account('a'), account('b', 'needs_login')]
  const withEntry = state({ a: scanned('a', ['claude-a']) }, {}, { claude: 'a', codex: 'default' })
  assert.deepEqual(pick(withEntry, 'claude', accounts), {
    key: 'a', fallback: false, needsLogin: null, other: null, scanAccount: undefined, scannable: true,
  })
  // Not the native profile: no entry means nothing to scan.
  assert.deepEqual(pick(state({}, {}, { claude: 'a', codex: 'default' }), 'claude', accounts), {
    key: null, fallback: false, needsLogin: null, other: null, scanAccount: undefined, scannable: false,
  })
})

test('otherScannedIds: ids other verified scans list that the shown list leaves out, once each', () => {
  const s = state({
    b: scanned('b', ['claude-b1', 'claude-x']),
    a: scanned('a', ['claude-b1', 'claude-a-only', 'default', 'claude-a-only']),
    // A scan still pending (or a legacy row) is not verified: its list does not count.
    p: { ...scanned('p', ['claude-p-only']), refreshed_at: null, scanning: 'p' },
    // A failure after a success keeps the last verified list.
    f: { ...scanned('f', ['claude-a-only', 'claude-f-only']), error: 'timed out' },
  }, {
    default: scanned('default', ['gpt-native-only']),
    x1: scanned('x1', ['gpt-6.2-sol']),
  }, { claude: 'b', codex: 'x1' })
  assert.deepEqual(otherScannedIds(s, 'claude', ['claude-b1', 'claude-x']), ['claude-a-only', 'claude-f-only'])
  // Codex: the cached native scan is never a source; one account has nothing extra.
  assert.deepEqual(otherScannedIds(s, 'codex', ['gpt-6.2-sol']), [])
  assert.deepEqual(otherScannedIds(s, 'claude', []), ['claude-b1', 'claude-x', 'claude-a-only', 'claude-f-only'])
  assert.deepEqual(otherScannedIds(state(), 'claude', ['claude-b1']), [])
})

// A managed account with no verified list now (signed out, scan pending): the host sends
// its last scan's ids apart (`*_known`). Only the keep-on-save helper reads them.
test('catalogStateOf: known ids go beside the catalog; a missing or null part reads as empty', () => {
  const claude = { b: scanned('b', ['claude-b1']) }
  assert.deepEqual(catalogStateOf({ claude, claude_active_key: 'a', codex: {}, codex_active_key: '' }), {
    byAccount: { claude, codex: {} },
    activeKey: { claude: 'a', codex: 'default' },
    known: { claude: {}, codex: {} },
  })
  const known = { a: ['claude-a-only'] }
  assert.deepEqual(catalogStateOf({ claude, codex: {}, codex_active_key: 'x', claude_known: known, codex_known: { y: ['gpt-y'] } }).known,
    { claude: known, codex: { y: ['gpt-y'] } })
  // One engine's part only, or null.
  assert.deepEqual(catalogStateOf({ codex: {}, codex_active_key: 'x', claude_known: known }).known, { claude: known, codex: {} })
  assert.deepEqual(catalogStateOf({ codex: {}, codex_active_key: 'x', claude_known: null, codex_known: null }).known, { claude: {}, codex: {} })
  assert.deepEqual(catalogStateOf({ codex: {}, codex_active_key: 'x' }).byAccount, { claude: {}, codex: {} })
})

test('otherScannedIds: known ids come after the verified ones, once each, with the scan rules', () => {
  const s = {
    ...state({ b: scanned('b', ['claude-shared', 'claude-b1']), c: scanned('c', ['claude-c-only']) },
      { x1: scanned('x1', ['gpt-a']) }, { claude: 'a', codex: 'x1' }),
    known: {
      // Two signed-out accounts overlapping each other, the shown list and a verified scan.
      claude: { a: ['claude-a-only', 'claude-shared', 'default', ' ', 'claude-c-only', 'claude-a-only'], d: ['claude-a-only', 'claude-d-only'] },
      codex: { default: ['gpt-native-only'], y: ['gpt-y-only', 'gpt-a'] },
    },
  }
  assert.deepEqual(otherScannedIds(s, 'claude', ['claude-shared', 'claude-b1']), ['claude-c-only', 'claude-a-only', 'claude-d-only'])
  // The native Codex key is never a managed account, whatever the host sends.
  assert.deepEqual(otherScannedIds(s, 'codex', ['gpt-a']), ['gpt-y-only'])
})

test('known ids are never offered: pickers, status and the Settings source ignore them', () => {
  const base = state({ b: scanned('b', ['claude-shared', 'claude-b1']) }, {}, { claude: 'a', codex: 'default' })
  const withKnown = { ...base, known: { claude: { a: ['claude-a-only', 'claude-shared'] }, codex: {} } }
  for (const key of ['a', 'b', 'default', null]) {
    assert.deepEqual(eligibleOptions(withKnown, 'claude', key, null), eligibleOptions(base, 'claude', key, null))
    assert.deepEqual(verifiedRows(withKnown, 'claude', key), verifiedRows(base, 'claude', key))
    assert.equal(sourceStatus(withKnown, 'claude', key, true), sourceStatus(base, 'claude', key, true))
  }
  assert.deepEqual(eligibleOptions(withKnown, 'claude', 'a', null), [])
  for (const account of [undefined, null, 'a']) {
    assert.equal(sourceKey(withKnown, 'claude', undefined, account), sourceKey(base, 'claude', undefined, account))
  }
  const accounts = [account('a', 'needs_login', true), account('b')]
  assert.deepEqual(pickSettingsSource(withKnown, 'claude', accounts), pickSettingsSource(base, 'claude', accounts))
})
