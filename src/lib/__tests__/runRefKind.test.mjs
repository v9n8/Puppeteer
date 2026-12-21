// Unit tests for lib/runRefKind.ts (the glyph before a History row's title).
// Run: node --test src/lib/__tests__/runRefKind.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { runRefKind } from '../runRefKind.ts'

test('a session gets a glyph only when it was mirrored in from outside the app', () => {
  assert.equal(runRefKind({ run_type: 'session', mirrored: true }), 'mirrored')
  assert.equal(runRefKind({ run_type: 'session', mirrored: false }), null)
  assert.equal(runRefKind({ run_type: 'session' }), null)
})

test('issue and PR runs keep their glyph, never the mirrored one', () => {
  assert.equal(runRefKind({ run_type: 'analyze_issue' }), 'issue')
  assert.equal(runRefKind({ run_type: 'review_pr' }), 'pr')
  assert.equal(runRefKind({ run_type: 'analyze_issue', mirrored: true }), 'issue')
  assert.equal(runRefKind({ run_type: 'review_pr', mirrored: true }), 'pr')
})

// lucide adds aria-hidden only when no title/aria-* key is passed (even an undefined one),
// and WKWebView shows no tooltip from a title attribute on an <svg>: the shared Issue/PR
// glyph gets no a11y props; the mirrored glyph is labelled by a wrapping span.
test('the rail labels only the mirrored glyph, on a wrapping span', async () => {
  const { readFileSync } = await import('node:fs')
  const rail = readFileSync(new URL('../../components/sessions/RunSessionRail.vue', import.meta.url), 'utf8')
  const glyphs = [...rail.matchAll(/<component\s+:is="runRefIcon\(run\)"[^>]*\/>/g)].map((m) => m[0])
  assert.ok(glyphs.length > 0)
  for (const g of glyphs) assert.doesNotMatch(g, /title|aria-/)
  assert.match(rail, /<span\s+v-if="runRefTitle\(run\)"[^>]*role="img"[^>]*:title="runRefTitle\(run\)"[^>]*:aria-label="runRefTitle\(run\)"/)
})
