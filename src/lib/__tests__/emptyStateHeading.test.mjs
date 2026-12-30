// An EmptyState that is a page's main content keeps its title in the heading
// list: the vault gate steps (setup, unlock, recovery key) used to be <h2>s
// before they moved to EmptyState, whose title is a <p> by default.
// Run: node --test src/lib/__tests__/emptyStateHeading.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

test('EmptyState renders its title as the titleAs element, a <p> by default', () => {
  const src = read('components/ui/EmptyState.vue')
  assert.match(src, /titleAs\?: 'p' \| 'h2';/)
  assert.match(src, /titleAs: 'p'/)
  assert.match(src, /<component :is="titleAs" v-if="title" class="text-sm font-semibold text-foreground">/)
})

test('every vault gate step titles itself with an h2', () => {
  const gate = read('components/secretNotes/VaultGate.vue')
  const tags = [...gate.matchAll(/<EmptyState\b[^>]*>/g)].map((m) => m[0])
  assert.equal(tags.length, 3)
  for (const tag of tags) assert.match(tag, /\btitle-as="h2"/, tag)
})
