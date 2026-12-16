// Unit tests for lib/updateStatus.ts (the backend update state and the Settings ›
// About "Updates" card). The wire examples are the canonical wire shapes, copied
// verbatim; the Rust serialization test in commands/updates/flow_tests.rs checks the same strings.
// Run: node --test src/lib/__tests__/updateStatus.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { describeUpdateError, downloadPercent, isBusyPhase, isUpdateInProgress, parseUpdateState, phaseText, startNotice, updateLine, INITIAL_STATE } from '../updateStatus.ts'

const WIRE = {
  idle: '{"seq":0,"phase":"idle"}',
  available:
    '{"seq":3,"phase":"available","version":"2.4.0","current_version":"2.3.0","notes":{"date":"2026-12-20","items":[{"kind":"fixed","en":"A","vi":"B"}]},"skipped":false}',
  downloading: '{"seq":4,"phase":"downloading","version":"2.4.0","received":1048576,"total":52428800}',
  downloaded: '{"seq":5,"phase":"downloaded","version":"2.4.0"}',
  installedPending: '{"seq":6,"phase":"installed_pending_restart","version":"2.4.0"}',
  error: '{"seq":7,"phase":"error","version":"2.4.0","stage":"installer_launch","message":"…","staged":true}',
}
const state = (name) => parseUpdateState(JSON.parse(WIRE[name]))

const t = (key, params = {}) => `${key}${Object.keys(params).length ? JSON.stringify(params) : ''}`
const fmt = (ms) => `@${ms}`
const base = { state: state('idle'), enabled: true, checking: false, checkError: null, working: false, lastCheckedAt: null }
const line = (over) => updateLine({ ...base, ...over }, t, fmt)

const NEVER = 'update.card.lastChecked{"time":"update.card.never"}'
const AT_9 = 'update.card.lastChecked{"time":"@9"}'

test('parseUpdateState: every canonical wire example is a state, fields untouched', () => {
  for (const [name, json] of Object.entries(WIRE)) {
    assert.deepEqual(state(name), JSON.parse(json), name)
  }
  assert.equal(state('available').phase, 'available')
  assert.equal(state('available').notes.items[0].kind, 'fixed')
  assert.equal(state('downloading').total, 52428800)
})

test('parseUpdateState: anything else is null', () => {
  for (const bad of [null, undefined, 'idle', 3, [], {}, { seq: '1', phase: 'idle' }, { seq: 1 }, { seq: 1, phase: 'rebooting' }]) {
    assert.equal(parseUpdateState(bad), null, JSON.stringify(bad))
  }
  assert.equal(parseUpdateState({ seq: 1, phase: 'available' }), null, 'a version phase without a version')
  assert.equal(parseUpdateState({ seq: 1, phase: 'error', version: null, message: 'x', staged: false }), null, 'an error without a stage')
  assert.equal(parseUpdateState({ seq: 1, phase: 'error', version: null, stage: 'download', message: 'x', staged: false }).version, null)
})

test('the state before any answer sits below the backend first seq', () => {
  assert.ok(INITIAL_STATE.seq < state('idle').seq)
  assert.equal(INITIAL_STATE.phase, 'idle')
})

test('isBusyPhase: downloading and installing only', () => {
  assert.deepEqual(
    ['idle', 'available', 'downloading', 'downloaded', 'installedPending', 'error'].map((n) => isBusyPhase(state(n))),
    [false, false, true, false, false, false],
  )
  assert.equal(isBusyPhase({ seq: 1, phase: 'installing', version: '2.4.0' }), true)
})

test('downloadPercent: whole percent, null while the size is unknown', () => {
  assert.equal(downloadPercent(1048576, 52428800), 2)
  assert.equal(downloadPercent(0, 100), 0)
  assert.equal(downloadPercent(100, 100), 100)
  assert.equal(downloadPercent(150, 100), 100)
  assert.equal(downloadPercent(5, null), null)
  assert.equal(downloadPercent(5, 0), null)
})

