// Unit tests for lib/selectionSurface.ts (the shared selection toolbar's rules).
// Run: node --test src/lib/__tests__/selectionSurface.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  ACTION_FEATURES,
  SELECTION_ACTIONS,
  askSideFailedToast,
  askSideQuoteTarget,
  canAskSideOn,
  canTranslate,
  copyMdText,
  isSelectionExcludedWindow,
  pickSurface,
  pointToolbarPosition,
  quoteTargetFor,
  scrollMovesSurface,
  selectionActions,
  toolbarPosition,
  transcriptMarkdownSources,
} from '../selectionSurface.ts'
import { SCREEN_SELECTION } from '../selectionScreens.ts'

const prop = (id, effective) => ({
  id,
  stored: null,
  effective,
  locked: false,
  default: effective,
  degraded: [],
  reason_key: null,
})

/** A tree with the given props on (every other selection prop off). */
function treeWith(on, { textToolsOn = true } = {}) {
  const p = (id) => prop(id, textToolsOn || !id.startsWith('text_tools.') ? on.includes(id) : false)
  return [
    {
      module: 'text_tools',
      enabled: textToolsOn,
      locked: false,
      props: [
        'text_tools.selection.quote',
        'text_tools.selection.translate',
        'text_tools.selection.copy_md',
        'text_tools.selection.save_note',
      ].map(p),
    },
    {
      module: 'productivity',
      enabled: true,
      locked: false,
      props: ['productivity.notes'].map(p),
    },
  ]
}

const ALL_ON = treeWith([
  'text_tools.selection.quote',
  'text_tools.selection.translate',
  'text_tools.selection.copy_md',
  'text_tools.selection.save_note',
  'productivity.notes',
])
const ALLOW_ALL = { quote: true, translate: true, copyMd: true, saveNote: true }
const CTX = { excludedWindow: false, hasQuoteTarget: true, canAskSide: false }

// ── Buttons ─────────────────────────────────────────────────────────────────

test('every action maps to its registry prop', () => {
  assert.deepEqual(Object.keys(ACTION_FEATURES).sort(), [...SELECTION_ACTIONS].sort())
  for (const ids of Object.values(ACTION_FEATURES)) {
    assert.ok(ids[0].startsWith('text_tools.selection.'))
  }
  // "Ask on the side" quotes the selection into a chat: it follows Quote's switch.
  assert.deepEqual(ACTION_FEATURES.askSide, ['text_tools.selection.quote'])
})

test('all on and allowed: every button, in bar order', () => {
  assert.deepEqual(selectionActions(ALL_ON, ALLOW_ALL, CTX), [
    'quote',
    'translate',
    'copyMd',
    'saveNote',
  ])
})

test('only what the surface allows', () => {
  // RunView: translate + copy MD + note; FileViewer and the reading
  // screens (SCREEN_SELECTION): translate + copy MD.
  assert.deepEqual(
    selectionActions(ALL_ON, { translate: true, copyMd: true, saveNote: true }, CTX),
    ['translate', 'copyMd', 'saveNote'],
  )
  assert.deepEqual(selectionActions(ALL_ON, { translate: true, copyMd: true }, CTX), ['translate', 'copyMd'])
  assert.deepEqual(selectionActions(ALL_ON, { copyMd: true }, CTX), ['copyMd'])
  assert.deepEqual(selectionActions(ALL_ON, { translate: true }, CTX), ['translate'])
  assert.deepEqual(selectionActions(ALL_ON, { translate: false }, CTX), [])
  assert.deepEqual(selectionActions(ALL_ON, {}, CTX), [])
})

test('selection.copy_md off: no Copy MD button', () => {
  const tree = treeWith(['text_tools.selection.translate'])
  assert.deepEqual(selectionActions(tree, { translate: true, copyMd: true }, CTX), ['translate'])
})

test('selection.translate off: no Translate button', () => {
  const tree = treeWith([
    'text_tools.selection.save_note',
    'productivity.notes',
  ])
  assert.deepEqual(selectionActions(tree, ALLOW_ALL, CTX), ['saveNote'])
})

