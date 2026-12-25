import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (name) => readFileSync(new URL(`../../components/trash/${name}`, import.meta.url), 'utf8')

test('Trash group card: project-name button and worker badge are >= 28px tall', () => {
  const src = read('TrashGroupCard.vue')
  const name = src.match(/<button[^>]*?class="[^"]*truncate text-md font-semibold[^"]*"/s)?.[0]
  assert.match(name, /min-h-7/)
  const workers = src.match(/<button[^>]*?:title="t\('trash\.workersTitle'\)"/s)?.[0]
  assert.match(workers, /min-h-7/)
})

test('Trash toolbar: one search box by name, no mode switch and no Search button', () => {
  const src = read('TrashToolbar.vue')
  assert.doesNotMatch(src, /SegmentedControl/)
  assert.doesNotMatch(src, /trash\.search\.(submit|searching|mode|by|placeholderContent)|trash\.content\./)
  assert.match(src, /:placeholder="placeholder"/)
  const view = readFileSync(new URL('../../views/TrashView.vue', import.meta.url), 'utf8')
  assert.match(view, /:placeholder="isSessions \? t\('trash\.search\.placeholder'\) : t\('trash\.search\.placeholderItems'\)"/)
  assert.match(src, /@keydown\.enter="enterUnlessIme\(\$event, \(\) => emit\('submit'\)\)"/)
})

test('Trash screen: no content search left (no trash-scope session search, no snippets)', () => {
  const view = readFileSync(new URL('../../views/TrashView.vue', import.meta.url), 'utf8')
  assert.doesNotMatch(view, /scope: 'trash'|CMD_SEARCH_SESSIONS|trashSearchMode|contentFilter/)
  assert.match(view, /filterTrash\(groups\.value, appliedQuery\.value, runLabel\)/)
  const card = read('TrashGroupCard.vue')
  assert.doesNotMatch(card, /TrashSnippets|contentHits|contentQuery/)
})

test('Trash tabs: a tablist with roving tabindex and arrow keys', () => {
  const src = read('TrashKindTabs.vue')
  assert.match(src, /role="tablist"/)
  assert.match(src, /role="tab"/)
  assert.match(src, /:aria-selected="selected === tab"/)
  assert.match(src, /:tabindex="selected === tab \? 0 : -1"/)
  assert.match(src, /'ArrowRight'/)
  assert.match(src, /'ArrowLeft'/)
  assert.match(src, /overflow-x-auto/)
})

test('Trash tabs: only the selected tab points to the panel, the one that exists', () => {
  const src = read('TrashKindTabs.vue')
  assert.match(src, /:aria-controls="selected === tab \? `trash-panel-\$\{tab\}` : undefined"/)
  const view = readFileSync(new URL('../../views/TrashView.vue', import.meta.url), 'utf8')
  assert.match(view, /:id="`trash-panel-\$\{tab\}`" role="tabpanel"/)
})

test('Trash tabs: the remembered tab is scrolled into view on mount, not only on click', () => {
  const src = read('TrashKindTabs.vue')
  assert.match(src, /onMounted\(\(\) => reveal\(selected\.value\)\)/)
  assert.match(src, /function reveal\([^)]*\) \{[^}]*scrollIntoView/s)
})
