// Unit tests for lib/calendarOnboarding.ts: the step the Calendar's first-run
// wizard opens on (one case per row of its step table), the step bar, where
// "Back" goes, and the scope set of a sign-in again from the Calendar screen.
// Run: node --test src/lib/__tests__/calendarOnboarding.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  GOOGLE_CLOUD_CONSOLE_URL,
  isSignInDisabled,
  onboardingBack,
  onboardingBar,
  onboardingStart,
  reauthScopeSet,
} from '../calendarOnboarding.ts'
import { isCalendarShown } from '../calendarPicker.ts'

const read = (rel) => readFileSync(new URL(`../../${rel}`, import.meta.url), 'utf8')
const base = { googleOn: true, hasClient: true, accountCount: 0, entry: 'screen', standalone: false }
const start = (over) => onboardingStart({ ...base, ...over })

const CAL_ONLY = 'https://www.googleapis.com/auth/calendar.readonly https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/userinfo.email openid'
const FULL = `https://www.googleapis.com/auth/drive https://www.googleapis.com/auth/gmail.modify ${CAL_ONLY}`

test('Google off: the wizard still opens on its step, with sign-in disabled; with accounts the grid shows', () => {
  assert.deepEqual(start({ googleOn: false, hasClient: false }), { step: 'client', signInDisabled: true })
  assert.deepEqual(start({ googleOn: false }), { step: 'signin', signInDisabled: true })
  assert.deepEqual(start({ googleOn: false, accountCount: 1 }), { step: 'grid', signInDisabled: true })
  assert.equal(isSignInDisabled(false), true)
  assert.equal(isSignInDisabled(true), false)
})

test('no client and no account: step 1 "Google app"', () => {
  assert.deepEqual(start({ hasClient: false }), { step: 'client', signInDisabled: false })
})

test('a saved client and no account: straight to step 2 "Sign in"', () => {
  assert.deepEqual(start({}), { step: 'signin', signInDisabled: false })
})

test('accounts (with or without the calendar scope): the screen shows the grid, "+ Add" opens sign-in', () => {
  assert.equal(start({ accountCount: 1 }).step, 'grid')
  assert.equal(start({ accountCount: 2, entry: 'add' }).step, 'signin')
})

test('accounts but the client is gone: the grid, and "+ Add" opens step 1 (sign-in needs a client)', () => {
  assert.equal(start({ hasClient: false, accountCount: 1 }).step, 'grid')
  assert.equal(start({ hasClient: false, accountCount: 1, entry: 'add' }).step, 'client')
})

test('detached window: no wizard steps, only "Connect in the main window"; with accounts the grid', () => {
  assert.equal(start({ standalone: true }).step, 'detached')
  assert.equal(start({ standalone: true, hasClient: false, googleOn: false }).step, 'detached')
  assert.equal(start({ standalone: true, accountCount: 1 }).step, 'grid')
  assert.equal(start({ standalone: true, accountCount: 1, entry: 'add' }).step, 'detached')
})

test('step bar: steps before the current one are done, a skipped step 1 included', () => {
  assert.deepEqual(onboardingBar('client'), ['current', 'todo', 'todo'])
  assert.deepEqual(onboardingBar('signin'), ['done', 'current', 'todo'])
  assert.deepEqual(onboardingBar('pick'), ['done', 'done', 'current'])
})

test('Back: step 3 → 2, step 2 → 1 when step 1 was shown, else back to the grid only when there is one', () => {
  assert.equal(onboardingBack('pick', 'signin', 1), 'signin')
  assert.equal(onboardingBack('pick', 'client', 1), 'signin')
  assert.equal(onboardingBack('signin', 'client', 0), 'client')
  assert.equal(onboardingBack('signin', 'signin', 0), null)
  assert.equal(onboardingBack('signin', 'signin', 1), 'close')
  assert.equal(onboardingBack('client', 'client', 0), null)
  assert.equal(onboardingBack('client', 'client', 2), 'close')
  assert.equal(onboardingBack('detached', 'detached', 0), null)
  assert.equal(onboardingBack('detached', 'detached', 1), 'close')
})

test('sign-in again from the Calendar asks for Calendar only when the account has nothing more', () => {
  assert.equal(reauthScopeSet(CAL_ONLY), 'calendar')
  assert.equal(reauthScopeSet('https://www.googleapis.com/auth/calendar.readonly  openid\n'), 'calendar')
})

test('any other scope, or an unknown / empty scope, keeps the full consent (never takes a permission away)', () => {
  assert.equal(reauthScopeSet(FULL), undefined)
  // Google's full Calendar scope: the calendar-only pair would narrow it.
  assert.equal(reauthScopeSet('https://www.googleapis.com/auth/calendar https://www.googleapis.com/auth/userinfo.email'), undefined)
  // Drive and Gmail without Calendar (an old account): full, which also grants the calendar.
  assert.equal(reauthScopeSet('https://www.googleapis.com/auth/drive https://www.googleapis.com/auth/gmail.modify openid'), undefined)
  for (const extra of ['drive.file', 'drive.readonly', 'gmail.readonly']) {
    assert.equal(reauthScopeSet(`${CAL_ONLY} https://www.googleapis.com/auth/${extra}`), undefined, extra)
  }
  assert.equal(reauthScopeSet(''), undefined)
  assert.equal(reauthScopeSet('   '), undefined)
  assert.equal(reauthScopeSet(undefined), undefined)
  assert.equal(reauthScopeSet(null), undefined)
})