test('save_note on but productivity.notes off: no Note button', () => {
  const tree = treeWith([
    'text_tools.selection.translate',
    'text_tools.selection.save_note',
  ])
  assert.deepEqual(selectionActions(tree, ALLOW_ALL, CTX), ['translate'])
})

test('text_tools module off: no button at all', () => {
  const tree = treeWith(['productivity.notes'], { textToolsOn: false })
  assert.deepEqual(selectionActions(tree, ALLOW_ALL, CTX), [])
})

test('a tree not loaded yet (empty) shows nothing', () => {
  assert.deepEqual(selectionActions([], ALLOW_ALL, CTX), [])
})

// ── Ask on the side (SE-14) ─────────────────────────────────────────────────

test('Ask on the side: right after Quote when the side chat can take the selection', () => {
  assert.deepEqual(selectionActions(ALL_ON, ALLOW_ALL, { ...CTX, canAskSide: true }), [
    'quote',
    'askSide',
    'translate',
    'copyMd',
    'saveNote',
  ])
})

test('Ask on the side: hidden without the side chat, whatever the surface allows', () => {
  assert.ok(!selectionActions(ALL_ON, ALLOW_ALL, CTX).includes('askSide'))
  for (const screen of Object.keys(SCREEN_SELECTION)) {
    assert.ok(!selectionActions(ALL_ON, SCREEN_SELECTION[screen], CTX).includes('askSide'), screen)
  }
})

test('Ask on the side: offered by the side chat, not by the surface allow', () => {
  assert.deepEqual(selectionActions(ALL_ON, {}, { ...CTX, canAskSide: true }), ['askSide'])
})

test('Ask on the side: follows the Quote switch and the Text tools module', () => {
  const quoteOff = treeWith(['text_tools.selection.translate', 'text_tools.selection.copy_md'])
  assert.deepEqual(selectionActions(quoteOff, ALLOW_ALL, { ...CTX, canAskSide: true }), ['translate', 'copyMd'])
  // Module off, or a tree not loaded yet: no bar at all (a right-click keeps the system menu).
  const moduleOff = treeWith(['productivity.notes'], { textToolsOn: false })
  assert.deepEqual(selectionActions(moduleOff, ALLOW_ALL, { ...CTX, canAskSide: true }), [])
  assert.deepEqual(selectionActions([], ALLOW_ALL, { ...CTX, canAskSide: true }), [])
})

test('Ask on the side: never in an excluded window (the vault)', () => {
  assert.deepEqual(selectionActions(ALL_ON, ALLOW_ALL, { ...CTX, canAskSide: true, excludedWindow: true }), [])
})

test('Ask on the side: Translate warming does not depend on it', () => {
  assert.equal(canTranslate(ALL_ON, ALLOW_ALL, false), true)
  assert.equal(canTranslate(ALL_ON, { quote: true }, false), false)
})

test('canAskSideOn: only the log of the session the side chat belongs to, while it is usable', () => {
  const mainLog = { allow: ALLOW_ALL }
  const sidePanel = { allow: { quote: true, translate: true, copyMd: true } }
  const fullscreen = { allow: ALLOW_ALL }
  const owner = (available) => ({ surface: mainLog, available: () => available })
  assert.equal(canAskSideOn(owner(true), mainLog), true)
  // The side chat panel's own log and the message fullscreen view are surfaces of their own.
  assert.equal(canAskSideOn(owner(true), sidePanel), false)
  assert.equal(canAskSideOn(owner(true), fullscreen), false)
  // A session not started, or one the side chat cannot fork.
  assert.equal(canAskSideOn(owner(false), mainLog), false)
  // No side chat in this window: a session pop-out, another pop-out, the vault, the phone.
  assert.equal(canAskSideOn(null, mainLog), false)
})

test('askSideFailedToast: only a failure nobody reported gets the bar\'s toast', () => {
  assert.equal(askSideFailedToast('failed'), true)
  // The side chat already said why (its list failed), a tab was made, or another session came on screen.
  for (const result of ['reported', 'made', 'skipped']) assert.equal(askSideFailedToast(result), false, result)
})

