// Unit tests for lib/engineAccounts.ts: the Claude + Codex account list and the
// sign-in steps of Settings → Engines & accounts (UX-42).
// Run: node --test src/lib/__tests__/engineAccounts.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  accountKey, accountRows, claudeManualLogin, deviceLoginDetails, isCodexDeviceAuthRefusal, loginMessages, loginSteps,
  offersAnotherMachine, usagePeriodKey,
} from '../engineAccounts.ts'

const acc = (id, extra = {}) => ({
  id, label: id.toUpperCase(), email: null, auth_method: null, status: 'ready', is_default: false, ...extra,
})
const plan = (percent, extra = {}) => ({
  source: 'plan', percent, period: 'week', is_warning: false, is_over: false, ...extra,
})
const rowsOf = (input) => accountRows({
  claude: [], claudeBudgets: {}, codex: [], codexBudgets: {}, ...input,
})

test('Claude rows first, then Codex, each keyed by kind', () => {
  const rows = rowsOf({ claude: [acc('a')], codex: [acc('a')] })
  assert.deepEqual(rows.map((r) => r.key), [accountKey('claude', 'a'), accountKey('codex', 'a')])
  assert.deepEqual(rows.map((r) => r.kind), ['claude', 'codex'])
})

test('only managed accounts are listed: no row for the global ~/.codex login', () => {
  assert.deepEqual(rowsOf({ claude: [acc('a')] }).map((r) => r.key), ['claude:a'])
  const rows = rowsOf({ codex: [acc('x', { is_default: true }), acc('y')] })
  assert.deepEqual(rows.map((r) => [r.key, r.isDefault]), [['codex:x', true], ['codex:y', false]])
})

test('usage only from a plan verdict, per login of either kind', () => {
  const rows = rowsOf({
    claude: [acc('a'), acc('b')],
    claudeBudgets: { a: plan(72, { is_warning: true }), b: { ...plan(10), source: 'disabled' } },
    codex: [acc('x'), acc('y')],
    codexBudgets: { y: plan(91, { is_over: true }) },
  })
  const by = Object.fromEntries(rows.map((r) => [r.key, r.usage]))
  assert.deepEqual(by['claude:a'], { percent: 72, period: 'week', window: null, warning: true, over: false })
  assert.equal(by['claude:b'], null)
  assert.equal(by['codex:x'], null)
  assert.deepEqual(by['codex:y'], { percent: 91, period: 'week', window: null, warning: false, over: true })
})

test('usage keeps the plan window and names a per-model week', () => {
  const usageFor = (window, period = 'week') =>
    rowsOf({ claude: [acc('a')], claudeBudgets: { a: plan(100, { period, window, is_over: true }) } })[0].usage
  const opus = usageFor('seven_day_opus')
  assert.equal(opus.window, 'seven_day_opus')
  assert.equal(usagePeriodKey(opus), 'seven_day_opus')
  assert.equal(usagePeriodKey(usageFor('seven_day_sonnet')), 'seven_day_sonnet')
  assert.equal(usagePeriodKey(usageFor('seven_day')), 'week')
  assert.equal(usagePeriodKey(usageFor('five_hour', '5h')), '5h')
  for (const w of [null, undefined, 'seven_day_haiku']) assert.equal(usagePeriodKey(usageFor(w)), 'week', String(w))
})

test('locales: a label for each per-model week in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const settings = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/settings.json`, import.meta.url), 'utf8'))
    for (const k of ['seven_day_opus', 'seven_day_sonnet']) assert.ok(settings.claude.period[k]?.trim(), `${lang} ${k}`)
  }
})

test('detail: the e-mail, else the sign-in method', () => {
  const rows = rowsOf({ claude: [acc('a', { email: 'a@example.com', auth_method: 'oauth' }), acc('b', { auth_method: 'oauth' })] })
  assert.deepEqual(rows.map((r) => r.detail), ['a@example.com', 'oauth'])
})

test('browser sign-in: the page step is done once the link is known', () => {
  assert.deepEqual(loginSteps({ url: null, code: null, deviceAuth: false }), [
    { key: 'open', state: 'active' }, { key: 'wait', state: 'active' },
  ])
  assert.deepEqual(loginSteps({ url: 'https://x', code: null, deviceAuth: false }), [
    { key: 'open', state: 'done' }, { key: 'wait', state: 'active' },
  ])
})

test('device-code sign-in: the wait starts once the code is there', () => {
  assert.deepEqual(loginSteps({ url: 'https://x', code: null, deviceAuth: true }), [
    { key: 'open', state: 'done' }, { key: 'code', state: 'active' }, { key: 'wait', state: 'pending' },
  ])
  assert.deepEqual(loginSteps({ url: 'https://x', code: 'ABCD-1234', deviceAuth: true }), [
    { key: 'open', state: 'done' }, { key: 'code', state: 'done' }, { key: 'wait', state: 'active' },
  ])
})

