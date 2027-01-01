// Unit tests for lib/sessionSourceHint.ts (why a session has nothing to send
// with, and which account the sign-in notice offers instead).
// Run: node --test src/lib/__tests__/sessionSourceHint.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { accountMenuRows } from '../accountMenu.ts'
import { accountOf, emptyListReason, sessionHint, signInSwitchTarget, sourceFacts } from '../sessionSourceHint.ts'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const facts = (over = {}) => ({ engine: 'claude', account: { label: 'Sora', status: 'ready' }, status: 'ready', error: null, ...over })
const signedOut = { label: 'Sora', status: 'needs_login' }

test('an account that has to sign in again is named, whatever its scan does', () => {
  for (const status of ['needs_login', 'error', 'expired', '']) {
    for (const scan of ['none', 'scanning', 'failed', 'ready']) {
      assert.deepEqual(sessionHint(facts({ account: { label: 'Sora', status }, status: scan, error: 'boom' }), 'opus'),
        { key: 'errors.sessionAccountSignIn', params: { account: 'Sora' } }, `${status} / ${scan}`)
    }
  }
  assert.notEqual(sessionHint(facts(), 'opus').key, 'errors.sessionAccountSignIn', 'ready can run')
})

test('a ready account: a running or failed scan explains itself', () => {
  assert.deepEqual(sessionHint(facts({ status: 'scanning' }), 'opus'), { key: 'modelSource.scanning', params: { engine: 'Claude' } })
  assert.deepEqual(sessionHint(facts({ engine: 'codex', status: 'failed', error: 'no network' }), ''),
    { key: 'modelSource.failed', params: { engine: 'Codex', error: 'no network' } })
  assert.deepEqual(sessionHint(facts({ status: 'failed', error: null }), 'opus').params, { engine: 'Claude', error: '' })
})

test('otherwise the old copy: the model left the list, or there is no model', () => {
  for (const status of ['ready', 'empty', 'none', 'loading']) {
    assert.deepEqual(sessionHint(facts({ status }), 'opus'), { key: 'errors.sessionModelUnavailable', params: { model: 'opus' } })
    assert.deepEqual(sessionHint(facts({ status }), ''), { key: 'errors.sessionNoModel', params: { engine: 'Claude' } })
  }
})

test('the native login (or a pinned account since removed) is never named', () => {
  const native = facts({ account: null })
  assert.deepEqual(sessionHint(native, 'opus'), { key: 'errors.sessionModelUnavailable', params: { model: 'opus' } })
  assert.deepEqual(sessionHint({ ...native, status: 'scanning' }, ''), { key: 'modelSource.scanning', params: { engine: 'Claude' } })
  assert.equal(emptyListReason({ ...native, status: 'none' }, false), null)
  assert.deepEqual(emptyListReason({ ...native, status: 'empty' }, false), { key: 'modelSource.empty', params: { engine: 'Claude' } })
})

test('an empty list says why: sign in, scanning, failed or scanned empty; else only its own text', () => {
  assert.deepEqual(emptyListReason(facts({ account: signedOut, status: 'scanning' }), false),
    { key: 'modelPicker.accountSignIn', params: { account: 'Sora' } })
  assert.deepEqual(emptyListReason(facts({ status: 'scanning' }), false), { key: 'modelSource.scanning', params: { engine: 'Claude' } })
  assert.deepEqual(emptyListReason(facts({ status: 'failed', error: 'x' }), false),
    { key: 'modelSource.failed', params: { engine: 'Claude', error: 'x' } })
  assert.deepEqual(emptyListReason(facts({ status: 'empty' }), false), { key: 'modelSource.empty', params: { engine: 'Claude' } })
  for (const status of ['ready', 'none', 'loading']) assert.equal(emptyListReason(facts({ status }), false), null, status)
})