test('askSideQuoteTarget: nothing is asked until the Quote popover saves; then the note goes along', async () => {
  const calls = []
  const owner = { ask: async (...args) => (calls.push(args), 'made') }
  let failed = 0
  const target = askSideQuoteTarget(owner, 'New side chat', () => failed++)
  assert.equal(target.label, 'New side chat')
  assert.deepEqual(calls, [])
  const anchor = { kind: 'log', turn: 2 }
  target.append('picked text', anchor, 'why is this?')
  await new Promise((r) => setTimeout(r, 0))
  assert.deepEqual(calls, [['picked text', anchor, 'why is this?']])
  assert.equal(failed, 0)
  target.append('no anchor', undefined, 'n')
  await new Promise((r) => setTimeout(r, 0))
  assert.deepEqual(calls[1], ['no anchor', null, 'n'])
})

test('askSideQuoteTarget: only a failure nobody reported calls onFailed', async () => {
  for (const [result, expected] of [['failed', 1], ['reported', 0], ['made', 0], ['skipped', 0]]) {
    let failed = 0
    askSideQuoteTarget({ ask: async () => result }, 'x', () => failed++).append('t', null, 'n')
    await new Promise((r) => setTimeout(r, 0))
    assert.equal(failed, expected, result)
  }
})

test('askSideQuoteTarget: an ask that throws calls onFailed once', async () => {
  const warn = console.warn
  console.warn = () => {}
  try {
    let failed = 0
    askSideQuoteTarget({ ask: async () => { throw new Error('x') } }, 'x', () => failed++).append('t', null, 'n')
    await new Promise((r) => setTimeout(r, 0))
    assert.equal(failed, 1)
  } finally {
    console.warn = warn
  }
})

test('Quote needs a target', () => {
  assert.deepEqual(
    selectionActions(ALL_ON, { quote: true, translate: true }, { ...CTX, hasQuoteTarget: false }),
    ['translate'],
  )
})

// ── The side chat's two Quote buttons ───────────────────────────────────────

const SIDE_ALLOW = { quote: true, quoteMain: true, translate: true, copyMd: true }
const SIDE_CTX = { ...CTX, hasQuoteMainTarget: true }

test('side chat: Quote, then Quote to main session, then the rest', () => {
  assert.deepEqual(selectionActions(ALL_ON, SIDE_ALLOW, SIDE_CTX), ['quote', 'quoteMain', 'translate', 'copyMd'])
  assert.deepEqual(SELECTION_ACTIONS.slice(0, 2), ['quote', 'quoteMain'])
  assert.deepEqual(ACTION_FEATURES.quoteMain, ['text_tools.selection.quote'])
})

test('side chat: the Quote switch off hides both Quote buttons', () => {
  const quoteOff = treeWith(['text_tools.selection.translate', 'text_tools.selection.copy_md'])
  assert.deepEqual(selectionActions(quoteOff, SIDE_ALLOW, SIDE_CTX), ['translate', 'copyMd'])
})

test('Quote to main session needs the surface to allow it and a main target', () => {
  assert.ok(!selectionActions(ALL_ON, SIDE_ALLOW, { ...SIDE_CTX, hasQuoteMainTarget: false }).includes('quoteMain'))
  assert.ok(!selectionActions(ALL_ON, { ...SIDE_ALLOW, quoteMain: undefined }, SIDE_CTX).includes('quoteMain'))
  // Quote keeps its own target rule.
  assert.deepEqual(selectionActions(ALL_ON, SIDE_ALLOW, { ...SIDE_CTX, hasQuoteTarget: false }), [
    'quoteMain',
    'translate',
    'copyMd',
  ])
})

test('Quote to main session never shows on the other surfaces', () => {
  assert.ok(!selectionActions(ALL_ON, ALLOW_ALL, SIDE_CTX).includes('quoteMain'))
  for (const screen of Object.keys(SCREEN_SELECTION)) {
    assert.ok(!selectionActions(ALL_ON, SCREEN_SELECTION[screen], SIDE_CTX).includes('quoteMain'), screen)
  }
})