test('phaseText: what each phase says, never "installed" for a download', () => {
  assert.equal(phaseText(state('idle'), t), null)
  assert.equal(phaseText(state('available'), t), 'update.available{"version":"2.4.0"}')
  assert.equal(phaseText(state('downloading'), t), 'update.phase.downloadingPct{"version":"2.4.0","percent":2}')
  assert.equal(phaseText({ seq: 1, phase: 'downloading', version: '2.4.0', received: 5, total: null }, t), 'update.phase.downloading{"version":"2.4.0"}')
  assert.equal(phaseText(state('downloaded'), t), 'update.phase.downloaded{"version":"2.4.0"}')
  assert.equal(phaseText({ seq: 1, phase: 'installing', version: '2.4.0' }, t), 'update.phase.installing{"version":"2.4.0"}')
  assert.equal(phaseText(state('installedPending'), t), 'update.phase.installed{"version":"2.4.0"}')
  assert.equal(phaseText(state('error'), t), 'update.phase.error.installer_launch{"message":"…"}')
})

test('updateLine: not checked yet says so after the label and offers the check', () => {
  assert.deepEqual(line({}), { lastChecked: NEVER, text: null, check: 'check', action: 'none', actionBusy: false })
})

test('updateLine: once checked, the label gives the time of the last check whatever the outcome', () => {
  for (const over of [{ state: { seq: 1, phase: 'up_to_date' } }, { state: state('available') }, { state: state('error') }]) {
    assert.equal(line({ ...over, lastCheckedAt: 9 }).lastChecked, AT_9)
  }
})

test('updateLine: checking locks the check', () => {
  assert.deepEqual(line({ checking: true, lastCheckedAt: 9 }), { lastChecked: AT_9, text: null, check: 'checking', action: 'none', actionBusy: false })
})

test('updateLine: up to date says so only for a check this window made; a thrown check says why', () => {
  const upToDate = { seq: 1, phase: 'up_to_date' }
  assert.equal(line({ state: upToDate, lastCheckedAt: 9 }).text, 'update.card.upToDate')
  assert.equal(line({ state: upToDate }).text, null)
  assert.equal(line({ checkError: 'offline', lastCheckedAt: 9 }).text, 'update.card.error{"error":"offline"}')
  assert.equal(line({ state: upToDate, checkError: 'offline', lastCheckedAt: 9 }).action, 'none')
})

test('updateLine: available offers Update, a skipped version too', () => {
  assert.deepEqual(line({ state: state('available') }), {
    lastChecked: NEVER,
    text: 'update.available{"version":"2.4.0"}',
    check: 'check',
    action: 'update',
    actionBusy: false,
  })
  const skipped = { ...state('available'), skipped: true }
  assert.equal(line({ state: skipped }).action, 'update')
  assert.equal(line({ state: skipped }).actionBusy, false)
})

test('updateLine: downloading and installing show the busy Update; so does a command in flight', () => {
  const down = line({ state: state('downloading') })
  assert.equal(down.action, 'update')
  assert.equal(down.actionBusy, true)
  assert.equal(down.text, 'update.phase.downloadingPct{"version":"2.4.0","percent":2}')
  assert.equal(line({ state: { seq: 1, phase: 'installing', version: '2.4.0' } }).actionBusy, true)
  assert.equal(line({ state: state('available'), working: true }).actionBusy, true)
})

test('updateLine: downloaded offers Install and reopen, installed offers Restart', () => {
  assert.deepEqual(line({ state: state('downloaded') }), {
    lastChecked: NEVER,
    text: 'update.phase.downloaded{"version":"2.4.0"}',
    check: 'check',
    action: 'install_reopen',
    actionBusy: false,
  })
  assert.deepEqual(line({ state: state('installedPending') }), {
    lastChecked: NEVER,
    text: 'update.phase.installed{"version":"2.4.0"}',
    check: 'check',
    action: 'restart',
    actionBusy: false,
  })
})

test('updateLine: an error names its stage and offers Retry', () => {
  assert.deepEqual(line({ state: state('error') }), {
    lastChecked: NEVER,
    text: 'update.phase.error.installer_launch{"message":"…"}',
    check: 'check',
    action: 'retry',
    actionBusy: false,
  })
})

