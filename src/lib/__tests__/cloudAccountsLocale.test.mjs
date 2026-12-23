// The AWS / Azure / Google account strings live in their own cloudAccounts
// namespace so settings.json stays under the file size cap; en and vi carry
// the same keys, none empty.
// Run: node --test src/lib/__tests__/cloudAccountsLocale.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const BLOCKS = ['google', 'aws', 'azure']
const read = (lang, ns) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/${ns}.json`, import.meta.url), 'utf8'))

test('the cloud account blocks live in cloudAccounts, not settings', () => {
  for (const lang of ['en', 'vi']) {
    const cloud = read(lang, 'cloudAccounts')
    const settings = read(lang, 'settings')
    assert.deepEqual(Object.keys(cloud), BLOCKS, lang)
    for (const b of BLOCKS) assert.equal(settings[b], undefined, `${lang} settings.${b}`)
    // The connection type labels are not part of the move.
    assert.ok(settings.connections.types.aws, `${lang} connections.types.aws`)
    assert.ok(settings.connections.types.azure, `${lang} connections.types.azure`)
  }
})

test('en and vi cloudAccounts match key for key', () => {
  const en = read('en', 'cloudAccounts')
  const vi = read('vi', 'cloudAccounts')
  for (const b of BLOCKS) {
    assert.deepEqual(Object.keys(vi[b]).sort(), Object.keys(en[b]).sort(), b)
    for (const [lang, block] of [['en', en[b]], ['vi', vi[b]]]) {
      for (const [key, value] of Object.entries(block)) {
        assert.equal(typeof value, 'string', `${lang} ${b}.${key}`)
        assert.ok(value.trim(), `${lang} ${b}.${key}`)
      }
    }
  }
})