test('with the session hint on screen, the list adds only what the hint does not say: a scan that found nothing', () => {
  const states = {
    signIn: facts({ account: signedOut, status: 'none' }),
    scanning: facts({ status: 'scanning' }),
    failed: facts({ status: 'failed', error: 'x' }),
    empty: facts({ status: 'empty' }),
  }
  const keys = (hintShown) => Object.fromEntries(Object.entries(states).map(([name, f]) => [name, emptyListReason(f, hintShown)?.key ?? null]))
  assert.deepEqual(keys(false), {
    signIn: 'modelPicker.accountSignIn', scanning: 'modelSource.scanning', failed: 'modelSource.failed', empty: 'modelSource.empty',
  })
  assert.deepEqual(keys(true), { signIn: null, scanning: null, failed: null, empty: 'modelSource.empty' })
  // The hint never says "found nothing": with an empty scan it gives the old model copy.
  assert.equal(sessionHint(states.empty, 'opus').key, 'errors.sessionModelUnavailable')
  // A signed-out account whose last scan was empty: the hint names the sign-in, nothing more.
  assert.equal(emptyListReason(facts({ account: signedOut, status: 'empty' }), true), null)
  assert.equal(emptyListReason(facts({ account: signedOut, status: 'empty' }), false)?.key, 'modelPicker.accountSignIn')
})

test('sourceFacts reads the account by id and asks the catalog about that source', () => {
  const asked = []
  const catalog = {
    status: (...args) => { asked.push(['status', ...args]); return 'failed' },
    sourceError: (...args) => { asked.push(['error', ...args]); return 'boom' },
  }
  const accounts = [{ id: 'a1', label: 'Sora', status: 'needs_login', is_default: true }, { id: 'a2', label: 'Beo', status: 'ready' }]
  assert.deepEqual(sourceFacts(catalog, accounts, 'claude', 'p1', 'a2'),
    { engine: 'claude', account: { label: 'Beo', status: 'ready' }, status: 'failed', error: 'boom' })
  assert.deepEqual(asked, [['status', 'claude', 'p1', 'a2'], ['error', 'claude', 'p1', 'a2']])
  assert.equal(sourceFacts(catalog, accounts, 'claude', 'p1', null).account, null, 'native')
  const removed = sourceFacts(catalog, accounts, 'claude', 'p1', 'gone')
  assert.equal(removed.account, null, 'a removed pin reads as native')
  assert.doesNotMatch(JSON.stringify(sessionHint(removed, 'opus')), /undefined/)
})

test('accountOf: a managed id by name; native or unknown id = null', () => {
  const accounts = [{ id: 'a1', label: 'Sora', status: 'needs_login' }]
  assert.deepEqual(accountOf(accounts, 'a1'), { label: 'Sora', status: 'needs_login' })
  assert.equal(accountOf(accounts, null), null)
  assert.equal(accountOf(accounts, 'gone'), null)
  assert.equal(accountOf([], null), null)
})

// The menu's rows, built as the composer builds them (accountMenuRows), so the
// notice offers exactly what a menu click would save.
const choice = (id, label, lock = null) => ({ value: id, label, usageKey: `claude:${id}`, lock })
const store = (...ids) => ids.map(([id, status]) => ({ id, status }))

test('"Use {other}": the first ready account a menu click switches to, in store order', () => {
  // (d) the only other ready account is not the ★ default: its id.
  const rows = accountMenuRows([choice('a1', 'Sora'), choice('a2', 'Beo')], 'a1', '')
  const target = signInSwitchTarget(rows, store(['a1', 'needs_login'], ['a2', 'ready']))
  assert.equal(target?.value, 'a2')
  assert.equal(target?.pick, 'a2')
  // Store order decides among several.
  const three = accountMenuRows([choice('a1', 'Sora'), choice('a2', 'Beo'), choice('a3', 'Kit')], 'a1', '')
  assert.equal(signInSwitchTarget(three, store(['a1', 'needs_login'], ['a2', 'needs_login'], ['a3', 'ready']))?.value, 'a3')
})

test('"Use {other}": the ★ default row is a real target, its pick is ""', () => {
  // (a) the session is pinned to a2 (signed out); the ★ default a1 is ready first.
  const rows = accountMenuRows([choice('a1', 'Sora'), choice('a2', 'Beo'), choice('a3', 'Kit')], 'a1', 'a2')
  const target = signInSwitchTarget(rows, store(['a1', 'ready'], ['a2', 'needs_login'], ['a3', 'ready']))
  assert.equal(target?.value, 'a1')
  assert.equal(target?.pick, '')
  assert.notEqual(target?.pick, null, 'kept by a `!= null` guard, not a truthy one')
})

