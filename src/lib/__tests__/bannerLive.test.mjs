// A destructive Banner that appears after an action (Save, Import, Materialize, run a script, open a
// diff) must be announced: Banner only sets role="alert" when `live` is passed, and its default stays
// false so page-load banners are not read again on every visit (WCAG 4.1.3). Source checks on the
// templates; the pinned lines below name the exact conditions.
// Run: node --test src/lib/__tests__/bannerLive.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const FILES = [
  'views/SchedulesView.vue',
  'components/schedules/ScheduleDrawer.vue',
  'components/library/LibraryMaterializeDialog.vue',
  'components/import/ConfigImportDialog.vue',
  'components/processes/WorktreeScriptLogModal.vue',
  'components/conductor/WorkerDiffDialog.vue',
]
// Page-load error with a Retry button, shown on entering the page: announcing it would repeat on
// every visit, so it stays silent. Matched by a substring of its opening tag.
const EXCEPTIONS = { 'views/SchedulesView.vue': ['v-if="error"', 'v-if="projects.error !== null"'] }

// Comments removed, so a commented-out attribute cannot satisfy a check.
const read = (file) =>
  readFileSync(new URL(`../../${file}`, import.meta.url), 'utf8')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')

// The opening tag that starts at `from`; a `>` inside a quoted value does not end it.
function openTag(text, from) {
  let quoted = false
  for (let i = from; i < text.length; i++) {
    if (text[i] === '"') quoted = !quoted
    else if (text[i] === '>' && !quoted) return text.slice(from, i + 1)
  }
  return ''
}

function destructiveBanners(text) {
  const tags = []
  for (const m of text.matchAll(/<Banner(?=[\s>])/g)) {
    const tag = openTag(text, m.index)
    if (tag.includes('tone="destructive"')) tags.push(tag)
  }
  return tags
}
const isLive = (tag) => /\slive(?=[\s>/])/.test(tag)
const isException = (file, tag) => (EXCEPTIONS[file] ?? []).some((s) => tag.includes(s))

test('AC-001 every action-error destructive banner is live', () => {
  const missing = []
  for (const file of FILES) {
    const tags = destructiveBanners(read(file))
    assert.ok(tags.length > 0, `${file} has no destructive Banner (renamed? update FILES)`)
    for (const tag of tags) {
      if (!isException(file, tag) && !isLive(tag)) missing.push(`${file}: ${tag}`)
    }
  }
  assert.deepEqual(missing, [], 'destructive Banner without live')
})

test('AC-002 the page-load error banners stay silent', () => {
  const tags = destructiveBanners(read('views/SchedulesView.vue')).filter((t) =>
    isException('views/SchedulesView.vue', t),
  )
  assert.equal(tags.length, 2, 'the list and the projects')
  for (const tag of tags) assert.ok(!isLive(tag), tag)
})

// The page-load banner reads `error`; a failed toggle / delete written there would show silently,
// so those actions report through the toast like Run now.
function bodyOf(text, name) {
  const start = text.indexOf(`async function ${name}(`)
  assert.ok(start >= 0, `${name} not found`)
  return text.slice(start, text.indexOf('\n}\n', start))
}

test('AC-005 toggle and remove report failures with toastError, not the page-load error ref', () => {
  const files = {
    toggle: 'components/schedules/useScheduleActions.ts',
    runNow: 'components/schedules/useScheduleActions.ts',
    remove: 'components/schedules/ScheduleDrawer.vue',
  }
  for (const [name, file] of Object.entries(files)) {
    const body = bodyOf(read(file), name)
    assert.match(body, /catch \(e\) \{\s*toastError\(e\)/, `${name} catch`)
    assert.ok(!/\berror\.value\s*=/.test(body), `${name} writes error.value`)
  }
})
