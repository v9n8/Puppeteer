// PR Inbox bots: no bot count anywhere in the review list, the header counts
// the PRs on screen, and the hide-bots switch lives outside the Display popover
// (search row + Bots group header). Static check: the repo has no
// component-mount tests. Patterns allow any whitespace, so a reformat does not
// break them; a changed condition does.
// Run: node --test src/lib/__tests__/prInboxBotsWiring.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const templateOf = (src) => src.slice(src.indexOf('<template>'))
const view = read('../../views/PrInboxView.vue')
const locale = (lang) => JSON.parse(read(`../../i18n/locales/${lang}/prInbox.json`))

/** Every opening tag `<Name …>` (attributes included). */
function openingTags(src, name) {
  const tags = []
  for (let at = src.indexOf(`<${name}`); at >= 0; at = src.indexOf(`<${name}`, at + 1)) {
    tags.push(src.slice(at, src.indexOf('>', at) + 1))
  }
  return tags
}

test('the review list shows no hidden-bot count and no "visible / total" header', () => {
  const template = templateOf(view)
  assert.doesNotMatch(template, /hiddenBotCount/)
  assert.doesNotMatch(template, /prInbox\.botsHidden/)
  assert.doesNotMatch(template, /count-title/)
  const header = view.match(/const headerCount = computed\(\(\) => \{([\s\S]*?)\n\}\)/)
  assert.ok(header, 'headerCount not found')
  assert.doesNotMatch(header[1], / \/ /)
  // No PR shown → no count pill, like the All tab (not a "0").
  assert.match(header[1], /return grouped\.value\.visibleCount > 0 \? grouped\.value\.visibleCount : null\s*$/m)
})

test('a list whose PRs are all hidden bots says so, with no number', () => {
  const row = templateOf(view).match(/v-else-if="grouped\.groups\.length === 0 && !filtering && elsewhere\.hiddenCount === 0"[^>]*>([\s\S]*?)<\/div>/)
  assert.ok(row, 'nothing-shown row not found')
  assert.match(row[1], /t\('prInbox\.nothingShown'\)/)
})

test('the bot-count and visible-of-total strings are gone in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const strings = locale(lang)
    for (const key of ['botsHidden', 'showBots', 'visibleOfTotal']) {
      assert.equal(strings[key], undefined, `${lang}: prInbox.${key} still present`)
    }
    assert.equal(typeof strings.nothingShown, 'string', `${lang}: prInbox.nothingShown missing`)
    assert.equal(typeof strings.showBotsAction, 'string', `${lang}: prInbox.showBotsAction missing`)
  }
})

test('the hide-bots toggle sits in the search row and flips store.hideBots', () => {
  const toggle = read('../../components/prInbox/PrInboxHideBotsToggle.vue')
  assert.match(toggle, /:aria-pressed="store\.hideBots"/)
  assert.match(toggle, /:aria-label="t\('prInbox\.hideBots'\)"/)
  assert.match(toggle, /store\.hideBots \? t\('prInbox\.showBotsAction'\) : t\('prInbox\.hideBots'\)/)
  assert.match(toggle, /@click="store\.setHideBots\(!store\.hideBots\)"/)
  assert.match(toggle, /<Bot\b/)
  const bar = templateOf(view).match(/<PrInboxSearchBar\s+v-if="store\.tab === 'review' && store\.items\.length > 0"[\s\S]*?<\/PrInboxSearchBar>/)
  assert.ok(bar, 'search row not found')
  assert.match(bar[0], /<template #trailing>\s*<PrInboxHideBotsToggle \/>/)
})

test('the Display popover keeps "Bot accounts" but no longer holds the hide-bots switch', () => {
  const popover = read('../../components/prInbox/PrInboxDisplayPopover.vue')
  assert.doesNotMatch(popover, /setHideBots/)
  assert.doesNotMatch(popover, /prInbox\.hideBots/)
  assert.match(popover, /prInbox\.botAccounts\.button/)
})

test('the Bots group header has a "Hide bots" button, revealed on hover, focus and touch', () => {
  const button = openingTags(templateOf(view), 'Button').find(tag => tag.includes("group.kind === 'bots'"))
  assert.ok(button, 'Bots-group button not found')
  assert.match(button, /@click="store\.setHideBots\(true\)"/)
  assert.match(button, /:aria-label="t\('prInbox\.hideBots'\)"/)
  for (const cls of ['invisible', 'group-hover/header:visible', 'group-focus-within/header:visible', 'pointer-coarse:visible']) {
    assert.ok(button.includes(cls), `missing class ${cls}`)
  }
})