test('the console button opens Google Cloud Console over https', () => {
  assert.equal(GOOGLE_CLOUD_CONSOLE_URL, 'https://console.cloud.google.com/')
})

// Wiring, read from the source (the repo has no component-mount tests).

test('the wizard signs in with the calendar-only set, and an empty label stops before any call', () => {
  const src = read('components/calendar/CalendarOnboarding.vue')
  const body = src.slice(src.indexOf('async function signIn()'))
  assert.match(body, /scopeSet: 'calendar'/)
  const guard = body.indexOf("labelError.value = t('cloudAccounts.google.enterLabel')")
  assert.ok(guard > 0 && guard < body.indexOf('googleAccounts.add('), 'label check runs before the sign-in')
  assert.match(src, /type="password"/)
  assert.match(src, /mergeScreen\(\{ screen: 'calendar', path: CALENDAR_PATH \}\)/)
})

test('a second account after step 1 reuses the saved client and its Back closes the wizard', () => {
  const src = read('components/calendar/CalendarOnboarding.vue')
  const body = src.slice(src.indexOf('async function signIn()'))
  const added = body.indexOf('googleAccounts.add(')
  const reset = body.indexOf("first.value = 'signin'")
  assert.ok(reset > added && reset < body.indexOf("step.value = 'pick'"), 'step 1 is forgotten once the sign-in succeeded')
  // The pair goes only with the sign-in right after step 1.
  assert.match(body, /\.\.\.\(first\.value === 'client' \? \{ clientId:/)
  // What "Back" then does on that second step 2, with one account.
  assert.equal(onboardingBack('signin', 'signin', 1), 'close')
})

test('Calendar re-auth picks its set from the account scope; Settings re-auth stays full', () => {
  assert.match(read('stores/googleCalendar.ts'), /reauthScopeSet\(accounts\.value\.find\(a => a\.id === accountId\)\?\.scope\)/)
  assert.match(read('components/settings/GoogleAccountsSettings.vue'), /invoke<GoogleAccount>\('reauth_google_account', \{ id, attempt \}\)/)
  assert.doesNotMatch(read('components/settings/GoogleAccountsSettings.vue'), /scopeSet/)
})

test('the view shows the wizard instead of the grid and keeps the shortcuts off behind it', () => {
  const view = read('views/CalendarView.vue')
  assert.match(view, /<CalendarOnboarding\s+v-if="showOnboarding"/)
  assert.match(view, /if \(showOnboarding\.value \|\| /)
  assert.match(view, /<CalendarHeaderControls v-if="!showOnboarding"/)
  assert.match(view, /<CalendarPicker v-if="!showOnboarding" [^>]*@add-account="onboardingEntry = 'add'"/)
  assert.match(read('components/calendar/CalendarPicker.vue'), /emit\('addAccount'\)/)
})

test('a new account the saved choice does not name shows Google\'s default calendars', () => {
  const saved = ['A|work']
  const cal = (calendar_id, selected, primary) => ({ account_id: 'B', calendar_id, selected, primary, access_role: 'owner' })
  assert.equal(isCalendarShown(cal('p', false, true), saved), true)
  assert.equal(isCalendarShown(cal('s', true, false), saved), true)
  assert.equal(isCalendarShown(cal('x', false, false), saved), false)
})

test('step 3 saves the choice only when a tick changed; Google off shows its own banner with no account', () => {
  const src = read('components/calendar/CalendarOnboarding.vue')
  assert.match(src, /if \(touched\.value && draft\.value\) \{[\s\S]*?await store\.setShownCalendars\(draft\.value\)/)
  assert.match(src, /signInDisabled && !store\.accounts\.length/)
  assert.match(src, /openFeatures\(\[GOOGLE_FEATURE\]\)/)
})

test('missing label or client pair is shown on the field itself (aria-invalid), not in a banner', () => {
  const src = read('components/calendar/CalendarOnboarding.vue')
  assert.match(src, /<FormField :label="t\('cloudAccounts\.google\.accountLabel'\)" :error="labelError">/)
  assert.match(src, /<FormField :label="t\('cloudAccounts\.google\.clientId'\)" :error="clientIdError">/)
  assert.match(src, /<FormField :label="t\('cloudAccounts\.google\.clientSecret'\)" :error="clientSecretError">/)
  assert.doesNotMatch(src, /error\.value = t\('cloudAccounts\.google\.(enterLabel|enterBothCreds)'\)/)
})
