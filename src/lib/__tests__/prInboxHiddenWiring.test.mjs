// PR Inbox "Hide this PR": the glue between the pure helpers (lib/prInboxHidden,
// tested in prInboxHidden.test.mjs), the store, the sidebar badge and the
// templates. Static check: the repo has no component-mount tests. Patterns allow
// any whitespace, so a reformat does not break them; a changed condition does.
// Run: node --test src/lib/__tests__/prInboxHiddenWiring.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const templateOf = (src) => src.slice(src.indexOf('<template>'))
const store = read('../../stores/prInbox.ts')
const view = read('../../views/PrInboxView.vue')

/** Body of `function <name>(…) { … }` in the store (2-space indented). */
function storeFn(name) {
  const m = store.match(new RegExp(`function ${name}\\([^)]*\\)\\s*\\{([\\s\\S]*?)\\n {2}\\}`))
  assert.ok(m, `${name} not found`)
  return m[1]
}

test('hidden PR keys persist in localStorage, are read at start and follow other windows', () => {
  assert.match(store, /const HIDDEN_PRS_KEY = 'puppeteer\.prInbox\.hiddenPrs'/)
  assert.match(store, /const hiddenPrs = ref<string\[\]>\(\s*sanitizeHiddenPrKeys\(\s*readJson\(HIDDEN_PRS_KEY\)\s*\)\s*\)/)
  assert.match(store, /\.key === HIDDEN_PRS_KEY\)\s*hiddenPrs\.value = sanitizeHiddenPrKeys\(\s*readJson\(HIDDEN_PRS_KEY\)\s*\)/)
  assert.match(storeFn('setHiddenPrs'), /writeStorage\(\s*HIDDEN_PRS_KEY\s*,\s*JSON\.stringify\(hiddenPrs\.value\)\s*\)/)
})

test('a round shown prunes the hidden keys', () => {
  const apply = storeFn('apply')
  const ignoreOld = apply.indexOf('return')
  const prune = apply.search(/pruneHiddenPrKeys\(\s*hiddenPrs\.value\s*,\s*inbox\s*,\s*githubAccountIds\(\)\s*\)/)
  assert.ok(prune > ignoreOld, 'prune must run after the older-round guard')
})

test('hide / show again change exactly one key; show all clears them', () => {
  assert.match(storeFn('hidePr'), /setHiddenPrs\(\s*\[\s*\.\.\.hiddenPrs\.value\s*,\s*hiddenPrKey\(item\)\s*\]\s*\)/)
  assert.match(storeFn('unhidePr'), /setHiddenPrs\(\s*hiddenPrs\.value\.filter\(\s*k => k !== key\s*\)\s*\)/)
  assert.match(storeFn('unhideAllPrs'), /setHiddenPrs\(\s*\[\]\s*\)/)
})

test('the review list, its count and filter options start from the PRs not hidden', () => {
  assert.match(view, /const reviewItems = computed\(\(\) => withoutHiddenPrs\(store\.items, store\.hiddenPrs\)\)/)
  assert.match(view, /const elsewhere = computed\(\(\) => splitReviewedElsewhere\(reviewItems\.value,/)
  assert.match(view, /return grouped\.value\.visibleCount/)
})

test('the card menu hides the PR; the list never says how many are hidden', () => {
  const template = templateOf(view)
  assert.match(template, /<DropdownItem @click="store\.hidePr\(menu\.item\)">\s*<EyeOff[^>]*\/>\s*\{\{ t\('prInbox\.hidePr'\) \}\}/)
  assert.doesNotMatch(template, /hiddenPrs/)
})

test('the sidebar badge leaves hidden PRs out', () => {
  const sidebar = read('../../components/app/AppSidebar.vue')
  assert.match(sidebar, /prInboxBadgeCount\(\s*prInbox\.items\s*,\s*prInbox\.hideBots\s*,\s*prInbox\.botLogins\s*,\s*prInbox\.hiddenPrs\s*\)/)
})

test('the Display popover lists hidden PRs with "Show again" and "Show all again"', () => {
  const popover = read('../../components/prInbox/PrInboxDisplayPopover.vue')
  assert.match(templateOf(popover), /<PrInboxHiddenPrs \/>/)
  const section = read('../../components/prInbox/PrInboxHiddenPrs.vue')
  assert.match(section, /hiddenPrsIn\(\s*store\.items\s*,\s*store\.hiddenPrs\s*\)/)
  // Enabled while any key is stored, even with none in this round: "Show all
  // again" is the only way to clear those.
  assert.match(section, /:disabled="store\.hiddenPrs\.length === 0"/)
  assert.match(templateOf(section), /<template v-if="expanded">/)
  assert.match(section, /:aria-expanded="expanded"/)
  assert.match(section, /@click="store\.unhidePr\(hiddenPrKey\(item\)\)"/)
  assert.match(section, /@click="store\.unhideAllPrs\(\)"/)
})
