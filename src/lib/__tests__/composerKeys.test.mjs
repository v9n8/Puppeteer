// Unit tests for lib/composerKeys.ts (what Enter / Shift+Enter / Cmd+Enter /
// Ctrl+Enter do in the session composer, per OS, IME, pop-out and setting) plus
// source checks of the wiring. Run: node --test src/lib/__tests__/composerKeys.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  SEND_AND_NEXT_SETTING_KEY, composerEnterAction, sendAndNextOn, sendNextStep,
} from '../composerKeys.ts'

const SRC = new URL('../../', import.meta.url).pathname
const read = (file) => readFileSync(SRC + file, 'utf8')

const key = (over = {}) => ({
  key: 'Enter', shiftKey: false, metaKey: false, ctrlKey: false, isComposing: false, keyCode: 13, ...over,
})
const MAC = { isMac: true, sendAndNext: true, isSessionWindow: false }
const PC = { isMac: false, sendAndNext: true, isSessionWindow: false }

test('Enter sends; Shift+Enter and other keys do nothing (newline / typing)', () => {
  assert.equal(composerEnterAction(key(), MAC), 'send')
  assert.equal(composerEnterAction(key(), PC), 'send')
  assert.equal(composerEnterAction(key({ shiftKey: true }), MAC), 'none')
  assert.equal(composerEnterAction(key({ shiftKey: true, metaKey: true }), MAC), 'none')
  assert.equal(composerEnterAction(key({ key: 'a', keyCode: 65 }), MAC), 'none')
})

test('macOS: Cmd+Enter sends and opens the next unread; Ctrl+Enter only sends', () => {
  assert.equal(composerEnterAction(key({ metaKey: true }), MAC), 'sendAndNext')
  assert.equal(composerEnterAction(key({ ctrlKey: true }), MAC), 'send')
})

test('Windows / Linux: Ctrl+Enter sends and opens the next unread; Meta+Enter only sends', () => {
  assert.equal(composerEnterAction(key({ ctrlKey: true }), PC), 'sendAndNext')
  assert.equal(composerEnterAction(key({ metaKey: true }), PC), 'send')
})

test('setting off: Cmd/Ctrl+Enter sends like Enter', () => {
  assert.equal(composerEnterAction(key({ metaKey: true }), { ...MAC, sendAndNext: false }), 'send')
  assert.equal(composerEnterAction(key({ ctrlKey: true }), { ...PC, sendAndNext: false }), 'send')
})

test('a session in its own window only sends', () => {
  assert.equal(composerEnterAction(key({ metaKey: true }), { ...MAC, isSessionWindow: true }), 'send')
  assert.equal(composerEnterAction(key({ ctrlKey: true }), { ...PC, isSessionWindow: true }), 'send')
})

test('the Enter that confirms IME text does nothing, with or without the modifier', () => {
  assert.equal(composerEnterAction(key({ isComposing: true, metaKey: true }), MAC), 'none')
  assert.equal(composerEnterAction(key({ keyCode: 229, metaKey: true }), MAC), 'none')
  assert.equal(composerEnterAction(key({ keyCode: 229 }), PC), 'none')
})

test('the setting is on unless saved as "false"', () => {
  assert.equal(SEND_AND_NEXT_SETTING_KEY, 'keymap.send_and_next')
  assert.equal(sendAndNextOn(undefined), true)
  assert.equal(sendAndNextOn(null), true)
  assert.equal(sendAndNextOn(''), true)
  assert.equal(sendAndNextOn('true'), true)
  assert.equal(sendAndNextOn('false'), false)
})

test('after Cmd/Ctrl+Enter: switch only when delivered and still on the same session', () => {
  assert.equal(sendNextStep({ delivered: false, sameRun: true, hasNext: true }), 'stay')
  assert.equal(sendNextStep({ delivered: true, sameRun: false, hasNext: true }), 'stay')
  assert.equal(sendNextStep({ delivered: true, sameRun: true, hasNext: false }), 'noUnread')
  assert.equal(sendNextStep({ delivered: true, sameRun: true, hasNext: true }), 'open')
})

test('the composer keydown decides through composerEnterAction after the repeat check', () => {
  const src = read('components/sessions/useComposerKeys.ts')
  const branch = src.slice(src.indexOf("e.key === 'Enter' && !e.shiftKey"))
  const repeat = branch.indexOf('e.repeat')
  const decide = branch.indexOf('composerEnterAction(')
  assert.ok(repeat !== -1 && decide !== -1, 'send branch must check e.repeat and call composerEnterAction')
  assert.ok(repeat < decide, 'e.repeat must be checked before deciding')
  assert.match(src, /sendNextStep\(/)
  assert.match(src, /openSession\(from, /, 'Back returns to the session the message was sent from')
  assert.match(read('components/sessions/useRunComposer.ts'), /useComposerKeys\(/)
})

test('Send and next moves on when the budget dialog scheduled the message ("Send at")', () => {
  const src = read('components/sessions/useRunComposer.ts')
  const start = src.indexOf('async function handleSendFollowUp(')
  const body = src.slice(start, src.indexOf('\n  }\n', start))
  const sent = body.indexOf("result === 'sent'")
  const scheduled = body.search(/return wasScheduled\(result, taken\)/)
  assert.ok(sent !== -1 && scheduled !== -1, 'handleSendFollowUp must return wasScheduled(result, taken)')
  assert.ok(sent < scheduled, 'the scheduled check comes after the sent branch')
})

test('the palette and the composer share the next-unread helper', () => {
  assert.match(read('composables/usePaletteItems.ts'), /useNextUnread\(\)/)
  assert.match(read('components/sessions/useComposerKeys.ts'), /useNextUnread\(\)/)
})

test('the setting is stored with a default of on and has en + vi texts', () => {
  const rs = readFileSync(SRC + '../src-tauri/src/commands/settings.rs', 'utf8')
  assert.match(rs, /"keymap\.send_and_next" => settings\.keymap_send_and_next = value,/)
  assert.match(rs, /keymap_send_and_next: "true"\.to_string\(\)/)
  assert.match(read('stores/appSettings.ts'), /keymap_send_and_next: string/)
  const json = (lang, ns) => JSON.parse(read(`i18n/locales/${lang}/${ns}.json`))
  for (const lang of ['en', 'vi']) {
    const run = json(lang, 'run').sendNext
    assert.ok(run?.switched && run?.back && run?.hint, `${lang}/run.sendNext`)
    const km = json(lang, 'keymap')
    assert.ok(km.sendAndNext && km.sendAndNextHelp, `${lang}/keymap.sendAndNext*`)
  }
})

test('no key hint beside the send buttons: Send and next adds its keys to the primary and Queue hover text', () => {
  const vue = read('components/sessions/RunComposer.vue')
  assert.doesNotMatch(vue, /data-send-next-hint/)
  assert.match(vue, /const withSendNext = \(title: string\) => \(sendAndNext\.value \? `\$\{title\}\\n\$\{t\('run\.sendNext\.hint', \{ keys: sendNextKeys \}\)\}` : title\)/)
  assert.match(vue, /return withSendNext\(base\)/)
  assert.match(vue, /v-if="!turnBusy"[\s\S]*?:title="primaryTitle"/)
  // While a turn runs the same keys queue the message, then move on: Queue says so too.
  assert.match(vue, /:title="withSendNext\(t\('run\.queueTitle'\)\)"/)
})