test('quoteTargetFor: the target of the given Quote button, only while the surface allows it', () => {
  const here = { label: 'Side chat' }
  const main = { label: 'main session' }
  const surface = { allow: SIDE_ALLOW, quoteTarget: () => here, quoteMainTarget: () => main }
  assert.equal(quoteTargetFor(surface, 'quote'), here)
  assert.equal(quoteTargetFor(surface, 'quoteMain'), main)
  assert.equal(quoteTargetFor({ ...surface, allow: { quote: true } }, 'quoteMain'), null)
  assert.equal(quoteTargetFor({ allow: SIDE_ALLOW, quoteTarget: () => here }, 'quoteMain'), null)
  assert.equal(quoteTargetFor({ ...surface, quoteTarget: () => null }, 'quote'), null)
  assert.equal(quoteTargetFor(null, 'quote'), null)
})

test('an excluded window is always empty, whatever the tree and surface', () => {
  assert.deepEqual(selectionActions(ALL_ON, ALLOW_ALL, { ...CTX, excludedWindow: true }), [])
})

// ── Reading screens ─────────────────────────────────────────────────────────

const SCREENS = ['skill', 'rule', 'libraryItem', 'item', 'slackThread', 'prInbox']

test('every reading screen is configured', () => {
  assert.deepEqual(Object.keys(SCREEN_SELECTION).sort(), [...SCREENS].sort())
})

for (const screen of SCREENS) {
  test(`${screen}: Translate and Copy MD, nothing else`, () => {
    assert.deepEqual(selectionActions(ALL_ON, SCREEN_SELECTION[screen], CTX), ['translate', 'copyMd'])
  })

  test(`${screen}: no Quote, with or without a target`, () => {
    for (const hasQuoteTarget of [true, false]) {
      assert.ok(!selectionActions(ALL_ON, SCREEN_SELECTION[screen], { ...CTX, hasQuoteTarget }).includes('quote'))
    }
  })

  test(`${screen}: follows the feature tree and the window kind`, () => {
    const translateOnly = treeWith(['text_tools.selection.translate'])
    assert.deepEqual(selectionActions(translateOnly, SCREEN_SELECTION[screen], CTX), ['translate'])
    const copyOnly = treeWith(['text_tools.selection.copy_md'])
    assert.deepEqual(selectionActions(copyOnly, SCREEN_SELECTION[screen], CTX), ['copyMd'])
    assert.deepEqual(selectionActions(ALL_ON, SCREEN_SELECTION[screen], { ...CTX, excludedWindow: true }), [])
  })
}

// ── Window kind ─────────────────────────────────────────────────────────────

test('the Secret vault window is excluded, by query flag or label', () => {
  assert.equal(isSelectionExcludedWindow('?secretNotesWindow=1', null), true)
  assert.equal(isSelectionExcludedWindow('?secretNotesWindow=1&projectId=p', 'whatever'), true)
  assert.equal(isSelectionExcludedWindow('', 'secret-notes'), true)
})

test('the one Notes window (label secret-notes) never gets the bar, whatever its scope', () => {
  for (const scope of ['', '&scope=all', '&scope=secret', '&scope=regular']) {
    assert.equal(isSelectionExcludedWindow(`?secretNotesWindow=1${scope}`, 'secret-notes'), true, scope)
    assert.equal(isSelectionExcludedWindow(`?secretNotesWindow=1${scope}`, null), true, scope)
  }
  assert.equal(isSelectionExcludedWindow('', 'secret-notes'), true)
})

test('other windows are not excluded', () => {
  assert.equal(isSelectionExcludedWindow('', 'main'), false)
  assert.equal(isSelectionExcludedWindow('?fileWindow=1', 'file-viewer'), false)
  assert.equal(isSelectionExcludedWindow('?sessionWindow=1&runId=r', null), false)
  assert.equal(isSelectionExcludedWindow('?secretNotesWindow=0', 'secret-notes-x'), false)
})

// ── Owning surface ──────────────────────────────────────────────────────────

/** A fake DOM node: `contains` walks up the parent chain (self included). */
function node(name, parent = null) {
  const n = {
    name,
    parent,
    contains(other) {
      for (let x = other; x; x = x.parent) if (x === n) return true
      return false
    },
  }
  return n
}

