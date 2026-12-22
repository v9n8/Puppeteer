// Unit tests for lib/awsProfileImport.ts: the AWS profile block of the backup import dialog (which rows can be
// ticked, which names are sent, the i18n key of each state, reason and error code).
// Run: node --test src/lib/__tests__/awsProfileImport.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { defaultTicks, errorKey, isSelectable, pickedNames, reasonKey, stateKey } from '../awsProfileImport.ts'

const rows = [
  { name: 'a', state: 'willAdd', startUrl: 'https://corp/start', ssoSession: 'corp' },
  { name: 'b', state: 'exists' },
  { name: 'c', state: 'conflict' },
  { name: 'default', state: 'refused', reason: 'default' },
  { name: 'd', state: 'willAdd' },
]

test('only willAdd rows are selectable and ticked by default', () => {
  assert.deepEqual(rows.filter(isSelectable).map((r) => r.name), ['a', 'd'])
  assert.deepEqual(defaultTicks(rows), { a: true, d: true })
  assert.deepEqual(defaultTicks([]), {})
})

test('picked names keep row order and drop unticked or refused rows', () => {
  assert.deepEqual(pickedNames(rows, defaultTicks(rows)), ['a', 'd'])
  assert.deepEqual(pickedNames(rows, { a: false, d: true }), ['d'])
  assert.deepEqual(pickedNames(rows, { b: true, c: true, default: true }), [])
  assert.deepEqual(pickedNames(rows, {}), [])
})

const en = JSON.parse(readFileSync(new URL('../../i18n/locales/en/backupImport.json', import.meta.url), 'utf8'))
const vi = JSON.parse(readFileSync(new URL('../../i18n/locales/vi/backupImport.json', import.meta.url), 'utf8'))
const lookup = (messages, key) => key.split('.').slice(1).reduce((node, part) => node?.[part], messages)

test('every state, reason and error code has a key; unknown ones read as other', () => {
  const keys = [
    ...['willAdd', 'exists', 'conflict', 'refused', 'somethingNew'].map((state) => stateKey({ name: 'x', state })),
    ...['default', 'badName', 'badValue', 'authInDefault', 'sessionInUse', 'missingSession', 'duplicate', 'sessionDiffers', 'later']
      .map(reasonKey),
    reasonKey(undefined),
    ...['file_in_use', 'no_permission', 'disk_full', 'changed', 'not_utf8', 'dangling_link', 'no_home', 'folder_missing', 'weird',
      'read_not_utf8', 'read_no_permission', 'read_other', 'read_later'].map(errorKey),
  ]
  for (const key of keys) {
    assert.ok(key.startsWith('backupImport.aws.'), key)
    assert.equal(typeof lookup(en, key), 'string', `en ${key}`)
    assert.equal(typeof lookup(vi, key), 'string', `vi ${key}`)
  }
  assert.equal(reasonKey('later'), 'backupImport.aws.reason.other')
  assert.equal(errorKey('weird'), 'backupImport.aws.errors.other')
  assert.equal(errorKey('file_in_use'), 'backupImport.aws.errors.file_in_use')
  assert.equal(errorKey('no_home'), 'backupImport.aws.errors.no_home')
  assert.equal(stateKey({ name: 'x', state: 'somethingNew' }), 'backupImport.aws.state.refused')
})

test('the added count has a singular and a plural form in English', () => {
  const [one, many] = lookup(en, 'backupImport.aws.added').split(' | ')
  assert.equal(one, 'Added {n} profile')
  assert.equal(many, 'Added {n} profiles')
  assert.equal(typeof lookup(vi, 'backupImport.aws.added'), 'string')
})

test('a failed preview read has its own read wording, never the write one', () => {
  for (const code of ['read_not_utf8', 'read_no_permission', 'read_other']) {
    assert.equal(errorKey(code), `backupImport.aws.errors.${code}`)
  }
  assert.equal(errorKey('read_later'), 'backupImport.aws.errors.read_other', 'an unknown read code stays a read')
  for (const messages of [en, vi]) {
    for (const code of ['read_not_utf8', 'read_no_permission', 'read_other']) {
      assert.notEqual(lookup(messages, errorKey(code)), lookup(messages, errorKey(code.slice(5))), code)
    }
  }
  assert.doesNotMatch(lookup(en, 'backupImport.aws.errors.read_no_permission'), /write/i)
  assert.doesNotMatch(lookup(en, 'backupImport.aws.errors.read_other'), /write/i)
})
