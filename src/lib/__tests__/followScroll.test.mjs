// Unit tests for lib/followScroll.ts (when the live output keeps following new output).
// Run: node --test src/lib/__tests__/followScroll.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createScrollFollow, distanceToBottom, isUserScrollUp, nextStick } from '../followScroll.ts'

const PIN = 80

// A scroll box that clamps scrollTop the way a browser does.
function box(scrollHeight = 2000, clientHeight = 500) {
  const el = { scrollHeight, clientHeight, _top: scrollHeight - clientHeight }
  Object.defineProperty(el, 'scrollTop', {
    get() { return this._top },
    set(v) { this._top = Math.max(0, Math.min(v, this.scrollHeight - this.clientHeight)) },
  })
  return el
}

// Mirrors useRunLog: a scroll event settles once per frame; a chunk re-checks the
// pin and, when still following, scrolls to the bottom and marks it as the app's.
function harness(el = box()) {
  const follow = createScrollFollow(PIN)
  const s = { el, stick: true, follow }
  follow.scrollTo(el, el.scrollTop)
  s.settle = () => { s.stick = follow.next(s.stick, el) }
  s.grow = (px) => { el.scrollHeight += px }
  s.pin = () => {
    if (!s.stick) return
    s.stick = follow.next(s.stick, el)
    if (!s.stick) return
    follow.scrollTo(el, el.scrollHeight)
  }
  s.chunk = (px) => { s.grow(px); s.pin() }
  return s
}

test('metrics helpers: distance to the bottom and an upward scroll by the user', () => {
  assert.equal(distanceToBottom({ scrollTop: 1470, scrollHeight: 2000, clientHeight: 500 }), 30)
  const prev = { scrollTop: 1500, scrollHeight: 2000, clientHeight: 500 }
  assert.equal(isUserScrollUp(prev, { ...prev, scrollTop: 1470 }), true)
  assert.equal(isUserScrollUp(prev, { ...prev, scrollTop: 1499 }), false, '1 px from the bottom is still the bottom')
  assert.equal(isUserScrollUp(prev, { ...prev, scrollTop: 1500 }), false)
  assert.equal(isUserScrollUp(null, { ...prev, scrollTop: 100 }), false, 'no baseline, no direction')
})

test('scrolling up 30 px stops following, and the next chunk does not pull the reader down', () => {
  const s = harness()
  s.el.scrollTop -= 30
  s.settle()
  assert.equal(s.stick, false)
  const top = s.el.scrollTop
  s.chunk(200)
  assert.equal(s.el.scrollTop, top)
})

test('a slow scroll of 1 px per frame stops following after a few frames', () => {
  const s = harness()
  const frames = []
  for (let i = 0; i < 10; i++) {
    s.el.scrollTop -= 1
    s.settle()
    frames.push(s.stick)
  }
  assert.equal(frames.indexOf(false), 2, 'off on the third frame, once more than 2 px from the bottom')
  assert.equal(s.stick, false)
})

test('an upward scroll landing in the same frame as a chunk wins over the pin', () => {
  const s = harness()
  s.el.scrollTop -= 30 // the user's scroll, not yet settled
  s.chunk(120) // the pin's own frame runs first
  assert.equal(s.stick, false)
  assert.equal(distanceToBottom(s.el), 150)
})

test('wheel notches of any size count, whatever the webview reports per notch', () => {
  for (const notch of [3, 40, 100, 120]) { // WKWebView / WebKitGTK lines / WebView2 ~100 px
    const s = harness()
    s.el.scrollTop -= notch
    s.settle()
    assert.equal(s.stick, false, `notch ${notch}`)
  }
})

test('dragging the scrollbar or PageUp (a large jump up) stops following', () => {
  const s = harness()
  s.el.scrollTop = 400
  s.settle()
  assert.equal(s.stick, false)
})

test('the composer shrinking after a send clamps scrollTop down but keeps following', () => {
  const s = harness()
  s.el.clientHeight += 60 // the output gets taller, the browser clamps scrollTop
  s.el.scrollTop = s.el.scrollTop
  s.settle()
  assert.equal(s.stick, true)
  s.chunk(100)
  assert.equal(distanceToBottom(s.el), 0)
})

test('content growing before the pin lands keeps following', () => {
  const s = harness()
  s.grow(300)
  s.settle()
  assert.equal(s.stick, true)
  s.pin()
  assert.equal(distanceToBottom(s.el), 0)
})

