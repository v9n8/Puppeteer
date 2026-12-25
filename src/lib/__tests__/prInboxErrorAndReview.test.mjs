// PR Inbox: a failed refresh keeps the PRs already listed (the error banner is
// no longer a branch that replaces the list), and a review whose start fails
// stays linked to the run already created, so the next click opens that run
// instead of creating a second one. Static check: the repo has no
// component-mount tests.
// Run: node --test src/lib/__tests__/prInboxErrorAndReview.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const view = read('../../views/PrInboxView.vue')
const template = view.slice(view.indexOf('<template>'))

test('the error banner stands alone with a retry, outside the list chain', () => {
  assert.doesNotMatch(template, /v-else-if="store\.error"/)
  const banner = template.match(/<Banner v-if="store\.error"[^>]*>([\s\S]*?)<\/Banner>/)
  assert.ok(banner, 'standalone error banner not found')
  assert.match(banner[1], /<template #actions>[\s\S]*store\.refresh\(\)[\s\S]*common\.retry/)
  // Before the skeleton / empty / list chain, so it shows next to the list.
  assert.ok(banner.index < template.indexOf('store.loading && store.items.length === 0'))
  assert.match(template, /<EmptyState\s+v-else-if="store\.items\.length === 0 && !store\.error"/)
})

test("the review banner lists each failed account with GitHub's message", () => {
  const banner = template.match(/<Banner v-if="store\.warnings\.length > 0"[^>]*>([\s\S]*?)<\/Banner>/)
  assert.ok(banner, 'review warning banner not found')
  assert.match(banner[1], /<PrInboxAccountErrors :errors="store\.warnings"\s*\/>/)
  assert.doesNotMatch(template, /\.map\(w => w\.account_label\)\.join/)
})

test('the account list shows one truncated line per account, the full text in its title', () => {
  const src = read('../../components/prInbox/PrInboxAccountErrors.vue')
  const item = src.match(/<li\s+v-for="w in errors"[^>]*>([\s\S]*?)<\/li>/)
  assert.ok(item, 'account line not found')
  assert.match(item[0], /:key="w\.account_id"/)
  assert.match(item[0], /class="truncate"/)
  assert.match(item[0], /:title="`\$\{w\.account_label\}: \$\{w\.message\}`"/)
  assert.match(item[1], /\{\{ w\.account_label \}\}[\s\S]*\{\{ w\.message \}\}/)
  assert.match(src, /t\('prInbox\.partialFailBody'\)/)
})

test('startReview links the fetched run before starting it', () => {
  const body = view.match(/async function startReview\(item: PrInboxItem\)[^{]*\{([\s\S]*?)\n\}/)
  assert.ok(body, 'startReview not found')
  const link = body[1].indexOf("linkRun(key, run.id, 'fetched')")
  const start = body[1].indexOf('conductorStore.start(')
  assert.ok(link >= 0, "linkRun(key, run.id, 'fetched') not found")
  assert.ok(start >= 0, 'conductorStore.start( not found')
  assert.ok(link < start, 'linkRun must come before conductorStore.start(')
})

test('a fetched run shows as reviewing only while it is being started', () => {
  const card = read('../../components/prInbox/PrInboxCard.vue')
  assert.match(card, /const running = computed\(\(\) => props\.runStatus === 'running' \|\| \(props\.runStatus === 'fetched' && props\.reviewing\)\)/)
})
