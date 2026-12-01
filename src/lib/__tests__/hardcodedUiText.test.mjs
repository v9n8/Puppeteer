// UI text that was written in English straight into the template goes through
// i18n (StreamLog.vue is left for its split: it is over the file-size cap).
// Static check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/hardcodedUiText.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(`../../${rel}`, import.meta.url), 'utf8')
const json = (rel) => JSON.parse(read(rel))

test('FileTreeNode: an empty folder label comes from files.tree.empty', () => {
  const src = read('components/FileTreeNode.vue')
  assert.doesNotMatch(src, />\s*empty\s*</)
  assert.match(src, /\{\{ t\('files\.tree\.empty'\) \}\}/)
})

test('PairingQr: countdown, copy and error texts come from remote.session', () => {
  const src = read('components/remote/PairingQr.vue')
  for (const text of ['Expires in', "'Copied!'", "'Copy link'", 'Scan from the Controller', 'Could not copy', 'Could not render']) {
    assert.ok(!src.includes(text), `hard-coded "${text}" left`)
  }
  assert.match(src, /t\('remote\.session\.expiresIn', \{ n: remaining \}\)/)
  for (const lang of ['en', 'vi']) {
    const s = json(`i18n/locales/${lang}/remote.json`).session
    for (const k of ['expiresIn', 'qrRenderFailed', 'copyFailed', 'copied', 'copyLink', 'scanCaption']) {
      assert.equal(typeof s[k], 'string', `${lang} remote.session.${k}`)
    }
  }
})

test('Drawer: the close button is labelled like Modal (common.close / common.closeEsc)', () => {
  const src = read('components/ui/Drawer.vue')
  assert.doesNotMatch(src, /\saria-label="Close"|\stitle="Close \(Esc\)"/)
  assert.match(src, /:aria-label="t\('common\.close'\)"/)
  assert.match(src, /:title="t\('common\.closeEsc'\)"/)
})

test('controller SessionUsageBar: the 5-hour window title and reset text come from controller.planBar', () => {
  const src = read('controller/components/SessionUsageBar.vue')
  assert.doesNotMatch(src, /title="claude\.ai subscription/)
  assert.doesNotMatch(src, /· resets /)
  assert.match(src, /:title="t\('controller\.planBar\.fiveHourTitle'\)"/)
  for (const lang of ['en', 'vi']) {
    const p = json(`i18n/locales/${lang}/controller.json`).planBar
    assert.equal(typeof p.fiveHourTitle, 'string')
    assert.match(p.fiveHourResets, /\{left\}/)
  }
})

test('Calendar: the translate language name comes from Intl in the UI locale, not an English table', () => {
  const src = read('views/CalendarView.vue')
  assert.doesNotMatch(src, /LANG_NAMES|'Vietnamese'/)
  assert.match(src, /new Intl\.DisplayNames\(\[jsLocale\.value\], \{ type: 'language' \}\)\.of\(targetLang\.value\)/)
})
