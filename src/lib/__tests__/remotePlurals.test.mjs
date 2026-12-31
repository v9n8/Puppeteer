// Plural forms of the Remote / controller strings that carry {count}.
// Run: node --test src/lib/__tests__/remotePlurals.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createI18n } from 'vue-i18n'

const NS = ['remote', 'controller']
const locale = (lang, ns) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/${ns}.json`, import.meta.url), 'utf8'))
const messages = (lang) => Object.fromEntries(NS.map((ns) => [ns, locale(lang, ns)]))

function* leaves(node, prefix) {
  for (const [key, value] of Object.entries(node)) {
    const path = `${prefix}.${key}`
    if (value && typeof value === 'object') yield* leaves(value, path)
    else if (typeof value === 'string') yield [path, value]
  }
}

test('attempts left and cleared entries: singular for 1, plural otherwise (en); vi has one form', () => {
  const i18n = createI18n({ legacy: false, locale: 'en', messages: { en: messages('en'), vi: messages('vi') } })
  const { t } = i18n.global
  // Same call shape as RemotePairingPanel.vue / RemoteActivityLog.vue: named count only.
  assert.equal(t('remote.session.attemptsLeft', { count: 1 }), '1 attempt left')
  assert.equal(t('remote.session.attemptsLeft', { count: 2 }), '2 attempts left')
  assert.equal(t('remote.session.attemptsLeft', { count: 0 }), '0 attempts left')
  assert.equal(t('remote.settings.toast.auditCleared', { count: 1 }), 'Cleared 1 audit entry')
  assert.equal(t('remote.settings.toast.auditCleared', { count: 3 }), 'Cleared 3 audit entries')
  // Controller call shape: the number as the plural argument.
  assert.equal(t('controller.browser.runCount', 1), '1 run')
  assert.equal(t('controller.browser.runCount', 2), '2 runs')
  i18n.global.locale.value = 'vi'
  assert.equal(t('remote.session.attemptsLeft', { count: 1 }), 'Còn 1 lần thử')
  assert.equal(t('remote.session.attemptsLeft', { count: 2 }), 'Còn 2 lần thử')
})

// A badge number after a label, not a counted noun. Keyed on the exact text, so a reworded string is checked again.
const SINGLE_FORM_OK = new Map([['controller.inbox.waiting', 'Waiting for you · {count}']])

test('every en {count} string of remote / controller has a singular and a plural form', () => {
  const missing = []
  for (const ns of NS) {
    for (const [key, text] of leaves(locale('en', ns), ns)) {
      if (text.includes('{count}') && !text.includes('|') && SINGLE_FORM_OK.get(key) !== text) missing.push(key)
    }
  }
  assert.deepEqual(missing, [])
})
