// Unit tests for lib/turnFailure.ts (what a stopped or failed turn is called).
// Run: node --test src/lib/__tests__/turnFailure.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { describeTurnFailure, sdkErrorResultText, splitStack } from '../turnFailure.ts'

const read = (path) => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8')
const messages = (lang) => JSON.parse(read(`src/i18n/locales/${lang}/streamLog.json`))
const lookup = (lang, key) =>
  key
    .replace(/^streamLog\./, '')
    .split('.')
    .reduce((node, part) => (node && typeof node === 'object' ? node[part] : undefined), messages(lang))
const kindOf = (text, extra = {}) => describeTurnFailure({ text, ...extra }).kind

// Real log shapes (brief of the batch), with uuids, numbers and times replaced.
const EDE = '[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=null'
const NETWORK = "API Error: Can't reach the API server — check your internet or DNS (ENOTFOUND)"
const FRAMES = '    at ChildProcess.exitHandler (file:///app/sdk.mjs:12:34)\n    at ChildProcess.emit (node:events:519:28)'

test('the module is pure: no Vue, DOM or @/ import', () => {
  const src = read('src/lib/turnFailure.ts')
  assert.doesNotMatch(src, /from ['"](vue|@\/)/)
  assert.doesNotMatch(src, /\b(document|window)\./)
  assert.equal(typeof describeTurnFailure, 'function')
  assert.equal(typeof splitStack, 'function')
  assert.equal(typeof sdkErrorResultText, 'function')
})

test('a turn with a cut mark is stopped, whatever the text or code', () => {
  for (const cut of ['user', 'quota', 'agent', 'app_closed', '']) {
    for (const input of [{ text: EDE }, { text: NETWORK }, { text: 'boom', errorCode: 'usageLimitExceeded' }]) {
      const view = describeTurnFailure({ ...input, cut })
      assert.equal(view.tone, 'stopped', `cut ${JSON.stringify(cut)}`)
      assert.equal(view.kind, 'interrupted')
    }
  }
})

test('a null or absent cut does not stop the turn', () => {
  assert.equal(describeTurnFailure({ text: NETWORK, cut: null }).kind, 'network')
  assert.equal(describeTurnFailure({ text: NETWORK, cut: undefined }).tone, 'error')
})

test('each Codex error code names its kind', () => {
  const cases = {
    usageLimitExceeded: 'usage_limit',
    contextWindowExceeded: 'context_window',
    unauthorized: 'not_signed_in',
    serverOverloaded: 'overloaded',
  }
  for (const [errorCode, kind] of Object.entries(cases)) {
    const view = describeTurnFailure({ text: 'Codex said something in English', errorCode })
    assert.equal(view.kind, kind, errorCode)
    assert.equal(view.tone, 'error')
  }
})

test('an unknown Codex code with plain text is an unknown error', () => {
  for (const errorCode of ['weird', 'toString', '', null, undefined]) {
    const view = describeTurnFailure({ text: 'something odd happened', errorCode })
    assert.equal(view.kind, 'unknown', String(errorCode))
    assert.equal(view.tone, 'error')
  }
})

test('a Codex code wins over the text rules', () => {
  assert.equal(kindOf(NETWORK, { errorCode: 'serverOverloaded' }), 'overloaded')
})

test('internal stop texts are an interrupted turn', () => {
  for (const text of [EDE, 'prompt_check: the turn was stopped before its prompt was checked']) {
    const view = describeTurnFailure({ text })
    assert.equal(view.kind, 'interrupted', text)
    assert.equal(view.tone, 'stopped')
  }
})

test('a network failure is named, whatever the error code in brackets', () => {
  assert.equal(kindOf(NETWORK), 'network')
  assert.equal(kindOf("API Error: Can't reach the API server — check your internet or DNS (ECONNREFUSED)"), 'network')
})

test('a usage limit is named for every limit window', () => {
  assert.equal(kindOf("You've hit your 5-hour limit · resets 3pm (Asia/Saigon)"), 'usage_limit')
  assert.equal(kindOf("You've hit your monthly limit · resets Jan 1, 9am"), 'usage_limit')
})

test('a missing resume point is named, whatever the uuid', () => {
  assert.equal(kindOf('No message found with message.uuid of: 0b9e6f3a-1111-4222-8333-944455556666'), 'resume_point_missing')
  assert.equal(kindOf('No message found with message.uuid of: abcdef01-2345-4678-9abc-def012345678'), 'resume_point_missing')
})

test('a killed process is named, for any signal and with a stack', () => {
  assert.equal(kindOf('Claude Code process terminated by signal SIGKILL'), 'process_crashed')
  assert.equal(kindOf('Claude Code process terminated by signal SIGTERM'), 'process_crashed')
  assert.equal(kindOf(`Error: Claude Code process terminated by signal SIGKILL\n${FRAMES}`), 'process_crashed')
})

test('an exited process is named, for any exit code and with a stack', () => {
  assert.equal(kindOf('Claude Code process exited with code 1'), 'process_exited')
  assert.equal(kindOf('Claude Code process exited with code 143'), 'process_exited')
  assert.equal(kindOf(`Error: Claude Code process exited with code 1\n${FRAMES}`), 'process_exited')
})

// Login failures, worded as in the repo: the CLI (src-tauri/src/commands/claude_accounts/signed_out_tests.rs)
// and the Codex sidecar's sign-in check (sidecar-codex/account-check.mjs). No real login involved.
const CLAUDE_LOGIN = 'Invalid API key · Please run /login'
const CODEX_LOGIN = 'Codex is not signed in on this account, or its login expired. Sign in to it again in Settings.'

test('a Claude login failure is not signed in, bare, wrapped by the SDK or with "Error: "', () => {
  assert.equal(kindOf(CLAUDE_LOGIN), 'not_signed_in')
  assert.equal(kindOf(`Claude Code returned an error result: ${CLAUDE_LOGIN}`), 'not_signed_in')
  assert.equal(kindOf(`Error: Claude Code returned an error result: ${CLAUDE_LOGIN}\n${FRAMES}`), 'not_signed_in')
  assert.equal(kindOf(`Error: ${CLAUDE_LOGIN}`), 'not_signed_in')
  assert.equal(kindOf(`Error: ${CLAUDE_LOGIN}\n${FRAMES}`), 'not_signed_in')
  // An unknown Codex code falls back to the text rules.
  assert.equal(kindOf(CLAUDE_LOGIN, { errorCode: 'weird' }), 'not_signed_in')
})

test('the Codex sign-in check is not signed in; the code and the usage limit keep their kinds', () => {
  assert.equal(kindOf(CODEX_LOGIN), 'not_signed_in')
  assert.equal(kindOf(`Error: ${CODEX_LOGIN}`), 'not_signed_in')
  assert.equal(kindOf('x', { errorCode: 'unauthorized' }), 'not_signed_in')
  assert.equal(kindOf("You've hit your 5-hour limit · resets 3pm"), 'usage_limit')
  assert.equal(kindOf(`the log said ${CODEX_LOGIN}`), 'unknown')
})

test('a login text is classified on the first line only, and a cut mark still wins', () => {
  assert.equal(kindOf(`something odd happened\n${CLAUDE_LOGIN}`), 'unknown')
  assert.equal(kindOf(`something odd happened\n    at login (Please run /login)`), 'unknown')
  const cut = describeTurnFailure({ text: CLAUDE_LOGIN, cut: '' })
  assert.equal(cut.kind, 'interrupted')
  assert.equal(cut.tone, 'stopped')
})

test('a not-signed-in card offers Accounts on the desktop only, for a result and an error line', () => {
  const card = read('src/components/sessions/TurnFailureCard.vue')
  // The phone controller renders the card too, without a router: the button is a desktop part.
  assert.doesNotMatch(card, /vue-router|OpenAccountsButton\.vue/)
  assert.match(card, /useStreamLogDesktop\(\)/)
  const button = card.match(/<component :is="desktop\.OpenAccountsButton"[^>]*>/)
  assert.ok(button, 'the card renders the desktop button')
  // The branch is gated on the kind, never on `result`, so the stderr line shows it too.
  const gate = card.match(/v-if="([^"]*)"[^>]*>\s*<component :is="desktop\.OpenAccountsButton"/)
  assert.ok(gate, 'the button sits in a v-if wrapper')
  assert.match(gate[1], /desktop && view\.kind === 'not_signed_in'/)
  assert.doesNotMatch(gate[1], /result/)

  const src = read('src/components/sessions/OpenAccountsButton.vue')
  assert.match(src, /settingsLocation\(\{ section: 'engines' \}\)/)
  assert.match(src, /t\('streamLog\.failure\.openAccounts'\)/)
  assert.match(src, /\.catch\(\(e\) => console\.error\('\[openAccounts\][^']*', e\)\)/)
  assert.match(read('src/components/streamLogDesktop.ts'), /OpenAccountsButton: Component/)
  assert.match(read('src/components/streamLogDesktopParts.ts'), /^\s+OpenAccountsButton,$/m)
  for (const lang of ['vi', 'en']) {
    const label = messages(lang).failure.openAccounts
    assert.equal(typeof label, 'string', lang)
    assert.ok(label.includes('Accounts'), `${lang}: ${label}`)
  }
})

test('a pattern in the middle of a text does not match', () => {
  assert.equal(kindOf('the log said Claude Code process exited with code 1'), 'unknown')
})

test('the SDK wrapper is removed before the text rules', () => {
  const wrapped = `Error: Claude Code returned an error result: ${EDE}\n${FRAMES}`
  const view = describeTurnFailure({ text: wrapped })
  assert.equal(view.kind, 'interrupted')
  assert.equal(view.tone, 'stopped')
  assert.equal(kindOf(`Error: Claude Code returned an error result: ${NETWORK}`), 'network')
})

test('sdkErrorResultText gives the inner text of the SDK wrapper, else null', () => {
  assert.equal(sdkErrorResultText(`Error: Claude Code returned an error result: ${EDE}\n${FRAMES}`), EDE)
  assert.equal(sdkErrorResultText('Error: Claude Code returned an error result: a; b'), 'a; b')
  assert.equal(sdkErrorResultText(EDE), null)
  assert.equal(sdkErrorResultText(`x\nError: Claude Code returned an error result: ${EDE}`), null)
  assert.equal(sdkErrorResultText(''), null)
})

test('sdkErrorResultText also unwraps the message without "Error: " (err.message from the sidecar)', () => {
  assert.equal(sdkErrorResultText(`Claude Code returned an error result: ${EDE}`), EDE)
  assert.equal(sdkErrorResultText(`Claude Code returned an error result: ${NETWORK}\n${FRAMES}`), NETWORK)
  const view = describeTurnFailure({ text: `Claude Code returned an error result: ${EDE}` })
  assert.equal(view.kind, 'interrupted')
  assert.equal(view.tone, 'stopped')
  assert.equal(kindOf(`Claude Code returned an error result: ${NETWORK}`), 'network')
})

test('sdkErrorResultText keeps every line of a multi-line inner text, without the stack', () => {
  assert.equal(sdkErrorResultText('Error: Claude Code returned an error result: line one\nline two'), 'line one\nline two')
  assert.equal(
    sdkErrorResultText(`Claude Code returned an error result: line one\nline two\n${FRAMES}`),
    'line one\nline two',
  )
})

test('splitStack separates the message from the stack frames', () => {
  assert.deepEqual(splitStack(`Error: Claude Code process exited with code 1\n${FRAMES}`), {
    head: 'Error: Claude Code process exited with code 1',
    stack: FRAMES,
  })
  assert.deepEqual(splitStack(`Error: two\nline message\n${FRAMES}`), {
    head: 'Error: two\nline message',
    stack: FRAMES,
  })
})

test('splitStack keeps a text without frames as the head', () => {
  assert.deepEqual(splitStack(NETWORK), { head: NETWORK, stack: '' })
  assert.deepEqual(splitStack('one\ntwo'), { head: 'one\ntwo', stack: '' })
  assert.deepEqual(splitStack(''), { head: '', stack: '' })
})

test('detail keeps the original text, even an internal one', () => {
  const withStack = `Error: Claude Code returned an error result: ${EDE}\n${FRAMES}`
  assert.equal(describeTurnFailure({ text: EDE }).detail, EDE)
  assert.equal(describeTurnFailure({ text: withStack }).detail, withStack)
  assert.equal(describeTurnFailure({ text: NETWORK, cut: 'user' }).detail, NETWORK)
  assert.equal(describeTurnFailure({ text: '' }).detail, '')
})

test('every kind gets its title and hint key, and both exist in vi and en', () => {
  const cases = [
    [{ text: EDE }, 'interrupted', undefined],
    [{ text: "You've hit your 5-hour limit · resets 3pm" }, 'usage_limit', 'streamLog.failure.hint.usage_limit'],
    [{ text: NETWORK }, 'network', 'streamLog.failure.hint.network'],
    [{ text: 'No message found with message.uuid of: x' }, 'resume_point_missing', 'streamLog.failure.hint.resume_point_missing'],
    [{ text: 'Claude Code process terminated by signal SIGKILL' }, 'process_crashed', 'streamLog.failure.hint.retry'],
    [{ text: 'Claude Code process exited with code 1' }, 'process_exited', 'streamLog.failure.hint.retry'],
    [{ text: 'x', errorCode: 'contextWindowExceeded' }, 'context_window', 'streamLog.failure.hint.context_window'],
    [{ text: 'x', errorCode: 'unauthorized' }, 'not_signed_in', 'streamLog.failure.hint.not_signed_in'],
    [{ text: CLAUDE_LOGIN }, 'not_signed_in', 'streamLog.failure.hint.not_signed_in'],
    [{ text: CODEX_LOGIN }, 'not_signed_in', 'streamLog.failure.hint.not_signed_in'],
    [{ text: 'x', errorCode: 'serverOverloaded' }, 'overloaded', 'streamLog.failure.hint.retry'],
    [{ text: 'x' }, 'unknown', 'streamLog.failure.hint.retry'],
  ]
  for (const [input, kind, hintKey] of cases) {
    const view = describeTurnFailure(input)
    assert.equal(view.kind, kind)
    assert.equal(view.titleKey, `streamLog.failure.${kind}`)
    assert.equal(view.hintKey, hintKey, kind)
    if (hintKey === undefined) assert.equal('hintKey' in view, false, `${kind} has no hintKey property`)
    for (const lang of ['vi', 'en']) {
      for (const key of [view.titleKey, view.hintKey].filter(Boolean)) {
        assert.equal(typeof lookup(lang, key), 'string', `${lang} ${key}`)
      }
    }
  }
})

test('vi and en have the same failure keys, including the ones the UI uses directly', () => {
  const keys = (node, prefix = '') =>
    Object.entries(node).flatMap(([k, v]) => (typeof v === 'object' ? keys(v, `${prefix}${k}.`) : [`${prefix}${k}`]))
  const vi = keys(messages('vi').failure).sort()
  assert.deepEqual(vi, keys(messages('en').failure).sort())
  for (const key of ['stopped', 'details', 'copyDetails', 'openAccounts']) assert.ok(vi.includes(key), key)
})

test('the resume hint quotes the real Fork button label of its locale', () => {
  for (const lang of ['vi', 'en']) {
    const m = messages(lang)
    assert.ok(m.failure.hint.resume_point_missing.includes(`“${m.turn.fork}”`), lang)
  }
})
