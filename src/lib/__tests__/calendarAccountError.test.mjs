// A calendar account that cannot be read comes back with a `code` (auth / scope / network / other)
// decided by the backend. The banner shows the translated sentence for that code and keeps the raw
// backend text only behind an InfoTip (hover or keyboard); Reconnect follows the code, Retry stays.
// Run: node --test src/lib/__tests__/calendarAccountError.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const SRC = fileURLToPath(new URL('../../', import.meta.url))
const CODES = ['auth', 'scope', 'network', 'other']

// Comments removed, so a commented-out line cannot satisfy a check.
const strip = (text) =>
  text
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
const read = (path) => strip(readFileSync(join(SRC, path), 'utf8'))
const banner = () => read('components/calendar/CalendarErrorBanner.vue')

test('every account error code has an en and a vi sentence', () => {
  for (const lang of ['en', 'vi']) {
    const cal = JSON.parse(readFileSync(join(SRC, `i18n/locales/${lang}/calendar.json`), 'utf8'))
    for (const code of CODES) assert.ok(cal.accountError?.[code], `${lang} accountError.${code}`)
  }
})

test('the store type carries the same codes as the backend enum', () => {
  const store = read('stores/googleCalendar.ts')
  assert.match(store, /export type AccountErrorCode = 'auth' \| 'scope' \| 'network' \| 'other'/)
  assert.match(store, /export interface AccountError \{[^}]*\bcode: AccountErrorCode\b/)
  const rust = read('../src-tauri/src/commands/gcalendar_error.rs')
  const variants = rust.match(/pub enum AccountErrorCode \{([^}]*)\}/)[1]
  const names = [...variants.matchAll(/^\s*(\w+),/gm)].map((m) => m[1].toLowerCase())
  assert.deepEqual(names, CODES)
})

test('the banner sentence comes from the code; the raw message is only the InfoTip', () => {
  const src = banner()
  for (const code of CODES) assert.match(src, new RegExp(`t\\('calendar\\.accountError\\.${code}'\\)`), code)
  const template = src.slice(src.indexOf('<template>'))
  assert.match(template, /<InfoTip :text="err\.message" \/>/)
  assert.doesNotMatch(template, /:title="err\.message"/)
  // The message must not be interpolated as visible text anywhere.
  assert.doesNotMatch(template, /\{\{[^}]*err\.message[^}]*\}\}/)
  assert.match(template, /\{\{ errorText\(err\.code\) \}\}/)
})

test('Reconnect follows the code and Retry stays', () => {
  const src = banner()
  assert.match(src, /needsReconnect = \(code: AccountErrorCode\) => code === 'auth' \|\| code === 'scope'/)
  assert.match(src, /v-if="needsReconnect\(err\.code\)"/)
  assert.doesNotMatch(src, /isAuthError/)
  assert.match(src, /@click="store\.retryAccount\(err\.account_id\)"/)
  assert.match(src, /t\('calendar\.view\.retry'\)/)
})
