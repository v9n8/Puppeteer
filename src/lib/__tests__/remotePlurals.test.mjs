// Plural forms of the Remote / controller strings that carry {count}; the app-wide guard is i18nPlurals.test.mjs.
// Run: node --test src/lib/__tests__/remotePlurals.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createI18n } from 'vue-i18n'

const NS = ['remote', 'controller']
const locale = (lang, ns) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/${ns}.json`, import.meta.url), 'utf8'))
const messages = (lang) => Object.fromEntries(NS.map((ns) => [ns, locale(lang, ns)]))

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