const body = node('body')
const output = node('output', body)
const outputText = node('outputText', output)
const history = node('history', body)
const historyText = node('historyText', history)
const sidebarText = node('sidebarText', body)
const modal = node('modal', output)
const modalText = node('modalText', modal)

const runView = { name: 'run', els: [output, history] }
const nested = { name: 'modal', els: [modal] }
const els = (s) => s.els

test('the surface holding the anchor or the focus owns the selection', () => {
  assert.equal(pickSurface([runView], els, outputText, outputText), runView)
  assert.equal(pickSurface([runView], els, historyText, null), runView)
  // Dragged in from outside: the focus end still lands in the surface.
  assert.equal(pickSurface([runView], els, sidebarText, outputText), runView)
})

test('a selection outside every surface has no owner', () => {
  assert.equal(pickSurface([runView], els, sidebarText, sidebarText), null)
  assert.equal(pickSurface([runView], els, null, null), null)
  assert.equal(pickSurface([], els, outputText, outputText), null)
})

test('an unmounted element (null) never matches', () => {
  const half = { name: 'half', els: [null, history] }
  assert.equal(pickSurface([half], els, outputText, outputText), null)
  assert.equal(pickSurface([half], els, historyText, historyText), half)
})

test('nested surfaces: the innermost wins, whatever the order', () => {
  assert.equal(pickSurface([runView, nested], els, modalText, modalText), nested)
  assert.equal(pickSurface([nested, runView], els, modalText, modalText), nested)
  assert.equal(pickSurface([runView, nested], els, outputText, outputText), runView)
})

// ── Copy MD ─────────────────────────────────────────────────────────────────

const TABLE = '| Name | Age |\n| --- | --- |\n| Ann | 30 |\n| Bob | 41 |'

test('Copy MD: the owning surface\'s source turns a rendered table back into markdown', () => {
  const run = {
    els: [output, history],
    markdownSource: () => transcriptMarkdownSources([
      { kind: 'user', text: 'show me a table' },
      { kind: 'text', text: TABLE },
      { kind: 'text', text: `Again, after some text:\n\n${TABLE}\n\nDone.` },
      { kind: 'result', text: '', is_error: false },
    ]),
  }
  const viewer = { els: [modal], markdownSource: () => ['# Notes\n\nSee **this**.'] }
  // What the browser copies from a rendered table: cells split by tabs.
  const owner = pickSurface([run, viewer], els, outputText, outputText)
  assert.equal(owner, run)
  assert.equal(copyMdText(owner.markdownSource(), 'Name\tAge\nAnn\t30\nBob\t41'), TABLE)
  // Mid-message, the outer pipes of the first and last row are not re-attached
  // (lib/selectionMarkdown) — still a table once pasted.
  assert.equal(
    copyMdText(owner.markdownSource().slice(2), 'Name\tAge\nAnn\t30\nBob\t41'),
    'Name | Age |\n| --- | --- |\n| Ann | 30 |\n| Bob | 41',
  )
  const inner = pickSurface([run, viewer], els, modalText, modalText)
  assert.equal(copyMdText(inner.markdownSource(), 'Notes\nSee this.'), '# Notes\n\nSee **this**.')
})

test('Copy MD: no source holding the selection copies the selected text as is', () => {
  assert.equal(copyMdText([], 'plain words'), 'plain words')
  assert.equal(copyMdText(['something else entirely'], 'plain words'), 'plain words')
  assert.equal(copyMdText([TABLE], 'x'), 'x')
})

test('transcript sources: user prompts, assistant text and a result\'s own text, in order', () => {
  assert.deepEqual(
    transcriptMarkdownSources([
      { kind: 'system', model: 'm' },
      { kind: 'user', text: 'hi' },
      { kind: 'text', text: 'first' },
      { kind: 'thinking', text: 'hmm' },
      { kind: 'tool', id: 't', name: 'Read', input: {} },
      { kind: 'text', text: '' },
      { kind: 'text', text: 'second' },
      { kind: 'result', text: 'failed **badly**', is_error: true },
      { kind: 'result', text: '', is_error: false },
    ]),
    ['hi', 'first', 'second', 'failed **badly**'],
  )
})