test('resizing the pane or window keeps following', () => {
  const s = harness()
  s.grow(400) // narrower: text re-wraps taller
  s.settle()
  assert.equal(s.stick, true)
  s.pin()
  s.el.scrollHeight -= 600 // wider: shorter, scrollTop clamped
  s.el.scrollTop = s.el.scrollTop
  s.settle()
  assert.equal(s.stick, true)
  s.el.clientHeight -= 200 // window shorter: scrollTop unchanged, bottom moves away
  s.settle()
  assert.equal(s.stick, true)
  s.el.clientHeight += 300 // window taller
  s.el.scrollTop = s.el.scrollTop
  s.settle()
  assert.equal(s.stick, true)
})

test('the app scrolling to the bottom itself is never taken as the user', () => {
  const s = harness()
  s.el.scrollTop = 0 // e.g. another run's shorter log
  s.el.scrollHeight = 900
  s.follow.scrollTo(s.el, s.el.scrollHeight)
  s.settle()
  assert.equal(s.stick, true)
})

test('the app restoring the reading position after a resize does not resume following', () => {
  const s = harness()
  s.el.scrollTop -= 200
  s.settle()
  assert.equal(s.stick, false)
  s.el.clientHeight += 20 // pane resized; the anchor restore moves the view down
  s.follow.scrollTo(s.el, s.el.scrollTop + 150)
  assert.ok(distanceToBottom(s.el) <= PIN && distanceToBottom(s.el) > 2)
  s.settle()
  assert.equal(s.stick, false)
})

// Chromium (WebView2) scroll anchoring lowers scrollTop when a block above the
// view shrinks, which would read as a scroll up; the pinned view turns it off.
test('the live output turns off scroll anchoring while it follows', () => {
  const vue = readFileSync(new URL('../../components/sessions/RunLogPane.vue', import.meta.url), 'utf8')
  const live = vue.slice(vue.indexOf('ref="outputEl"'), vue.indexOf('@scroll="onOutputScroll"'))
  assert.match(live, /:style="\{ overflowAnchor: stickToBottom \? 'none' : undefined \}"/)
})

test('scrolling back down near the bottom follows again; stopping short does not', () => {
  const s = harness()
  s.el.scrollTop -= 300
  s.settle()
  assert.equal(s.stick, false)
  s.el.scrollTop += 100 // 200 px away
  s.settle()
  assert.equal(s.stick, false)
  s.el.scrollTop += 150 // 50 px away
  s.settle()
  assert.equal(s.stick, true)
  s.chunk(100)
  assert.equal(distanceToBottom(s.el), 0)
})

test('nextStick: at the very bottom always follows; near it only on the way down', () => {
  const at = { scrollTop: 1500, scrollHeight: 2000, clientHeight: 500 }
  const near = { ...at, scrollTop: 1450 }
  assert.equal(nextStick(false, null, at, PIN), true)
  assert.equal(nextStick(false, null, near, PIN), false)
  assert.equal(nextStick(false, { ...at, scrollTop: 1400 }, near, PIN), true)
  assert.equal(nextStick(false, at, near, PIN), false)
  assert.equal(nextStick(true, null, near, PIN), true)
})

// The two engines grow the output differently; the follow logic only sees heights.
const STREAMS = {
  // Claude: whole SDK assistant blocks (text, tool_use, tool_result) land at once.
  claude: [180, 60, 240, 40, 320, 90],
  // Codex: agent_message deltas a line at a time, then a long command_execution output.
  codex: [18, 18, 18, 18, 18, 18, 600, 18, 18],
}

for (const [engine, chunks] of Object.entries(STREAMS)) {
  test(`${engine} stream: follows, stops on a 30 px scroll up, resumes at the bottom`, () => {
    const s = harness()
    for (const px of chunks.slice(0, 3)) { s.chunk(px); s.settle() }
    assert.equal(s.stick, true)
    assert.equal(distanceToBottom(s.el), 0)
    s.el.scrollTop -= 30
    s.settle()
    assert.equal(s.stick, false)
    const top = s.el.scrollTop
    for (const px of chunks.slice(3)) s.chunk(px)
    assert.equal(s.el.scrollTop, top, 'later chunks leave the reader in place')
    s.el.scrollTop = s.el.scrollHeight
    s.settle()
    assert.equal(s.stick, true)
    s.el.clientHeight += 60 // composer shrinks after a send
    s.el.scrollTop = s.el.scrollTop
    s.settle()
    s.chunk(chunks[0])
    assert.equal(s.stick, true)
    assert.equal(distanceToBottom(s.el), 0)
  })
}
