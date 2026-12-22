// Unit tests for lib/threadTranslate.ts (optional translation on the Threads screen).
// Run: node --test src/lib/__tests__/threadTranslate.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { canReply, canRetryFailed, showsOriginal } from '../threadTranslate.ts'

const root = new URL('../../../', import.meta.url)
const read = (path) => readFileSync(new URL(path, root), 'utf8')

test('a thread with translation off always shows the original', () => {
  for (const windowToggle of [false, true]) {
    for (const flipped of [false, true]) {
      assert.equal(showsOriginal(false, windowToggle, flipped), true)
    }
  }
})

test('a translated thread follows the window toggle and the per-message flip', () => {
  assert.equal(showsOriginal(true, false, false), false)
  assert.equal(showsOriginal(true, true, false), true)
  assert.equal(showsOriginal(true, false, true), true)
  assert.equal(showsOriginal(true, true, true), false)
})

test('retry failed is offered only with translation on and a failed message', () => {
  const failed = { translate: true, messages: [{ translateStatus: 'done' }, { translateStatus: 'error' }] }
  assert.equal(canRetryFailed(failed), true)
  assert.equal(canRetryFailed({ ...failed, translate: false }), false)
  assert.equal(canRetryFailed({ translate: true, messages: [{ translateStatus: 'done' }, { translateStatus: 'pending' }] }), false)
  assert.equal(canRetryFailed({ translate: true, messages: [] }), false)
})

test('only Slack threads can be replied to', () => {
  assert.equal(canReply('slack'), true)
  assert.equal(canReply('telegram'), false)
  assert.equal(canReply('discord'), false)
  assert.equal(canReply(null), true, 'a payload without a source is a Slack thread')
})

test('each source default switch has its own label and no source means no call', () => {
  const vue = read('src/components/settings/channels/ChannelTranslateDefault.vue')
  assert.match(vue, /switchLabel = \(def: ChannelType\) => t\('channels\.translateDefault', \{ source: t\(def\.labelKey\) \}\)/)
  assert.match(vue, /<ToggleSwitch[^>]*:label="switchLabel\(def\)"/)
  assert.match(vue, /async function load\(\) \{[^}]*if \(!sources\.value\.length\) return/)
  for (const locale of ['en', 'vi']) {
    const msgs = JSON.parse(read(`src/i18n/locales/${locale}/channels.json`))
    assert.match(msgs.translateDefault, /\{source\}/, locale)
  }
})