test('Copy MD: a selected user prompt copies the prompt, not a reply quoting it in another case', () => {
  const sources = transcriptMarkdownSources([
    { kind: 'user', text: 'What does Foo Bar return?' },
    { kind: 'text', text: '**what does foo bar return?** It returns `null`.' },
  ])
  assert.equal(copyMdText(sources, 'What does Foo Bar return?'), 'What does Foo Bar return?')
  assert.equal(copyMdText(sources, 'what does foo bar return?'), '**what does foo bar return?**')
})

// ── Scroll ──────────────────────────────────────────────────────────────────

test('scrolling the document, an ancestor or a scroller inside moves the surface', () => {
  const doc = node('document')
  assert.equal(scrollMovesSurface(doc, [output], doc), true)
  assert.equal(scrollMovesSurface(null, [output], doc), true)
  assert.equal(scrollMovesSurface(output, [output], doc), true)
  assert.equal(scrollMovesSurface(body, [output], doc), true)
  assert.equal(scrollMovesSurface(outputText, [output], doc), true)
})

test('scrolling an unrelated element leaves the bar', () => {
  const doc = node('document')
  assert.equal(scrollMovesSurface(sidebarText, [output], doc), false)
  assert.equal(scrollMovesSurface(history, [output, null], doc), false)
})

// ── Placement ───────────────────────────────────────────────────────────────

const VIEW = { width: 1000, height: 800 }
const BAR = { width: 200, height: 24 }

test('under the selection, left-aligned (6px gap)', () => {
  assert.deepEqual(toolbarPosition({ left: 100, top: 300, bottom: 320 }, BAR, VIEW), { x: 100, y: 326 })
})

test('kept inside the right and left edges', () => {
  assert.deepEqual(toolbarPosition({ left: 950, top: 300, bottom: 320 }, BAR, VIEW), { x: 792, y: 326 })
  assert.deepEqual(toolbarPosition({ left: -40, top: 300, bottom: 320 }, BAR, VIEW), { x: 8, y: 326 })
})

test('flipped above the selection when there is no room below', () => {
  assert.deepEqual(toolbarPosition({ left: 100, top: 700, bottom: 780 }, BAR, VIEW), { x: 100, y: 670 })
})

test('a selection taller than the viewport keeps the bar on screen', () => {
  assert.deepEqual(toolbarPosition({ left: 100, top: -500, bottom: 2000 }, BAR, VIEW), { x: 100, y: 8 })
})

test('an unmeasured bar (size 0) still lands under the selection', () => {
  assert.deepEqual(
    toolbarPosition({ left: 100, top: 300, bottom: 320 }, { width: 0, height: 0 }, VIEW),
    { x: 100, y: 326 },
  )
})

// ── Placement at a right-click ──────────────────────────────────────────────

test('a right-click puts the bar at the pointer', () => {
  assert.deepEqual(pointToolbarPosition({ x: 300, y: 400 }, BAR, VIEW), { x: 300, y: 400 })
})

test('near the right edge the bar opens to the left of the pointer', () => {
  assert.deepEqual(pointToolbarPosition({ x: 900, y: 400 }, BAR, VIEW), { x: 700, y: 400 })
})

test('near the bottom edge the bar opens above the pointer', () => {
  assert.deepEqual(pointToolbarPosition({ x: 300, y: 790 }, BAR, VIEW), { x: 300, y: 766 })
})

test('near the left and top edges the bar stays 8px inside', () => {
  assert.deepEqual(pointToolbarPosition({ x: 2, y: 3 }, BAR, VIEW), { x: 8, y: 8 })
})

test('in the bottom-right corner the bar flips both ways', () => {
  assert.deepEqual(pointToolbarPosition({ x: 960, y: 780 }, BAR, VIEW), { x: 760, y: 756 })
})

test('a bar wider than the space on either side is still kept inside', () => {
  assert.deepEqual(pointToolbarPosition({ x: 100, y: 400 }, { width: 950, height: 24 }, VIEW), { x: 8, y: 400 })
})

test('an unmeasured bar (size 0) still lands at the pointer', () => {
  assert.deepEqual(pointToolbarPosition({ x: 300, y: 400 }, { width: 0, height: 0 }, VIEW), { x: 300, y: 400 })
})
