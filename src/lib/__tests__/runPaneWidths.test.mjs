// The run screen's resizable panes: the session list (left) and the side chat
// (right) have their own limits, and both give way so the conversation column
// keeps its minimum width. Run: node --test src/lib/__tests__/runPaneWidths.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  LIST_PANE_DEFAULT, LIST_PANE_MAX, LIST_PANE_MIN, capPaneBounds, clampPaneWidth, paneDragWidth, paneKeyWidth, parsePaneWidth,
} from '../listPaneWidth.ts'
import { CENTRE_MIN, SESSION_LIST_PANE, SIDE_CHAT_PANE, fitRunPanes, paneRoom, runPaneMax } from '../runPaneWidths.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))

test('each pane has its own default and limits', () => {
  assert.deepEqual(
    { fallback: SESSION_LIST_PANE.fallback, min: SESSION_LIST_PANE.min, max: SESSION_LIST_PANE.max },
    { fallback: 272, min: 224, max: 480 },
  )
  assert.deepEqual(
    { fallback: SIDE_CHAT_PANE.fallback, min: SIDE_CHAT_PANE.min, max: SIDE_CHAT_PANE.max },
    { fallback: 380, min: 320, max: 640 },
  )
  assert.equal(CENTRE_MIN, 480)
  assert.notEqual(SESSION_LIST_PANE.key, SIDE_CHAT_PANE.key)
})

test('the clamp uses the pane\'s limits, and the list screens\' limits when none are given', () => {
  assert.equal(clampPaneWidth(100, SESSION_LIST_PANE), 224)
  assert.equal(clampPaneWidth(900, SESSION_LIST_PANE), 480)
  assert.equal(clampPaneWidth(300.6, SESSION_LIST_PANE), 301)
  assert.equal(clampPaneWidth(100, SIDE_CHAT_PANE), 320)
  assert.equal(clampPaneWidth(900, SIDE_CHAT_PANE), 640)
  assert.equal(clampPaneWidth(500, SIDE_CHAT_PANE), 500)
  // A broken value falls back to the list default, kept inside the pane's limits.
  assert.equal(clampPaneWidth(Number.NaN), LIST_PANE_DEFAULT)
  assert.equal(clampPaneWidth(Number.NaN, SIDE_CHAT_PANE), 320)
  assert.equal(clampPaneWidth(10), LIST_PANE_MIN)
  assert.equal(clampPaneWidth(9999), LIST_PANE_MAX)
})

test('a stored width is read inside the pane\'s limits, or the pane\'s default', () => {
  assert.equal(parsePaneWidth(null, SESSION_LIST_PANE.fallback, SESSION_LIST_PANE), 272)
  assert.equal(parsePaneWidth('junk', SIDE_CHAT_PANE.fallback, SIDE_CHAT_PANE), 380)
  assert.equal(parsePaneWidth('  ', SIDE_CHAT_PANE.fallback, SIDE_CHAT_PANE), 380)
  assert.equal(parsePaneWidth('700', SIDE_CHAT_PANE.fallback, SIDE_CHAT_PANE), 640)
  assert.equal(parsePaneWidth('200', SESSION_LIST_PANE.fallback, SESSION_LIST_PANE), 224)
  assert.equal(parsePaneWidth('350', SESSION_LIST_PANE.fallback, SESSION_LIST_PANE), 350)
})

test('the room cap lowers a pane\'s maximum but never below its minimum', () => {
  assert.deepEqual(capPaneBounds(SIDE_CHAT_PANE, Infinity), { min: 320, max: 640 })
  assert.deepEqual(capPaneBounds(SIDE_CHAT_PANE, 500), { min: 320, max: 500 })
  assert.deepEqual(capPaneBounds(SIDE_CHAT_PANE, 100), { min: 320, max: 320 })
})