test('device-code sign-in: the link and the code, as they arrive', () => {
  assert.equal(deviceLoginDetails({ url: 'https://x', code: 'AB-12', deviceAuth: false }), null)
  assert.deepEqual(deviceLoginDetails({ url: null, code: null, deviceAuth: true }), { url: null, code: null })
  assert.deepEqual(deviceLoginDetails({ url: 'https://x', code: null, deviceAuth: true }), { url: 'https://x', code: null })
  assert.deepEqual(deviceLoginDetails({ url: 'https://x', code: 'AB-12', deviceAuth: true }), { url: 'https://x', code: 'AB-12' })
})

test('"sign in from another machine" is offered once per sign-in, for both engines', () => {
  const run = (url, deviceAuth = false) => ({ url, code: null, deviceAuth })
  assert.equal(offersAnotherMachine('codex', run(null), false), true)
  assert.equal(offersAnotherMachine('codex', run('https://x', true), false), false)
  assert.equal(offersAnotherMachine('claude', run(null), false), false)
  assert.equal(offersAnotherMachine('claude', run('https://claude.ai/oauth/authorize?x=1'), false), true)
  assert.equal(offersAnotherMachine('claude', run('https://claude.ai/oauth/authorize?x=1'), true), false)
})

test('Claude from another machine: the manual link, only once chosen', () => {
  const url = 'https://claude.ai/oauth/authorize?code=true&state=y'
  assert.equal(claudeManualLogin({ url }, false), null)
  assert.equal(claudeManualLogin({ url: null }, true), null)
  assert.deepEqual(claudeManualLogin({ url }, true), { url })
})

// Fixtures built from the Codex CLI source (openai/codex d15bf1de,
// codex-rs/login/src/device_code_auth.rs, codex-rs/cli/src/login.rs), wrapped
// the way Puppeteer reports a failed login. Not observed from OpenAI at run time.
const PROMPT = 'Follow these steps to sign in with ChatGPT using device code authorization:'
test('a refused device code is told apart from other Codex sign-in failures', () => {
  for (const s of [
    'Codex login failed: Error logging in with device code: device code request failed with status 403 Forbidden',
    'Codex login failed: Error logging in with device code: device code login is not enabled for this Codex server. Use the browser login or verify the server URL.',
  ]) assert.equal(isCodexDeviceAuthRefusal(s, false), true, s)
  for (const s of [
    'Codex login failed: Error logging in with device code: error sending request for url (https://auth.openai.com/api/accounts/deviceauth/usercode)',
    'Codex login failed.',
    '',
    '403 Forbidden',
  ]) assert.equal(isCodexDeviceAuthRefusal(s, false), false, s)
})

test('after the code was issued, a failure is not the device-code toggle', () => {
  for (const s of [
    `Codex login failed: ${PROMPT}\nError logging in with device code: device auth failed with status 401 Unauthorized`,
    `Codex login failed: ${PROMPT}\nError logging in with device code: Permission denied (os error 13)`,
  ]) assert.equal(isCodexDeviceAuthRefusal(s, true), false, s)
})

test('locales: the "another machine" label and the new sign-in strings in en and vi', () => {
  const locale = (lang, ns) =>
    JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/${ns}.json`, import.meta.url), 'utf8'))
  const en = locale('en', 'accountLogin')
  const vi = locale('vi', 'accountLogin')
  assert.equal(en.fromAnotherMachine, 'Sign in from another machine')
  assert.equal(vi.fromAnotherMachine, 'Đăng nhập từ máy khác')
  for (const l of [en, vi]) {
    for (const k of ['copyLink', 'copyLinkFailed', 'claudeManualHint', 'deviceAuthOff']) assert.ok(l[k]?.trim(), k)
  }
  for (const lang of ['en', 'vi']) assert.equal(locale(lang, 'settings').accounts.login.useDeviceCode, undefined)
})

test('loginMessages: a running sign-in shows the CLI message as a note, not an error', () => {
  const run = { state: 'running', note: 'Invalid code, try again', error: null }
  assert.deepEqual(loginMessages(run), { note: 'Invalid code, try again', error: null })
})

test('loginMessages: a failure to send the code stays a separate error', () => {
  const run = { state: 'running', note: 'Invalid code', error: 'Failed to write to the CLI' }
  assert.deepEqual(loginMessages(run), { note: 'Invalid code', error: 'Failed to write to the CLI' })
})

test('loginMessages: an ended sign-in shows neither; the banner says how it ended', () => {
  for (const state of ['failed', 'done', 'cancelled']) {
    assert.deepEqual(loginMessages({ state, note: 'Invalid code', error: 'Claude login failed' }), { note: null, error: null }, state)
  }
})

test('loginMessages: Codex sends no live output, so there is no note', () => {
  assert.deepEqual(loginMessages({ state: 'running', note: null, error: null }), { note: null, error: null })
})
