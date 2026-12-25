// PR Inbox "My PRs" tab: the glue between the pure helpers (lib/myPrs, tested in
// myPrs.test.mjs), the stores, the click handler and the templates. Static check:
// the repo has no component-mount tests. Patterns allow any whitespace, so a
// reformat does not break them; a changed condition does.
// Run: node --test src/lib/__tests__/myPrsWiring.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const templateOf = (src) => src.slice(src.indexOf('<template>'))

/** The opening tag `<Name …>` (attributes included) at or after `from`. */
function openingTag(src, name, from = 0) {
  const at = src.indexOf(`<${name}`, from)
  assert.ok(at >= 0, `<${name}> not found`)
  return { at, tag: src.slice(at, src.indexOf('>', at) + 1) }
}

test('the PR Inbox store reads the remembered tab, writes it on change and follows other windows', () => {
  const store = read('../../stores/prInbox.ts')
  assert.match(store, /ref<InboxTab>\(\s*readInboxTab\(\s*\(\)\s*=>\s*localStorage\s*\)\s*\)/)
  const setTab = store.match(/function setTab\(value: InboxTab\)\s*\{([\s\S]*?)\n {2}\}/)
  assert.ok(setTab, 'setTab not found')
  assert.match(setTab[1], /tab\.value\s*=\s*value/)
  assert.match(setTab[1], /writeInboxTab\(\s*\(\)\s*=>\s*localStorage\s*,\s*value\s*\)/)
  assert.match(store, /\.key\s*===\s*INBOX_TAB_KEY\s*\)\s*tab\.value\s*=\s*readInboxTab\(\s*\(\)\s*=>\s*localStorage\s*\)/)
})

test('a notification click sets the tab from its payload, then opens the PR Inbox', () => {
  const src = read('../../composables/useMainWindowEvents.ts')
  const at = src.search(/listen(<[^>]*>)?\(\s*PR_INBOX_NOTIFICATION_CLICKED\s*,/)
  assert.ok(at >= 0, 'click listener not found')
  const handler = src.slice(at, src.indexOf('\n      })', at))
  const set = handler.search(/usePrInboxStore\(\)\.setTab\(\s*inboxTabOf\(\s*(\w+)\.payload\s*\)\s*\)/)
  const open = handler.indexOf('openRouteFromWindow(PR_INBOX_PATH)')
  assert.ok(set >= 0, 'the click does not set the tab from its payload')
  assert.ok(open > set, 'the tab must be set before the screen opens')
})

test('the review banners show on "To review" and "All", search and filter chips on "To review" only; "My PRs" mounts its list', () => {
  const view = templateOf(read('../../views/PrInboxView.vue'))
  const block = view.match(/<template v-if="store\.tab !== 'mine'">([\s\S]*?)<\/template>\s*<!--[^]*?-->\s*<MyPrList/)
  assert.ok(block, 'review banner block (right before MyPrList) not found')
  assert.match(block[1], /<Banner v-if="store\.warnings\.length > 0"/)
  assert.match(block[1], /<Banner v-if="store\.error"/)
  const list = openingTag(view, 'MyPrList')
  assert.match(list.tag, /v-if="store\.tab === 'mine'"/)
  // The review list's chain continues after it, so the two never show together.
  assert.match(view.slice(list.at + list.tag.length), /^\s*(<!--[^]*?-->\s*)?<div v-else-if="store\.loading && store\.items\.length === 0"/)
  assert.match(openingTag(view, 'PrInboxSearchBar').tag, /v-if="store\.tab === 'review' && /)
  assert.match(view, /v-if="store\.tab === 'review' && activeFilterChips\.length > 0"/)
})

test('My PRs list: its own banner title, a skeleton until a round arrives, no empty state under an error', () => {
  const list = templateOf(read('../../components/prInbox/MyPrList.vue'))
  assert.match(list, /t\(\s*'prInbox\.mine\.partialFailTitle'\s*,\s*store\.warnings\.length\s*\)/)
  assert.doesNotMatch(list, /'prInbox\.partialFailTitle'/)
  assert.match(list, /<div v-if="!store\.loaded"/)
  assert.match(openingTag(list, 'EmptyState').tag, /v-else-if="store\.items\.length === 0 && !store\.error"/)
  assert.match(list, /<Banner v-if="store\.error"[^>]*>[\s\S]*?common\.retry[\s\S]*?<\/Banner>/)
})

test("the My PRs banner lists each failed account with GitHub's message", () => {
  const list = templateOf(read('../../components/prInbox/MyPrList.vue'))
  const banner = list.match(/<Banner v-if="store\.warnings\.length > 0"[^>]*>([\s\S]*?)<\/Banner>/)
  assert.ok(banner, 'My PRs warning banner not found')
  assert.match(banner[1], /<PrInboxAccountErrors :errors="store\.warnings"\s*\/>/)
  assert.doesNotMatch(list, /\.map\(w => w\.account_label\)\.join/)
})

test('a row passes the thread count as the plural choice', () => {
  const row = read('../../components/prInbox/MyPrRow.vue')
  assert.match(row, /t\(\s*'prInbox\.mine\.threads'\s*,\s*\{\s*count:\s*item\.open_threads\s*\}\s*,\s*item\.open_threads\s*\)/)
})

test('the My PRs store ignores an older round and is loaded only once a round arrived', () => {
  const store = read('../../stores/myPrs.ts')
  assert.match(store, /if \(\s*isOlderRound\(\s*lastRefreshedAt\.value\s*,\s*mine\.fetched_at\s*\)\s*\)\s*return/)
  assert.match(store, /const loaded = computed\(\(\) => lastRefreshedAt\.value !== null\)/)
})

test('the My PRs event name and the click payload match the backend', () => {
  const ts = read('../prInboxWindow.ts').match(/MY_PRS_UPDATED_EVENT = '([^']+)'/)
  const rs = read('../../../src-tauri/src/pr_inbox/my_prs/mod.rs').match(/pub const UPDATED_EVENT: &str = "([^"]+)"/)
  assert.ok(ts && rs, 'event constants not found')
  assert.equal(ts[1], rs[1])
  // `InboxTab` serializes snake_case: "review" / "mine", what `inboxTabOf` reads.
  assert.match(read('../../../src-tauri/src/pr_inbox/mod.rs'), /#\[serde\(rename_all = "snake_case"\)\]\s*pub\(crate\) enum InboxTab \{\s*Review,\s*Mine,\s*\}/)
})

test('the My PRs notification title is singular for one update (en)', () => {
  const notify = read('../../../src-tauri/src/pr_inbox/my_prs/notify.rs')
  assert.match(notify, /\(false, 1\) => "1 new update on your PRs"/)
  assert.match(notify, /\(false, _\) => format!\("\{count\} new updates on your PRs"\)/)
})

test('"Updated … ago" in the header follows the round of the tab shown', () => {
  const view = read('../../views/PrInboxView.vue')
  const label = view.match(/const updatedLabel = computed\(\(\) => \{([\s\S]*?)\n\}\)/)
  assert.ok(label, 'updatedLabel not found')
  assert.match(label[1], /store\.tab === 'mine'\s*\?\s*myPrs\.lastRefreshedAt\s*:\s*store\.lastRefreshedAt/)
  assert.doesNotMatch(label[1], /updatedAgo\(\s*store\.lastRefreshedAt/)
})
