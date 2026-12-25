// Count pills (tab strip, runs dock) must say what they count: a screen reader reads the label
// instead of a bare number, and hovering shows the same sentence. Source checks on the
// templates (the wiring, not the rendered tree) plus the en / vi strings.
// Run: node --test src/lib/__tests__/countPillLabels.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// Comments removed, so a commented-out line cannot satisfy a check.
const read = (path) =>
  readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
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
const tagsOf = (text, re) => [...text.matchAll(re)].map((m) => openTag(text, m.index))

test('CountPill takes an optional label: tooltip, screen-reader text, number hidden from readers', () => {
  const src = read('components/ui/CountPill.vue')
  assert.match(src, /label\?: string/)
  const root = openTag(src, src.indexOf('<span', src.indexOf('<template>')))
  assert.match(root, /:title="label"/)
  assert.match(src, /<span :aria-hidden="label \? 'true' : undefined"><slot \/><\/span>/)
  assert.match(src, /<span v-if="label" class="sr-only">\{\{ label \}\}<\/span>/)
})

test('every count pill on a workspace tab carries a label, not a bare title', () => {
  const src = read('components/WorkspaceTabs.vue')
  const pills = tagsOf(src, /<CountPill\b/g)
  assert.equal(pills.length, 2)
  for (const tag of pills) {
    assert.match(tag, /:label="/, tag)
    assert.doesNotMatch(tag, /:title="/, tag)
  }
  assert.match(src, /t\('misc\.tabs\.waiting', \{ n: stateOf\(tab\.projectId\)\.pending \}, stateOf\(tab\.projectId\)\.pending\)/)
})

test('the four dock counts carry a tooltip and screen-reader text, the number hidden from readers', () => {
  const src = read('components/ActiveRunsDock.vue')
  const counts = tagsOf(src, /<span\s+v-(?:else-)?if="(?:waitingCount|doneCount) > 0"/g)
  assert.equal(counts.length, 4)
  for (const tag of counts) assert.match(tag, /:title="(?:waitingLabel|doneLabel)"/, tag)
  assert.equal(src.match(/<span aria-hidden="true">\{\{ (?:waitingCount|doneCount) \}\}<\/span>/g)?.length, 4)
  assert.equal(src.match(/<span class="sr-only">\{\{ (?:waitingLabel|doneLabel) \}\}<\/span>/g)?.length, 4)
  assert.match(src, /t\('misc\.activeRuns\.waitingCount', \{ n: waitingCount\.value \}, waitingCount\.value\)/)
  assert.match(src, /t\('misc\.activeRuns\.doneCount', \{ n: doneCount\.value \}, doneCount\.value\)/)
})

test('the count labels exist in en and vi with a plural form', () => {
  for (const lang of ['en', 'vi']) {
    const misc = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/misc.json`, import.meta.url), 'utf8'))
    for (const value of [misc.tabs.waiting, misc.activeRuns.waitingCount, misc.activeRuns.doneCount]) {
      assert.equal(typeof value, 'string', lang)
      assert.match(value, /\{n\}.* \| .*\{n\}/, `${lang}: ${value}`)
    }
  }
})
