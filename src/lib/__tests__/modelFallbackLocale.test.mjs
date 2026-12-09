// The Codex fallback model row's strings (Settings › Session defaults): en and
// vi carry the same keys, none empty, and vi is translated.
// Run: node --test src/lib/__tests__/modelFallbackLocale.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/modelFallback.json`, import.meta.url), 'utf8'))

test('en and vi modelFallback strings match key for key', () => {
  const en = read('en')
  const vi = read('vi')
  assert.deepEqual(Object.keys(vi).sort(), Object.keys(en).sort())
  for (const key of ['codexLabel', 'codexHint']) {
    assert.ok(en[key]?.trim(), `en ${key}`)
    assert.ok(vi[key]?.trim(), `vi ${key}`)
    assert.notEqual(vi[key], en[key], `vi ${key} is translated`)
  }
})