test('updateLine: switched off locks the check and offers nothing; an unsupported build may check again', () => {
  assert.deepEqual(line({ enabled: false, state: state('available') }), {
    lastChecked: NEVER,
    text: 'update.card.disabled',
    check: 'off',
    action: 'none',
    actionBusy: false,
  })
  assert.deepEqual(line({ state: { seq: 2, phase: 'unsupported' }, lastCheckedAt: 9 }), {
    lastChecked: AT_9,
    text: 'update.card.unsupported',
    check: 'check',
    action: 'none',
    actionBusy: false,
  })
})

test('describeUpdateError: a known backend code is its sentence, anything else stays as it came', () => {
  for (const code of ['update_in_progress', 'update_bad_version', 'update_not_staged', 'update_not_installed']) {
    assert.equal(describeUpdateError(code, t), `update.errorCode.${code}`)
    assert.equal(describeUpdateError(`Error: ${code}`, t), `update.errorCode.${code}`, 'wrapped by the command bridge')
  }
  assert.equal(describeUpdateError('connection reset', t), 'connection reset')
  assert.equal(describeUpdateError('update_not_staged_yet', t), 'update_not_staged_yet', 'a longer code is not this one')
})

test('isUpdateInProgress: only a refusal for another running step is silent', () => {
  assert.equal(isUpdateInProgress('update_in_progress'), true)
  assert.equal(isUpdateInProgress('Error: update_in_progress'), true)
  assert.equal(isUpdateInProgress('update_not_installed'), false)
  assert.equal(isUpdateInProgress('timeout'), false)
})

test('phaseText: an internal code in the error message of a phase is its sentence', () => {
  const s = { seq: 8, phase: 'error', version: null, stage: 'installer_launch', message: 'update_not_staged', staged: false }
  assert.equal(phaseText(s, t), 'update.phase.error.installer_launch{"message":"update.errorCode.update_not_staged"}')
})

test('phaseText: the real en and vi texts never render ".." when a code is the message of an installer_launch error', () => {
  for (const locale of ['en', 'vi']) {
    const messages = JSON.parse(readFileSync(new URL(`../../i18n/locales/${locale}/update.json`, import.meta.url), 'utf8'))
    const real = (key, params = {}) => {
      const template = key.replace(/^update\./, '').split('.').reduce((o, k) => o?.[k], messages)
      assert.equal(typeof template, 'string', `${locale}: ${key} exists`)
      return template.replace(/\{(\w+)\}/g, (_, name) => String(params[name]))
    }
    for (const code of ['update_in_progress', 'update_bad_version', 'update_not_staged', 'update_not_installed']) {
      const s = { seq: 8, phase: 'error', version: null, stage: 'installer_launch', message: code, staged: false }
      const text = phaseText(s, real)
      assert.ok(!text.includes('..'), `${locale} ${code}: ${text}`)
      assert.ok(!text.includes(code), `${locale}: the code itself is not shown`)
    }
  }
})

test('startNotice: an answer with nothing to download says why, any other answer says nothing', () => {
  assert.equal(startNotice({ seq: 9, phase: 'up_to_date' }, '2.3.0', t), 'update.startNotice.upToDate{"version":"2.3.0"}')
  assert.equal(startNotice({ seq: 9, phase: 'unsupported' }, '2.3.0', t), 'update.startNotice.unsupported{"version":"2.3.0"}')
  assert.equal(startNotice({ seq: 9, phase: 'idle' }, '2.3.0', t), null)
  assert.equal(startNotice({ seq: 9, phase: 'downloading', version: '2.3.0', received: 0, total: null }, '2.3.0', t), null)
  assert.equal(startNotice({ seq: 9, phase: 'available', version: '2.4.0', current_version: '2.2.0', skipped: false }, '2.3.0', t), null)
})

test('startNotice: both locales have the texts, with the same placeholders', () => {
  const texts = (locale) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${locale}/update.json`, import.meta.url), 'utf8')).startNotice
  for (const key of ['upToDate', 'unsupported']) {
    assert.match(texts('en')[key], /\{version\}/)
    assert.match(texts('vi')[key], /\{version\}/)
  }
})