test('"Use {other}": never the current, a usage-expired, a locked or a signed-out row', () => {
  const accounts = store(['a1', 'needs_login'], ['a2', 'ready'], ['a3', 'ready'])
  // (b) the first is usage-expired: the next one.
  const expired = accountMenuRows([choice('a1', 'Sora'), choice('a2', 'Beo'), choice('a3', 'Kit')], 'a1', '', (k) => k === 'claude:a2')
  assert.equal(signInSwitchTarget(expired, accounts)?.value, 'a3')
  // (c) every other one locked or expired: none.
  const locked = accountMenuRows([choice('a1', 'Sora'), choice('a2', 'Beo', 'model'), choice('a3', 'Kit')], 'a1', '',
    (k) => k === 'claude:a3')
  assert.equal(signInSwitchTarget(locked, accounts), null)
  // Only the current account (one Codex account): none.
  assert.equal(signInSwitchTarget(accountMenuRows([choice('c1', 'Work')], 'c1', ''), store(['c1', 'needs_login'])), null)
  // The other one is not signed in either: none.
  assert.equal(signInSwitchTarget(accountMenuRows([choice('a1', 'Sora'), choice('a2', 'Beo')], 'a1', ''),
    store(['a1', 'needs_login'], ['a2', 'error'])), null)
  // The native login (no account set up): none.
  assert.equal(signInSwitchTarget(accountMenuRows([{ value: null, label: 'CLI', usageKey: 'claude' }], '', ''), []), null)
})

test('every key the lib and the notice use exists in en and vi', () => {
  const keys = [
    'errors.sessionAccountSignIn', 'errors.sessionModelUnavailable', 'errors.sessionNoModel', 'modelPicker.accountSignIn',
    'modelSource.scanning', 'modelSource.failed', 'modelSource.empty', 'streamLog.signInCheck.claudeAccount',
    'streamLog.signInCheck.codexAccount', 'streamLog.signInCheck.useAccount',
  ]
  for (const locale of ['en', 'vi']) {
    for (const key of keys) {
      const [file, ...path] = key.split('.')
      const value = path.reduce((node, part) => node?.[part], JSON.parse(read(`i18n/locales/${locale}/${file}.json`)))
      assert.equal(typeof value, 'string', `${locale} ${key}`)
    }
  }
})

test('the pickers, the list and the sign-in notice are wired to the lib', () => {
  assert.match(read('components/sessions/useSessionModelPicker.ts'), /sessionHint\(sourceFacts\(modelCatalog,/)
  const side = read('components/sessions/useSideChatPicker.ts')
  assert.match(side, /sessionHint\(facts\.value, model\.value\)/)
  assert.match(side, /^ {4}emptyReasons: emptyReasons\.value,/m)
  // One cause, one line: the session's own engine leaves to its selection hint what it already says.
  assert.match(side, /const reason = emptyListReason\(facts\.value, !!selectionHint\.value\)/)
  const host = read('components/sessions/useComposerModelPicker.ts')
  assert.match(host, /const facts = sourceFacts\(modelCatalog, accounts, kind, run\.project_id, accountFor\(run, accountDefaults\.value, kind\)\)/)
  assert.match(host, /const reason = emptyListReason\(facts, kind === selection\.value\?\.engine && !!selectionHint\.value\)/)
  assert.match(host, /^ {4}emptyReasons: emptyReasons\.value,/m)
  assert.match(read('components/sessions/modelPicker/ComposerModelPicker.vue'), /:empty-reason="emptyReasons\[view\] \?\? ''"/)
  // Only with no search typed: a query with no match keeps its own text.
  assert.match(read('components/sessions/modelPicker/ModelPickerList.vue'),
    /<p v-if="!rows\.length && !query\.trim\(\) && emptyReason"[^>]*data-empty-reason>/)
  const check = read('components/sessions/useRunSignInCheck.ts')
  assert.match(check, /signInSwitchTarget\(rows, storeOf\(sel\.engine\)\.accounts\)/)
  assert.match(check, /accountMenuRows\(accountChoices\.value, accountDefaults\.value\[sel\.engine\] \?\? '', selectedAccountId\.value, accountExpired\)/)
  assert.match(check, /if \(pick != null\) void handleAccountChange\(pick\)/)
  const notice = read('components/sessions/RunSignInNotice.vue')
  assert.match(notice, /<template v-if="accountLabel">/)
  assert.match(notice, /streamLog\.signInCheck\.codexAccount', \{ account: accountLabel \}/)
  assert.match(notice, /streamLog\.signInCheck\.claudeAccount', \{ account: accountLabel \}/)
  assert.match(notice, /<Button v-if="switchTarget"[^>]*data-run-sign-in-switch @click="switchAccount">/)
})
