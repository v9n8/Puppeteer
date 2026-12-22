// GitHub Mentions: the glue between the pure helpers (lib/githubMentions, tested
// in githubMentions.test.mjs), the store, the sidebar, the screen and the
// locales. Static checks: the repo has no component-mount tests. Patterns allow
// any whitespace, so a reformat does not break them; a changed condition does.
// Run: node --test src/lib/__tests__/githubMentionsWiring.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { MENTIONS_FEATURE, MENTIONS_PATH } from '../githubMentions.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const locale = (lang) => JSON.parse(read(`../../i18n/locales/${lang}/githubMentions.json`))

test('the path and switch constants match the nav entry and the backend', () => {
  const entry = read('../navigation.ts').split('\n').find(l => l.includes('icon: AtSign'))
  assert.ok(entry, 'no Mentions nav entry')
  assert.ok(entry.includes(`path: '${MENTIONS_PATH}'`), entry)
  assert.ok(entry.includes(`feature: '${MENTIONS_FEATURE}'`), entry)
  assert.match(read('../../router/index.ts'), new RegExp(`path: '${MENTIONS_PATH}', name: 'github-mentions'`))
  assert.ok(
    read('../../../src-tauri/src/github_mentions/mod.rs').includes(`MENTIONS_FEATURE: &str = "${MENTIONS_FEATURE}"`),
    'the Rust switch id differs',
  )
})

test('the sidebar badge counts visible unopened mentions, with its own tooltip', () => {
  const sidebar = read('../../components/app/AppSidebar.vue')
  assert.match(sidebar, /if\s*\(\s*id === MENTIONS_PATH\s*\)\s*return\s*\{\s*count:\s*mentionBadgeCount\(\s*mentions\.rows\s*\)/)
  assert.match(sidebar, /id === MENTIONS_PATH \? 'nav\.rail\.githubMentions'/)
  assert.match(sidebar, /onMounted\(\(\) => \{[^}]*void mentions\.startSync\(\)/)
})

test('the store ignores a late older round and keeps the muted list before the first round', () => {
  const store = read('../../stores/githubMentions.ts')
  const apply = store.match(/function apply\(cached: CachedMentions\)\s*\{([\s\S]*?)\n {2}\}/)
  assert.ok(apply, 'apply not found')
  const body = apply[1]
  const order = [
    /muted\.value\s*=\s*cached\.muted/,
    /if\s*\(\s*!cached\.fetched_at\s*\)\s*return/,
    /if\s*\(\s*isStaleRound\(\s*fetchedAt\.value,\s*cached\.fetched_at\s*\)\s*\)\s*return/,
    /rows\.value\s*=\s*cached\.rows/,
  ].map(re => body.search(re))
  assert.ok(order.every(i => i >= 0), `missing step: ${order}`)
  assert.deepEqual([...order].sort((a, b) => a - b), order, 'steps out of order')
})

test('the screen lists only visible rows and asks for a round when none was served', () => {
  const view = read('../../views/GithubMentionsView.vue')
  assert.match(view, /const rows = computed\(\(\) => visibleMentions\(store\.rows\)\)/)
  assert.match(view, /<MentionRow\s+v-for="row in rows"/)
  assert.doesNotMatch(view, /in store\.rows/)
  assert.match(view, /t\('githubMentions\.checking', \{ repo: `\$\{row\.owner\}\/\$\{row\.repo\}`/, 'the toast names owner/repo')
  assert.match(view, /await store\.startSync\(\)\s*(?:\/\/[^\n]*\s*)*if\s*\(\s*!store\.fetchedAt\s*\)\s*store\.refresh\(\)/)
})

test('every Mentions message keeps the same placeholders in en and vi', () => {
  const placeholders = (s) => [...new Set([...s.matchAll(/\{(\w+)\}/g)].map(m => m[1]))].sort()
  const walk = (en, vi, path) => {
    for (const [k, v] of Object.entries(en)) {
      const at = `${path}${k}`
      if (typeof v === 'object') walk(v, vi[k] ?? {}, `${at}.`)
      else {
        assert.equal(typeof vi[k], 'string', at)
        assert.deepEqual(placeholders(vi[k]), placeholders(v), at)
      }
    }
  }
  walk(locale('en'), locale('vi'), '')
})
