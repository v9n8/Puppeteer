// Unit tests for lib/remotePushDevices.ts (status line of a push device row).
// Run: node --test src/lib/__tests__/remotePushDevices.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { pushDeviceLine } from '../remotePushDevices.ts'

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')

const clean = { last_error: null, last_error_at: null, removed_reason: null, removed_at: null }
const AT = '2026-12-31T10:30:00+00:00'

test('a device with nothing to report is ok', () => {
  assert.deepEqual(pushDeviceLine(clean), { kind: 'ok' })
  assert.deepEqual(pushDeviceLine({ ...clean, last_error: '' }), { kind: 'ok' }, 'empty error')
})

test('the last failed send shows its time and short reason', () => {
  assert.deepEqual(pushDeviceLine({ ...clean, last_error: 'timeout', last_error_at: AT }), {
    kind: 'error',
    at: AT,
    reason: 'timeout',
  })
  // A missing time stays empty: the row then uses the line without a time.
  assert.deepEqual(pushDeviceLine({ ...clean, last_error: 'network' }), { kind: 'error', at: '', reason: 'network' })
})

test('a device the Host removed says why, and that beats an error', () => {
  const removed = { ...clean, removed_at: AT, last_error: 'http 500', last_error_at: AT }
  assert.deepEqual(pushDeviceLine({ ...removed, removed_reason: 'gone' }), {
    kind: 'removed',
    key: 'remote.push.removed.gone',
  })
  assert.deepEqual(pushDeviceLine({ ...removed, removed_reason: 'unauthorized' }), {
    kind: 'removed',
    key: 'remote.push.removed.unauthorized',
  })
})

test('an unknown or half-filled removal still reads as removed', () => {
  assert.deepEqual(pushDeviceLine({ ...clean, removed_at: AT, removed_reason: 'later_reason' }), {
    kind: 'removed',
    key: 'remote.push.removed.gone',
  })
  assert.equal(pushDeviceLine({ ...clean, removed_reason: 'gone' }).kind, 'removed', 'reason without time')
  assert.equal(pushDeviceLine({ ...clean, removed_at: AT }).kind, 'removed', 'time without reason')
})

test('every line key exists in en and vi with the same placeholders', () => {
  const keys = ['lastError', 'lastErrorNoTime', 'removedHint']
  for (const lang of ['en', 'vi']) {
    const p = JSON.parse(read(`../../i18n/locales/${lang}/remote.json`)).push
    for (const k of keys) assert.ok(p[k]?.trim(), `${lang}: remote.push.${k}`)
    for (const k of ['gone', 'unauthorized']) assert.ok(p.removed?.[k]?.trim(), `${lang}: remote.push.removed.${k}`)
    assert.match(p.lastError, /\{at\}/, `${lang}: lastError has {at}`)
    assert.match(p.lastError, /\{reason\}/, `${lang}: lastError has {reason}`)
    assert.match(p.lastErrorNoTime, /\{reason\}/, `${lang}: lastErrorNoTime has {reason}`)
  }
})

test('the row hides both buttons on a removed device and dims it', () => {
  const vue = read('../../components/remote/RemotePushSettings.vue')
  assert.match(vue, /'opacity-60': line\.kind === 'removed'/)
  assert.equal(vue.match(/v-if="line\.kind !== 'removed'"/g)?.length, 2, 'test and remove buttons')
  assert.doesNotMatch(vue, /v-html/)
})