test('arrow keys step the handle\'s way; Home and End go to the limits', () => {
  const b = { min: 224, max: 480 }
  // Right-edge handle: → widens.
  assert.equal(paneKeyWidth('ArrowRight', 300, b, 'right'), 316)
  assert.equal(paneKeyWidth('ArrowLeft', 300, b, 'right'), 284)
  // Left-edge handle: ← moves the edge left, so the pane widens.
  assert.equal(paneKeyWidth('ArrowLeft', 300, b, 'left'), 316)
  assert.equal(paneKeyWidth('ArrowRight', 300, b, 'left'), 284)
  assert.equal(paneKeyWidth('Home', 300, b, 'left'), 224)
  assert.equal(paneKeyWidth('End', 300, b, 'right'), 480)
  assert.equal(paneKeyWidth('Enter', 300, b, 'right'), null)
})

test('dragging a right-edge handle right widens its pane; a left-edge handle widens it dragging left', () => {
  assert.equal(paneDragWidth(300, 40, 'right'), 340)
  assert.equal(paneDragWidth(300, -40, 'right'), 260)
  assert.equal(paneDragWidth(380, -40, 'left'), 420)
  assert.equal(paneDragWidth(380, 40, 'left'), 340)
})

test('the handle takes its keys, drag and announced range from the pane\'s own limits', () => {
  const resizer = read('../../components/listDetail/ListPaneResizer.vue')
  assert.match(resizer, /:aria-valuemin="min"/)
  assert.match(resizer, /:aria-valuemax="max"/)
  assert.equal(resizer.match(/paneDragWidth\(startWidth, e\.clientX - startX, props\.edge\)/g)?.length, 2)
  assert.match(resizer, /paneKeyWidth\(e\.key, props\.width, \{ min: props\.min, max: props\.max \}, props\.edge\)/)
})

test('a drag may widen a pane up to the room left beside the other pane as shown', () => {
  assert.equal(runPaneMax(SESSION_LIST_PANE, 1200, 0, 380), 340)
  // The agents panel takes its width out of the room.
  assert.equal(runPaneMax(SESSION_LIST_PANE, 1200, 100, 380), 240)
  assert.equal(runPaneMax(SIDE_CHAT_PANE, 1400, 0, 272), 640)
  assert.equal(runPaneMax(SIDE_CHAT_PANE, 1200, 0, 224), 496)
  // A hidden other pane leaves its room; the pane's own limits still hold.
  assert.equal(runPaneMax(SESSION_LIST_PANE, 1200, 0, null), 480)
  assert.equal(runPaneMax(SESSION_LIST_PANE, 900, 0, 380), 224)
  assert.equal(runPaneMax(SIDE_CHAT_PANE, 0, 0, 480), 640)
})

