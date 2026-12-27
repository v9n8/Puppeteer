// Static checks that StreamLog's frames and timers stop with it, that its
// tool-open watcher scans new entries only (all of a swapped array), and that
// the Controller scrolls once per frame while text streams. The repo has no
// component-mount tests, so the sources are read.
// Run: node --test src/lib/__tests__/streamLogTimers.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
/** The source from `start` to the first `end` after it. */
function block(src, start, end) {
  const at = src.indexOf(start)
  assert.ok(at >= 0, `missing ${start}`)
  return src.slice(at, src.indexOf(end, at))
}

test('StreamLog cancels its height frame and its copy timers on unmount', () => {
  const log = read('../../components/StreamLog.vue')
  const heights = read('../../composables/useEntryHeights.ts')
  assert.match(block(heights, 'onBeforeUnmount(() => {', '\n  })'), /cancelAnimationFrame\(applyFrame\)/)
  assert.match(block(log, 'onBeforeUnmount(() => {', '\n})'), /for \(const t of copyTimers\) clearTimeout\(t\)/)
  const copy = block(log, 'async function copyCommand(', '\n}')
  assert.match(copy, /copyTimers\.add\(timer\)/)
  assert.match(copy, /copyTimers\.delete\(timer\)/)
})

test('StreamingText reveals on frames it cancels on unmount, and at once under reduced motion', () => {
  const src = read('../../components/StreamingText.vue')
  assert.match(src, /onBeforeUnmount\(\(\) => cancelAnimationFrame\(frame\)\)/)
  assert.match(src, /matchMedia\?\.\('\(prefers-reduced-motion: reduce\)'\)/)
})

test('the tool-open watcher fires on a swapped array and resumes from the entries it already saw', () => {
  const log = read('../../components/StreamLog.vue')
  // The array itself is a source: one of the same length would not change `length`.
  const watcher = block(log, 'watch(\n  [() => props.entries, () => props.entries.length],', '{ immediate: true }')
  assert.match(watcher, /expanded\.value = streamEntryMemo\.openToolCards\(toolsSeen, toolsSeenLength, list, expanded\.value\)/)
})

test('the Controller scrolls on resize once per frame, and drops that frame on unmount', () => {
  const view = read('../../controller/components/SessionView.vue')
  const observer = block(view, 'new ResizeObserver(', '\n    })')
  // Leading edge: the scroll runs in the callback (before paint); the frame only blocks repeats.
  assert.match(observer, /if \(resizeFrame\) return\s+resizeFrame = requestAnimationFrame\(\(\) => \{ resizeFrame = 0 \}\)\s+if \(shouldAutoScroll\(\)\) scrollToBottom\(\)/)
  assert.match(block(view, 'onUnmounted(() => {', '\n})'), /cancelAnimationFrame\(resizeFrame\)/)
})
