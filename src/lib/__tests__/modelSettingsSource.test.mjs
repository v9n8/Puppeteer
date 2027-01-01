// Settings › Model while the default account needs a sign-in: the page reads the
// source pickSettingsSource picks, the notice names the default and offers the two
// fixes without switching anything itself, and a scan error shows even with no
// source. Source checks plus the strings.
// Run: node --test src/lib/__tests__/modelSettingsSource.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const PAGE = read('../../components/settings/ModelSettings.vue')
const NOTICE = read('../../components/settings/ModelSourceNotice.vue')

test('the page lists, counts, scans and reports the picked source', () => {
  assert.match(PAGE, /pickSettingsSource\(modelCatalog\.state, 'claude', claudeAccounts\.accounts\)/)
  assert.match(PAGE, /pickSettingsSource\(modelCatalog\.state, 'codex', codexAccounts\.accounts\)/)
  // Both tabs (and their counts) read the picked source's verified list.
  assert.match(PAGE, /verifiedRows\(modelCatalog\.state, e, sources\.value\[e\]\.key\)/)
  assert.match(PAGE, /modelCatalog\.status\(tab\.value, null, source\.value\.scanAccount\)/)
  assert.match(PAGE, /modelCatalog\.rescan\(tab\.value, source\.value\.scanAccount\)/)
  assert.match(PAGE, /modelCatalog\.sourceError\(tab\.value, null, scanAccount\)/)
  // The active-source getters would show the default's empty list again.
  assert.doesNotMatch(PAGE, /modelCatalog\.(claudeModels|codexModels|claudeRefreshedAt|codexRefreshedAt|claudeAccountLabel|codexAccountLabel|discoverClaude|refreshCodex)\b/)
})

test('the notice replaces the empty state; Scan is off with a reason when nothing is reachable', () => {
  assert.match(PAGE, /<ModelSourceNotice v-if="source\.needsLogin" :engine="tab" :source="source" \/>/)
  assert.match(PAGE, /<EmptyState\s+v-if="neverScanned && !source\.needsLogin"/)
  assert.match(PAGE, /:disabled="!source\.scannable" @click="scan"/)
  assert.match(PAGE, /<p v-if="!source\.scannable"[^>]*>\{\{ t\('modelSettings\.scanNoSource'\) \}\}<\/p>/)
})

test('the scan-error banner sits beside the empty state, not under a "scanned" guard', () => {
  const template = PAGE.slice(PAGE.indexOf('<template>'))
  const depth = (at, tag) => {
    const before = template.slice(0, at)
    return before.split(`<${tag}`).length - before.split(`</${tag}>`).length
  }
  const empty = template.indexOf('<EmptyState')
  const banner = template.indexOf('<Banner v-if="scanError && !scanning"')
  assert.ok(empty > 0 && banner > empty, 'both blocks exist, the banner after the empty state')
  for (const tag of ['template', 'div', 'section']) assert.equal(depth(banner, tag), depth(empty, tag), tag)
  // Its Retry only while a scan can reach a source.
  assert.match(template.slice(banner), /^[^]*?<template v-if="source\.scannable" #actions>\s*<Button[^>]*@click="scan">\s*<RotateCw/)
})

test('the notice opens Engines & accounts and sets the default through the stores, never scanning', () => {
  assert.match(NOTICE, /inject\(SETTINGS_OPEN_PLACE, null\)/)
  assert.match(NOTICE, /if \(!openPlace\) \{\s*console\.error\(/)
  assert.match(NOTICE, /openPlace\(\{ section: 'engines' \}\)\.catch\(\(e\) => console\.error\(/)
  assert.match(NOTICE, /await claudeAccounts\.setDefault\(other\.id\)/)
  assert.match(NOTICE, /await codexAccounts\.setDefault\(other\.id\)/)
  // One call at a time; a failure is shown and frees the button.
  assert.match(NOTICE, /if \(!other \|\| busy\.value\) return\s*busy\.value = true/)
  assert.match(NOTICE, /catch \(e\) \{\s*toastError\(e, \{ summary: t\('settings\.accounts\.setDefaultFailed'\) \}\)\s*\} finally \{\s*busy\.value = false/)
  assert.match(NOTICE, /<Button v-if="source\.other" size="xs" :disabled="busy" @click="setDefault">/)
  // The accounts change event reloads the catalog: no scan of its own.
  assert.doesNotMatch(NOTICE, /rescan\(|discoverClaude\(|refreshCodex\(/)
  assert.doesNotMatch(NOTICE, /catch\s*\{\s*\}|\.catch\(\(\) => \{\s*\}\)/)
  // Theme tokens only.
  assert.doesNotMatch(NOTICE, /#[0-9a-fA-F]{3,8}\b|\b(text|bg|border)-(red|green|blue|yellow|amber|orange|gray|zinc|slate|neutral|white|black)\b/)
})

test('the new strings exist in en and vi with their placeholders', () => {
  const KEYS = {
    'defaultAccount.needsLogin': ['{name}'],
    'defaultAccount.showing': ['{other}', '{name}'],
    'defaultAccount.openEngines': [],
    'defaultAccount.setDefault': ['{name}'],
    scanNoSource: [],
  }
  for (const lang of ['en', 'vi']) {
    const messages = JSON.parse(read(`../../i18n/locales/${lang}/modelSettings.json`))
    for (const [key, placeholders] of Object.entries(KEYS)) {
      const text = key.split('.').reduce((o, k) => o?.[k], messages)
      assert.equal(typeof text, 'string', `${lang} ${key}`)
      for (const p of placeholders) assert.ok(text.includes(p), `${lang} ${key} keeps ${p}`)
    }
  }
})
