// A calendar account that cannot be read comes back with a `code` (auth / scope / rate_limit /
// network / other) decided by the backend. The banner shows the translated sentence for that code
// and keeps the raw backend text only behind an InfoTip (hover or keyboard); each row has one
// button: Sign in (auth / scope), Retry now (rate limit, which also retries by itself), Retry.
// Run: node --test src/lib/__tests__/calendarAccountError.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const SRC = fileURLToPath(new URL('../../', import.meta.url))
const CODES = ['auth', 'scope', 'rate_limit', 'network', 'other']

// Comments removed, so a commented-out line cannot satisfy a check.
const strip = (text) =>
  text
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
const read = (path) => strip(readFileSync(join(SRC, path), 'utf8'))
const banner = () => read('components/calendar/CalendarErrorBanner.vue')

const locale = (lang, ns) => JSON.parse(readFileSync(join(SRC, `i18n/locales/${lang}/${ns}.json`), 'utf8'))

test('every account error code has an en and a vi sentence', () => {
  for (const lang of ['en', 'vi']) {
    const cal = locale(lang, 'calendar')
    for (const code of ['network', 'other']) assert.ok(cal.accountError?.[code], `${lang} accountError.${code}`)
    const errs = locale(lang, 'calendarErrors')
    for (const key of ['relogin', 'signIn', 'rateLimit', 'retryNow', 'missingWriteHint']) {
      assert.ok(errs[key], `${lang} calendarErrors.${key}`)
    }
  }
})

test('the vi copy is the drawing\'s, and only en splits the count into two forms', () => {
  const vi = locale('vi', 'calendarErrors')
  assert.equal(vi.relogin, '{email} cần đăng nhập lại.')
  assert.equal(vi.signIn, 'Đăng nhập')
  assert.equal(vi.rateLimit, 'Google bảo chờ một chút. Tự thử lại sau {n} giây.')
  assert.equal(vi.retryNow, 'Thử ngay')
  assert.equal(vi.missingWriteHint, 'Bấm Kết nối lại để cấp quyền ghi lịch.')
  const en = locale('en', 'calendarErrors')
  assert.equal(en.rateLimit.split(' | ').length, 2)
  for (const form of en.rateLimit.split(' | ')) assert.match(form, /\{n\}/)
  assert.match(en.relogin, /\{email\}/)
})

test('the store type carries the same codes as the backend enum', () => {
  const store = read('stores/googleCalendar.ts')
  assert.match(store, /export type AccountErrorCode = 'auth' \| 'scope' \| 'rate_limit' \| 'network' \| 'other'/)
  assert.match(store, /export interface AccountError \{[^}]*\bcode: AccountErrorCode\b/)
  assert.match(store, /export interface AccountError \{[^}]*\bretry_after_secs: number \| null\b/)
  const rust = read('../src-tauri/src/commands/gcalendar_error.rs')
  const variants = rust.match(/pub enum AccountErrorCode \{([^}]*)\}/)[1]
  const names = [...variants.matchAll(/^\s*(\w+),/gm)].map((m) => m[1].replace(/(?<!^)([A-Z])/g, '_$1').toLowerCase())
  assert.deepEqual(names, CODES)
})

test('the banner sentence comes from the code; the raw message is only the InfoTip', () => {
  const src = banner()
  for (const code of ['network', 'other']) assert.match(src, new RegExp(`t\\('calendar\\.accountError\\.${code}'\\)`), code)
  const template = src.slice(src.indexOf('<template>'))
  assert.match(template, /t\('calendarErrors\.relogin', \{ email: accountDisplayName\(store\.accounts, err\) \}\)/)
  assert.match(template, /t\('calendarErrors\.rateLimit', waitSecs\(err\)\)/)
  assert.match(template, /t\('calendarErrors\.missingWriteHint'\)/)
  assert.doesNotMatch(template, /t\('calendar\.missingWriteHint'\)/)
  assert.match(template, /<InfoTip :text="err\.message" \/>/)
  assert.doesNotMatch(template, /:title="err\.message"/)
  // The message must not be interpolated as visible text anywhere.
  assert.doesNotMatch(template, /\{\{[^}]*err\.message[^}]*\}\}/)
  assert.match(template, /\{\{ errorText\(err\.code\) \}\}/)
})

test('each row has one button: Sign in, Retry now or Retry', () => {
  const src = banner()
  const template = src.slice(src.indexOf('<template>'))
  assert.match(src, /needsSignIn = \(code: AccountErrorCode\) => code === 'auth' \|\| code === 'scope'/)
  assert.match(template, /@click="signIn\(\[err\.account_id\], err\.account_id\)"/)
  assert.match(template, /t\('calendarErrors\.signIn'\)/)
  assert.match(template, /t\('calendarErrors\.retryNow'\)/)
  assert.match(template, /@click="store\.retryAccount\(err\.account_id\)"/)
  assert.match(template, /t\('calendar\.view\.retry'\)/)
  // No Reconnect beside Retry any more; the only Reconnect is the missing-write row's.
  assert.equal(template.match(/t\('calendar\.reconnect'\)/g).length, 1)
  for (const row of template.split('<Banner').slice(1)) {
    assert.equal(row.split('</Banner>')[0].match(/<Button\b/g).length, 1)
  }
})

test('the sign-in runs in place with the existing re-login, and the countdown stops on unmount', () => {
  const src = banner()
  assert.match(src, /await store\.reauthAccount\(id, attempt\)/)
  assert.match(read('stores/googleCalendar.ts'), /invoke<GoogleAccount>\('reauth_google_account', \{ id: accountId, attempt, \.\.\.\(scopeSet \? \{ scopeSet \} : \{\}\) \}\)/)
  assert.match(src, /useGoogleOauth\(\)/)
  assert.match(src, /<GoogleOauthPanel /)
  assert.match(src, /settingsLocation\(\{ section: 'connections', connectionsFilter: 'google' \}\)/)
  assert.match(src, /finally \{\s*oauth\.end\(attempt\)/)
  assert.match(src, /onBeforeUnmount\(stopTimer\)/)
  assert.match(src, /function stopTimer\(\) \{\s*if \(timer\) clearInterval\(timer\)/)
  assert.match(read('views/CalendarView.vue'), /<CalendarErrorBanner :standalone="standalone" \/>/)
})

test('the old regex classifier is gone and the token cache is dropped on re-login and removal', () => {
  for (const path of ['stores/googleCalendar.ts', 'components/calendar/EventEditorModal.vue', 'views/CalendarView.vue', 'components/calendar/CalendarErrorBanner.vue']) {
    assert.doesNotMatch(read(path), /isAuthError|accountsMissingScope/, path)
  }
  const google = read('../src-tauri/src/commands/google.rs')
  for (const fn of ['reauth_google_account', 'delete_google_account']) {
    const body = google.slice(google.indexOf(`pub async fn ${fn}(`)).split('\n}\n')[0]
    assert.match(body, /gcalendar::forget_access_token\(&id\);/, fn)
  }
})
