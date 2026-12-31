// A refused phone turn shows a notice that says what to fix for the Host reasons
// that have one; any other reason keeps the generic "Host rejected the command" text.
// Run: node --test src/lib/__tests__/controllerRejectNotice.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { rejectNoticeKey, rejectedNoticeKey } from '../../controller/rejectNotice.ts'

const OWN = {
  too_large: 'controller.app.reject.tooLarge',
  bad_mime: 'controller.app.reject.badMime',
  too_many_images: 'controller.app.reject.tooManyImages',
  rate_limited: 'controller.app.reject.rateLimited',
  malformed: 'controller.app.reject.malformed',
  send_failed: 'controller.app.reject.sendFailed',
  host_failed: 'controller.app.reject.hostFailed',
  not_found: 'controller.app.reject.notFound',
  wrong_run: 'controller.app.reject.wrongRun',
}

const locale = (lang) =>
  JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/controller.json`, import.meta.url), 'utf8'))

test('every Host reason with its own text maps to its key', () => {
  for (const [reason, key] of Object.entries(OWN)) assert.equal(rejectNoticeKey(reason), key, reason)
})

test('unknown, empty and prototype reasons fall back to the generic notice', () => {
  for (const reason of [
    'future_code', 'too_many', 'TOO_LARGE', 'permission_mode_not_allowed', 'in_flight', '', null, undefined,
    'SEND_FAILED', 'send-failed', 'failed', 'delivery_failed',
    'HOST_FAILED', 'host-failed', 'push_unavailable', 'push_failed',
    'toString', '__proto__', 'constructor', 'hasOwnProperty', 'valueOf',
  ]) {
    assert.equal(rejectNoticeKey(reason), null, String(reason))
  }
})

test('every key exists in en and vi with a non-empty text', () => {
  for (const lang of ['en', 'vi']) {
    const reject = locale(lang).app.reject
    assert.deepEqual(Object.keys(reject).sort(), Object.values(OWN).map((k) => k.split('.').pop()).sort(), lang)
    for (const key of Object.values(OWN)) {
      const text = key.split('.').slice(1).reduce((node, part) => node?.[part], locale(lang))
      assert.equal(typeof text, 'string', `${lang} ${key}`)
      assert.ok(text.trim().length > 0, `${lang} ${key}`)
    }
  }
})

test('the image limits in the texts match the Host caps', () => {
  for (const lang of ['en', 'vi']) {
    const reject = locale(lang).app.reject
    assert.match(reject.tooLarge, /\b10 MB\b/, lang)
    assert.match(reject.tooLarge, /\b24 MB\b/, lang)
    assert.match(reject.tooManyImages, /\b20\b/, lang)
  }
})

test("the Host's raw refusal notice maps through the same keys", () => {
  assert.equal(rejectedNoticeKey('command rejected: not_found'), 'controller.app.reject.notFound')
  assert.equal(rejectedNoticeKey('command rejected: wrong_run'), 'controller.app.reject.wrongRun')
  assert.equal(rejectedNoticeKey('command rejected: host_failed'), 'controller.app.reject.hostFailed')
  assert.equal(rejectedNoticeKey('command rejected: rate_limited'), 'controller.app.reject.rateLimited')
  // Sent for any refused command, so texts that speak of a message stay out.
  for (const text of [
    'command rejected: too_large', 'command rejected: malformed', 'command rejected: send_failed',
    'command rejected: bad_mime', 'command rejected: too_many_images', 'command rejected: in_flight', 'command rejected: toString', 'command rejected: __proto__',
    'command rejected: constructor', 'command rejected: ', 'x command rejected: not_found',
    'command rejected: not_found extra', 'command rejected: not_found\n', 'command rejected: not_found\r\n',
    'Permission already handled', '',
  ]) {
    assert.equal(rejectedNoticeKey(text), null, JSON.stringify(text))
  }
})

test('the Host still words its refusal notice the same way', () => {
  const handler = readFileSync(new URL('../../../src-tauri/src/remote/handler.rs', import.meta.url), 'utf8')
  assert.ok(handler.includes('&format!("command rejected: {}", reason.as_str())'))
})
