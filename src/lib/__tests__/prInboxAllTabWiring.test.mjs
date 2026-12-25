// PR Inbox "All" tab (the review list and My PRs together) and the refresh on
// opening the inbox. Static check: the repo has no component-mount tests.
// Patterns allow any whitespace, so a reformat does not break them; a changed
// condition does.
// Run: node --test src/lib/__tests__/prInboxAllTabWiring.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const templateOf = (src) => src.slice(src.indexOf('<template>'))
const view = read('../../views/PrInboxView.vue')
const template = templateOf(view)

/** Every opening tag `<Name …>` (attributes included). */
function openingTags(src, name) {
  const tags = []
  for (let at = src.indexOf(`<${name}`); at >= 0; at = src.indexOf(`<${name}`, at + 1)) {
    tags.push({ at, tag: src.slice(at, src.indexOf('>', at) + 1) })
  }
  return tags
}

test('the tabs are All, To review, My PRs, in that order', () => {
  const tabs = view.match(/const tabOptions = computed\(\(\) => \[([\s\S]*?)\n\]\)/)
  assert.ok(tabs, 'tabOptions not found')
  const values = [...tabs[1].matchAll(/value: '(\w+)'/g)].map(m => m[1])
  assert.deepEqual(values, ['all', 'review', 'mine'])
  for (const lang of ['en', 'vi']) {
    const strings = JSON.parse(read(`../../i18n/locales/${lang}/prInbox.json`))
    assert.equal(typeof strings.tabs.all, 'string', `${lang}: prInbox.tabs.all missing`)
  }
})

test('All shows both sections, each title opening its own tab', () => {
  const headers = openingTags(template, 'PrInboxSectionHeader')
  assert.equal(headers.length, 2)
  assert.match(headers[0].tag, /v-if="showAllSections"/)
  assert.match(headers[0].tag, /:count="grouped\.visibleCount"/)
  assert.match(headers[0].tag, /@open="store\.setTab\('review'\)"/)
  assert.match(headers[1].tag, /:count="myPrs\.items\.length"/)
  assert.match(headers[1].tag, /@open="store\.setTab\('mine'\)"/)
  // My PRs below the review list, in its embedded (short empty line) form.
  const mine = template.match(/<template v-if="showAllSections">\s*<PrInboxSectionHeader[^>]*>\s*<MyPrList embedded :now="now" \/>\s*<\/template>/)
  assert.ok(mine, 'My PRs section of All not found')
  assert.match(view, /const showAllSections = computed\(\(\) => store\.tab === 'all' && !allEmpty\.value\)/)
  const header = templateOf(read('../../components/prInbox/PrInboxSectionHeader.vue'))
  assert.match(header, /<h2[\s\S]*<button[\s\S]*@click="emit\('open'\)"/)
})

test('the All review section carries the hide-bots toggle, so hidden bots can come back there', () => {
  const review = template.match(/<PrInboxSectionHeader\s+v-if="showAllSections"[^>]*>([\s\S]*?)<\/PrInboxSectionHeader>/)
  assert.ok(review, 'All review section header with content not found')
  assert.match(review[1], /<PrInboxHideBotsToggle v-if="store\.items\.length > 0" \/>/)
  const header = templateOf(read('../../components/prInbox/PrInboxSectionHeader.vue'))
  assert.match(header, /<\/h2>\s*<slot \/>/)
})

test('the section title names its count to screen readers', () => {
  const header = read('../../components/prInbox/PrInboxSectionHeader.vue')
  assert.match(header, /:aria-label="t\('prInbox\.all\.openSection', \{ section: title, count \}\)"/)
  for (const lang of ['en', 'vi']) {
    const strings = JSON.parse(read(`../../i18n/locales/${lang}/prInbox.json`))
    assert.match(strings.all.openSection, /\{count\}/, `${lang}: prInbox.all.openSection lacks {count}`)
  }
})

test('the header count on All adds the shown review PRs and My PRs', () => {
  const header = view.match(/const headerCount = computed\(\(\) => \{([\s\S]*?)\n\}\)/)
  assert.ok(header, 'headerCount not found')
  assert.match(header[1], /if \(store\.tab === 'all'\)\s*\{\s*const sum = grouped\.value\.visibleCount \+ myPrs\.items\.length/)
})

test('All lists the same review PRs as "To review" minus search and filters', () => {
  // One list source: hidden PRs and hidden bots are cut the same way on both tabs.
  assert.match(view, /const filtering = computed\(\(\) => store\.tab === 'review' && \(/)
  assert.match(view, /const filtered = computed\(\(\) => store\.tab === 'review'\s*\?\s*applyFilters\(elsewhere\.value\.visible,[^)]*\)\s*:\s*elsewhere\.value\.visible\)/)
  assert.match(view, /const elsewhere = computed\(\(\) => splitReviewedElsewhere\(reviewItems\.value,/)
  assert.match(view, /hideBots: store\.hideBots,/)
  assert.equal((template.match(/v-for="group in grouped\.groups"/g) ?? []).length, 1)
})

test('an empty review section on All is one short line, not the big empty state', () => {
  const line = template.match(/<p\s+v-else-if="store\.tab === 'all' && store\.items\.length === 0 && !store\.error && !allEmpty"[^>]*>\s*\{\{ t\('prInbox\.all\.reviewEmpty'\) \}\}/)
  assert.ok(line, 'short review-empty line not found')
  assert.ok(line.index < template.indexOf('<EmptyState'), 'the short line must come before the empty state in the chain')
  const list = templateOf(read('../../components/prInbox/MyPrList.vue'))
  assert.match(list, /<p\s+v-else-if="embedded && store\.items\.length === 0 && !store\.error"[^>]*>\s*\{\{ t\('prInbox\.mine\.empty'\) \}\}/)
})

test('opening the inbox refreshes once, the cached round showing meanwhile', () => {
  const mount = view.match(/onMounted\(async \(\) => \{([\s\S]*?)\n\}\)/)
  assert.ok(mount, 'onMounted not found')
  assert.match(mount[1], /await store\.startSync\(\)\s*(?:\/\/[^\n]*\s*)*if \(!store\.loading\) void store\.refresh\(\)/)
  assert.doesNotMatch(mount[1], /lastRefreshedAt/)
})
