// The conversation log's "thinking" indicator follows the theme (info = running,
// like the desktop run status), never animates `filter` (a repaint every frame),
// and stays readable with reduced motion. Its CSS lives in main.css so the large
// StreamLog.vue does not grow.
// Run: node --test src/lib/__tests__/thinkingIndicatorTheme.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, statSync } from 'node:fs'

const streamLogUrl = new URL('../../components/StreamLog.vue', import.meta.url)
const streamLog = readFileSync(streamLogUrl, 'utf8')
const mainCss = readFileSync(new URL('../../assets/main.css', import.meta.url), 'utf8')

// The thinking block of main.css: from its first rule to the end of its
// reduced-motion block (the first `}` at column 0 after that media query).
function thinkingBlock() {
  const start = mainCss.search(/^(\.thinking-|@keyframes thinking-)/m)
  assert.ok(start >= 0, 'main.css has the thinking rules')
  const rest = mainCss.slice(start)
  const media = rest.search(/@media \(prefers-reduced-motion: reduce\) \{\n {2}\.thinking-/)
  assert.ok(media >= 0, 'thinking block ends with its reduced-motion query')
  const end = rest.indexOf('\n}', media)
  return rest.slice(0, end + 2)
}

test('StreamLog keeps no hard-coded indicator colours or keyframes', () => {
  assert.doesNotMatch(streamLog, /emerald/)
  assert.doesNotMatch(streamLog, /rgba?\(/)
  assert.doesNotMatch(streamLog, /@keyframes thinking/)
  const icon = streamLog.match(/class="thinking-icon[^"]*"[^>]*>\s*<Sparkles [^>]*>/)
  assert.ok(icon, 'Sparkles sits inside .thinking-icon')
  assert.match(icon[0], /\btext-info\b/)
})

test('main.css thinking block uses theme tokens and never animates filter', () => {
  const block = thinkingBlock()
  assert.doesNotMatch(block, /rgba?\(/)
  assert.doesNotMatch(block, /#[0-9a-f]{3,8}\b/i)
  assert.match(block, /var\(--info\)/)
  assert.match(block, /var\(--muted-foreground\)/)
  const keyframes = [...block.matchAll(/@keyframes (thinking-[\w-]+) \{([\s\S]*?)\n\}/g)]
  assert.deepEqual(keyframes.map((m) => m[1]).sort(), ['thinking-bounce', 'thinking-icon-pulse', 'thinking-shimmer'])
  for (const [, name, body] of keyframes) assert.doesNotMatch(body, /filter/, name)
})

test('reduced motion leaves solid muted text and no animation', () => {
  const block = thinkingBlock()
  const media = block.slice(block.indexOf('@media (prefers-reduced-motion: reduce)'))
  assert.match(media, /\.thinking-text/)
  assert.match(media, /animation: none;/)
  assert.match(media, /\.thinking-text \{\s*color: hsl\(var\(--muted-foreground\)\);/)
})

test('StreamLog.vue gets smaller', () => {
  assert.ok(statSync(streamLogUrl).size < 40912, `StreamLog.vue is ${statSync(streamLogUrl).size} B`)
})
