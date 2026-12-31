// Remote control › Settings › Notifications → "Only notify when I'm away".
// Run: node --test src/lib/__tests__/remotePushAwayOnly.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')

const KEY = 'remote_push_away_only'
const COMMAND = 'remote_push_set_away_only'

test('the setting key and command exist in Rust and the command is registered', () => {
  const store = read('../../../src-tauri/src/remote/push/store.rs')
  assert.match(store, new RegExp(`pub const KEY_PUSH_AWAY_ONLY: &str = "${KEY}";`))
  const commands = read('../../../src-tauri/src/remote/push/commands.rs')
  assert.match(commands, new RegExp(`pub async fn ${COMMAND}\\(`))
  assert.match(commands, /pub away_only: bool,/)
  const handlers = read('../../../src-tauri/src/handlers.rs')
  assert.match(handlers, new RegExp(`remote::push::commands::${COMMAND},`))
})

test('the card shows the switch first, from the overview, and saves through the command', () => {
  const vue = read('../../components/remote/RemotePushSettings.vue')
  assert.match(vue, /awayOnly\.value = o\.away_only/)
  assert.match(vue, new RegExp(`invoke\\('${COMMAND}', \\{ on: next \\}\\)`))
  // The away-only row comes before the per-kind rows.
  const away = vue.indexOf(":label=\"t('remote.push.awayOnly')\"")
  const kinds = vue.indexOf('v-for="k in KINDS"')
  assert.ok(away > 0 && kinds > away, 'away-only row first')
  assert.match(vue, /:checked="awayOnly"/)
})

test('the label and hint exist in en and vi and never say "Mac"', () => {
  for (const lang of ['en', 'vi']) {
    const p = JSON.parse(read(`../../i18n/locales/${lang}/remote.json`)).push
    for (const key of ['awayOnly', 'awayOnlyHint']) {
      assert.ok(p[key]?.trim(), `${lang}: remote.push.${key}`)
      assert.doesNotMatch(p[key], /\bMac\b|Keychain|Finder/, `${lang}: remote.push.${key}`)
    }
  }
})

test('a paired phone cannot read or write the switch', () => {
  for (const file of ['command.rs', 'handler.rs']) {
    const rust = read(`../../../src-tauri/src/remote/${file}`)
    assert.doesNotMatch(rust, /KEY_PUSH_AWAY_ONLY|remote_push_away_only|remote_push_set_away_only|away_only/, file)
  }
})
