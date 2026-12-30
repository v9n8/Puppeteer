// PR inbox cards are in-page surfaces: DESIGN_SYSTEM.md allows no shadow on them
// (a fixed `rgb(0 0 0/…)` shadow also ignores the theme), and `transition-all`
// would animate layout properties too. Hover only changes the border colour.
// Run: node --test src/lib/__tests__/prInboxCardHover.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const SRC = new URL('../../', import.meta.url).pathname
const card = readFileSync(SRC + 'components/prInbox/PrInboxCard.vue', 'utf8')

test('PrInboxCard: the card tag is interactive (border hover only), transitions colours only', () => {
  const tag = card.match(/<Card\b[^>]*>/)?.[0]
  assert.ok(tag, 'expected the <Card> tag to be found')
  const cls = (tag.match(/\sclass="([^"]*)"/)?.[1] ?? '').split(/\s+/)
  assert.ok(!cls.some((c) => c.startsWith('hover:shadow')), tag)
  assert.ok(!cls.includes('transition-all'), tag)
  assert.ok(cls.includes('transition-colors'), tag)
  // The border hover comes from the primitive's `interactive` prop (DS §8: no restyle at the call site).
  assert.match(tag, /\sinteractive[\s>]/)
  assert.ok(!cls.includes('hover:border-primary/40'), tag)
})
