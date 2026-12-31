// Unit tests for lib/remoteAudit.ts (the readable remote-control Activity log).
// Run: node --test src/lib/__tests__/remoteAudit.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import {
  AUDIT_GROUPS, COMMAND_ACTIONS, KNOWN_REASONS, SENTENCE_ACTIONS, auditGroup, auditLine, filterAudit,
} from '../remoteAudit.ts'

const read = (rel) => readFileSync(new URL(`../../${rel}`, import.meta.url), 'utf8')
const LOCALES = new URL('../../i18n/locales/', import.meta.url)
const messages = {}
for (const lang of ['en', 'vi']) {
  messages[lang] = {}
  for (const f of readdirSync(new URL(`${lang}/`, LOCALES))) {
    messages[lang][f.replace(/\.json$/, '')] = JSON.parse(readFileSync(new URL(`${lang}/${f}`, LOCALES), 'utf8'))
  }
}
const lookup = (lang, key) => {
  const [ns, ...path] = key.split('.')
  return path.reduce((o, k) => (o && typeof o === 'object' ? o[k] : undefined), messages[lang][ns])
}

test('auditGroup: sign-in, permission and settings actions; everything else is a command', () => {
  const expected = {
    authenticate: 'login', login: 'login', kick_controller: 'login', end_session: 'login',
    respond_permission: 'permission',
    create_session_link: 'config', set_master_password: 'config', clear_master_password: 'config', revoke_all: 'config',
    clear_auth_token: 'config',
    send_chat_message: 'command', start_run: 'command', push_subscribe: 'command', unknown: 'command', foo_bar: 'command',
  }
  for (const [action, group] of Object.entries(expected)) assert.equal(auditGroup(action), group, action)
  for (const a of [...SENTENCE_ACTIONS, ...COMMAND_ACTIONS]) assert.ok(AUDIT_GROUPS.includes(auditGroup(a)), a)
})

test('auditLine: a wrong pairing code reads as one sentence, without the reason again', () => {
  const line = auditLine({ action: 'authenticate', result: 'rejected', reason: 'bad_otp' })
  assert.deepEqual(line, {
    group: 'login', tone: 'error', textKey: 'remote.activity.event.authenticate.badCode', text: null,
    resultKey: null, result: null, reasonKey: null, reason: null,
  })
  assert.equal(auditLine({ action: 'login', result: 'rejected', reason: 'bad_password' }).textKey,
    'remote.activity.event.login.badPassword')
})

test('auditLine: owner actions read as a sentence per result', () => {
  const ok = auditLine({ action: 'authenticate', result: 'accepted', reason: null })
  assert.equal(ok.textKey, 'remote.activity.event.authenticate.accepted')
  assert.equal(ok.tone, 'success')
  assert.equal(ok.resultKey, null)
  const refused = auditLine({ action: 'login', result: 'rejected', reason: 'throttled' })
  assert.equal(refused.textKey, 'remote.activity.event.login.rejected')
  assert.equal(refused.reasonKey, 'remote.activity.reason.throttled')
})

test('auditLine: a phone command gets its text and a result chip', () => {
  const line = auditLine({ action: 'send_chat_message', result: 'rejected', reason: 'rate_limited' })
  assert.equal(line.group, 'command')
  assert.equal(line.tone, 'error')
  assert.equal(line.textKey, 'remote.activity.command.send_chat_message')
  assert.equal(line.resultKey, 'remote.activity.result.rejected')
  assert.equal(line.reasonKey, 'remote.activity.reason.rate_limited')
})

test('auditLine: a failed send to the Session has its own reason', () => {
  const line = auditLine({ action: 'send_chat_message', result: 'rejected', reason: 'send_failed' })
  assert.equal(line.reasonKey, 'remote.activity.reason.send_failed')
})

test('auditLine: a failure on the Host has its own reason', () => {
  const line = auditLine({ action: 'save_pasted_text', result: 'rejected', reason: 'host_failed' })
  assert.equal(line.reasonKey, 'remote.activity.reason.host_failed')
})

test('auditLine: unknown codes are shown raw', () => {
  const line = auditLine({ action: 'foo_bar', result: 'odd', reason: 'bytes=12' })
  assert.equal(line.textKey, null)
  assert.equal(line.text, 'foo_bar')
  assert.equal(line.tone, 'neutral')
  assert.equal(line.resultKey, null)
  assert.equal(line.result, 'odd')
  assert.equal(line.reasonKey, null)
  assert.equal(line.reason, 'bytes=12')
  const known = auditLine({ action: 'start_run', result: 'accepted', reason: null })
  assert.equal(known.reasonKey, null)
  assert.equal(known.reason, null)
  // An owner action with an odd result has no sentence for it: raw action.
  assert.equal(auditLine({ action: 'end_session', result: 'odd', reason: null }).text, 'end_session')
})

test('filterAudit: null keeps every row in order; a group keeps its own rows', () => {
  const rows = [
    { id: 1, action: 'login' }, { id: 2, action: 'send_chat_message' }, { id: 3, action: 'respond_permission' },
    { id: 4, action: 'set_master_password' }, { id: 5, action: 'authenticate' },
  ]
  assert.deepEqual(filterAudit(rows, null).map((r) => r.id), [1, 2, 3, 4, 5])
  assert.deepEqual(filterAudit(rows, 'login').map((r) => r.id), [1, 5])
  assert.deepEqual(filterAudit(rows, 'command').map((r) => r.id), [2])
  assert.deepEqual(filterAudit(rows, 'permission').map((r) => r.id), [3])
  assert.deepEqual(filterAudit(rows, 'config').map((r) => r.id), [4])
})

test('every key auditLine can return exists in en and vi', () => {
  const keys = new Set(['remote.activity.group.all', ...AUDIT_GROUPS.map((g) => `remote.activity.group.${g}`)])
  const lines = [
    auditLine({ action: 'authenticate', result: 'rejected', reason: 'bad_otp' }),
    auditLine({ action: 'login', result: 'rejected', reason: 'bad_password' }),
  ]
  for (const action of [...SENTENCE_ACTIONS, ...COMMAND_ACTIONS]) {
    for (const result of ['accepted', 'rejected']) lines.push(auditLine({ action, result, reason: null }))
  }
  for (const reason of KNOWN_REASONS) lines.push(auditLine({ action: 'start_run', result: 'rejected', reason }))
  for (const l of lines) {
    for (const k of [l.textKey, l.resultKey, l.reasonKey]) if (k) keys.add(k)
    assert.equal(l.text, null, 'every listed action is translated')
  }
  for (const lang of ['en', 'vi']) {
    for (const k of keys) assert.equal(typeof lookup(lang, k), 'string', `${lang} ${k}`)
  }
})

test('the log refreshes on events, not on a timer, and replaces the settings audit table', () => {
  const log = read('components/remote/RemoteActivityLog.vue')
  assert.doesNotMatch(log, /setInterval\(|visibleInterval\(/)
  assert.match(log, /listen\(/)
  // The Remote control screen shows it as its Activity tab and, compact, on Overview.
  const view = read('views/RemoteView.vue')
  assert.doesNotMatch(view, /visibleInterval\(|refreshAudit\(/)
  assert.match(view, /<RemoteActivityLog v-if="tab === 'activity'" \/>/)
  assert.match(read('components/remote/RemoteOverview.vue'), /<RemoteActivityLog :limit="3" \/>/)
})