test('the run screen fits and caps the panes from the measured row, the agents panel and the shown widths', () => {
  const panes = read('../../components/sessions/useRunPanes.ts')
  assert.match(panes, /fitRunPanes\(\{\s*rowPx: rowPx\.value,\s*fixedPx: fixedPx\.value,/)
  // The cap reads the other pane's shown (fitted) width, never its stored one.
  assert.match(panes, /runPaneMax\(SESSION_LIST_PANE, rowPx\.value, fixedPx\.value, fitted\.value\.chat\)/)
  assert.match(panes, /runPaneMax\(SIDE_CHAT_PANE, rowPx\.value, fixedPx\.value, fitted\.value\.list\)/)
  assert.match(panes, /cap: \(\) => listMax\.value/)
  assert.match(panes, /cap: \(\) => chatMax\.value/)
  assert.match(panes, /useElementSize\(opts\.workerEl, undefined, \{ box: 'border-box' \}\)/)
})

test('a pane may take the row minus the fixed parts, the other pane and the conversation minimum', () => {
  assert.equal(paneRoom(1400, 0, 380), 540)
  assert.equal(paneRoom(1400, 320, 380), 220)
  // Not measured yet: no limit, so the first paint shows the stored widths.
  assert.equal(paneRoom(0, 0, 380), Infinity)
})

test('panes that fit keep their preferred widths', () => {
  assert.deepEqual(fitRunPanes({ rowPx: 1600, fixedPx: 0, list: 272, chat: 380 }), { list: 272, chat: 380 })
  assert.deepEqual(fitRunPanes({ rowPx: 0, fixedPx: 0, list: 480, chat: 640 }), { list: 480, chat: 640 })
})

test('a narrow row shrinks the session list first, then the side chat', () => {
  assert.deepEqual(fitRunPanes({ rowPx: 1100, fixedPx: 0, list: 400, chat: 380 }), { list: 240, chat: 380 })
  assert.deepEqual(fitRunPanes({ rowPx: 1100, fixedPx: 0, list: 300, chat: 500 }), { list: 224, chat: 396 })
  // The agents panel takes room too.
  assert.deepEqual(fitRunPanes({ rowPx: 1400, fixedPx: 320, list: 480, chat: 380 }), { list: 224, chat: 376 })
  const fitted = fitRunPanes({ rowPx: 1100, fixedPx: 0, list: 300, chat: 500 })
  assert.equal(1100 - fitted.list - fitted.chat, CENTRE_MIN)
})

test('no pane goes below its minimum, even when both minimums do not fit', () => {
  assert.deepEqual(fitRunPanes({ rowPx: 600, fixedPx: 0, list: 400, chat: 500 }), { list: 224, chat: 320 })
})

test('a hidden pane frees its room', () => {
  assert.deepEqual(fitRunPanes({ rowPx: 900, fixedPx: 0, list: 400, chat: null }), { list: 400, chat: null })
  assert.deepEqual(fitRunPanes({ rowPx: 900, fixedPx: 0, list: 400, chat: 380 }), { list: 224, chat: 320 })
  assert.deepEqual(fitRunPanes({ rowPx: 900, fixedPx: 0, list: null, chat: 640 }), { list: null, chat: 420 })
})

test('growing the row again shows the preferred widths; the input is not changed', () => {
  const input = { rowPx: 900, fixedPx: 0, list: 400, chat: 500 }
  fitRunPanes(input)
  assert.deepEqual(input, { rowPx: 900, fixedPx: 0, list: 400, chat: 500 })
  assert.deepEqual(fitRunPanes({ ...input, rowPx: 1800 }), { list: 400, chat: 500 })
})

test('the run screen draws both handles and sizes both panes from the shared widths', () => {
  const view = read('../../views/RunView.vue')
  assert.match(view, /provideRunPanes\(\{/)
  assert.match(view, /<ListPaneResizer[^>]*:label="t\('run\.resizeSessionList'\)"/)
  const rail = read('../../components/sessions/RunSessionRail.vue')
  assert.doesNotMatch(rail, /w-\[272px\]|max-\[1099px\]:w-60/)
  assert.match(rail, /panes\.list\.width\.value/)
  const panel = read('../../components/sessions/SideChatPanel.vue')
  assert.match(panel, /<aside v-if="state\?\.visible"/)
  assert.doesNotMatch(panel, /w-\[380px\]/)
  assert.match(panel, /panes\.chat\.width\.value/)
  assert.match(panel, /<ListPaneResizer[^>]*edge="left"[^>]*:label="t\('run\.sideChat\.resize'\)"/)
  // The other list screens still use the handle's defaults.
  for (const rel of ['../../components/listDetail/ListDetailSidebar.vue', '../../views/LibraryView.vue']) {
    assert.doesNotMatch(read(rel), /<ListPaneResizer[^>]*edge=/, rel)
  }
})

test('the side chat takes room only while its panel is drawn beside the session', () => {
  // The panel draws on `state?.visible`; `shown` is also true while the side chat
  // lives in its own window, where the main window draws nothing.
  const panel = read('../../components/sessions/SideChatPanel.vue')
  assert.match(panel, /<aside v-if="state\?\.visible"/)
  const view = read('../../views/RunView.vue')
  assert.match(view, /<SideChatPanel v-if="!isSessionWindow" \/>/)
  assert.match(view, /chatShown: \(\) => !isSessionWindow && !!sideChat\.state\.value\?\.visible,/)
  assert.doesNotMatch(view, /sideChat\.shown/)
})

test('both handles have an accessible name in every locale', () => {
  for (const lang of ['en', 'vi']) {
    const run = json(`../../i18n/locales/${lang}/run.json`)
    assert.equal(typeof run.resizeSessionList, 'string', lang)
    assert.equal(typeof run.sideChat.resize, 'string', lang)
  }
})
