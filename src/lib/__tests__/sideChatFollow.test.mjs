// The side chat log follows a streaming answer only while the reader stays at
// its bottom (useSideChatFollow, lib/followScroll): scrolling up to read, or a
// quote's source flashed in it, keeps the place; scrolling back down, sending,
// or another tab follows again.
// Loads the real composable, imports rewritten to absolute paths, with a fake
// scroll element.
// Run: node --test src/lib/__tests__/sideChatFollow.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'side-chat-follow-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const file = path.join(tmp, 'useSideChatFollow.ts')
fs.writeFileSync(file, fs.readFileSync(path.join(root, 'src/components/sessions/useSideChatFollow.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue'", `from '${u('node_modules/vue/index.mjs')}'`)
  .replace(/from '@\/lib\/(\w+)'/g, (_, m) => `from '${u(`src/lib/${m}.ts`)}'`))

// Animation frames run when the test says, after the scroll events of that frame, as in a browser.
const frames = []
globalThis.requestAnimationFrame = (f) => frames.push(f)
const frame = () => frames.splice(0).forEach((f) => f())
const { nextTick, ref } = await import(u('node_modules/vue/index.mjs'))
const { useSideChatFollow } = await import(pathToFileURL(file).href)

/** A log 300 px tall at its bottom; `grow` adds an entry's height, as the next render does. */
function setup() {
  // The browser clamps scrollTop to the scroll range.
  let top = 700
  const el = {
    scrollHeight: 1000, clientHeight: 300,
    get scrollTop() { return top },
    set scrollTop(v) { top = Math.max(0, Math.min(v, this.scrollHeight - this.clientHeight)) },
  }
  const logEl = ref(el)
  const tabKey = ref('a')
  const entries = ref(Array.from({ length: 5 }, () => ({ kind: 'text' })))
  const quoteReveal = ref(null)
  const follow = useSideChatFollow(logEl, () => tabKey.value, () => entries.value, quoteReveal)
  const scroll = (y) => { el.scrollTop = y; follow.onLogScroll() }
  const grow = async (kind = 'text') => {
    entries.value = [...entries.value, { kind }]
    el.scrollHeight += 200
    await nextTick()
    await nextTick()
  }
  return { el, tabKey, quoteReveal, scroll, grow }
}
const atBottom = (el) => el.scrollHeight - el.scrollTop - el.clientHeight <= 2

test('at the bottom, a new entry is followed', async () => {
  const s = setup()
  s.scroll(700)
  await s.grow()
  assert.ok(atBottom(s.el))
})

test('scrolled up to read, a new entry leaves the place alone; back at the bottom it follows again', async () => {
  const s = setup()
  s.scroll(700)
  s.scroll(200)
  await s.grow()
  assert.equal(s.el.scrollTop, 200)
  s.scroll(s.el.scrollHeight - s.el.clientHeight)
  await s.grow()
  assert.ok(atBottom(s.el))
})

test('a quote\'s source flashed in the log keeps its place while the answer streams', async () => {
  const s = setup()
  s.quoteReveal.value = { id: 'm1', seq: 1 }
  await nextTick()
  // The flash scrolls the source to the middle of the log.
  s.el.scrollTop = 350
  await s.grow()
  assert.equal(s.el.scrollTop, 350)
})

test('the pin\'s scroll event still due when a quote is revealed does not turn following back on', async () => {
  const s = setup()
  s.quoteReveal.value = { id: 'm1', seq: 1 }
  await nextTick()
  await nextTick()
  // The last pin's scroll event lands at the bottom in the next frame, before the flash.
  s.scroll(700)
  frame()
  // The source sits in the lower half, so the flash does not scroll.
  await s.grow()
  assert.equal(s.el.scrollTop, 700)
})

test('another tab opens at its end, even after reading higher up in the last one', async () => {
  const s = setup()
  s.scroll(700)
  s.scroll(100)
  s.tabKey.value = 'b'
  s.el.scrollHeight = 2000
  await nextTick()
  await nextTick()
  assert.ok(atBottom(s.el))
})

test('scrolled up, the reader\'s own prompt follows again, and the answer after it', async () => {
  const s = setup()
  s.scroll(700)
  s.scroll(200)
  await s.grow('user')
  assert.ok(atBottom(s.el))
  await s.grow()
  assert.ok(atBottom(s.el))
})
