// Unit tests for lib/modelPicker.ts (the composer's shared model picker: labels,
// search, engine rail, permission colour, popover placement, the button's
// accessible name, focus leaving a closing popover).
// Run: node --test src/lib/__tests__/modelPicker.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  PICKER_ENGINES, filterPickerModels, modelLabels, moveFocusOut, permissionTone, pickerRail, pickerTriggerName,
  placeModelPicker,
} from '../modelPicker.ts'

// ── Labels ──

test('a Claude display name is the full label and, already unprefixed, the short one', () => {
  assert.deepEqual(modelLabels({ id: 'claude-opus-5-5', displayName: 'Opus 5.5' }), { full: 'Opus 5.5', short: 'Opus 5.5' })
  assert.deepEqual(modelLabels({ id: 'claude-opus-5-5[1m]', displayName: 'Opus 5.5 (1M)' }), { full: 'Opus 5.5 (1M)', short: 'Opus 5.5 (1M)' })
  assert.deepEqual(modelLabels({ id: 'claude-haiku-4-5', displayName: 'Haiku 4.5' }), { full: 'Haiku 4.5', short: 'Haiku 4.5' })
})

test('the short label drops a leading engine name, the full label keeps it', () => {
  assert.deepEqual(modelLabels({ id: 'claude-opus-5-5', displayName: 'Claude Opus 5.5' }), { full: 'Claude Opus 5.5', short: 'Opus 5.5' })
  assert.deepEqual(modelLabels({ id: 'gpt-5.5', displayName: 'codex GPT-5.5' }), { full: 'codex GPT-5.5', short: 'GPT-5.5' })
})

test('a name that is only the engine word stays as it is', () => {
  assert.deepEqual(modelLabels({ id: 'x', displayName: 'Claude' }), { full: 'Claude', short: 'Claude' })
})

test('a display name that reads as a sentence is not a name: both labels fall back to the ID', () => {
  const id = 'gpt-5.5'
  assert.deepEqual(modelLabels({ id, displayName: 'Latest frontier agentic coding model.' }), { full: id, short: id })
  assert.deepEqual(modelLabels({ id, displayName: 'Fast, cheap and good at many everyday coding tasks' }), { full: id, short: id })
  assert.deepEqual(modelLabels({ id, displayName: 'Best for:' }), { full: id, short: id })
  assert.deepEqual(modelLabels({ id, displayName: 'Two\nlines' }), { full: id, short: id })
  assert.deepEqual(modelLabels({ id, displayName: 'A'.repeat(33) }), { full: id, short: id })
})

test('no display name, or a blank one, gives the ID', () => {
  assert.deepEqual(modelLabels({ id: 'claude-sonnet-5-5' }), { full: 'claude-sonnet-5-5', short: 'claude-sonnet-5-5' })
  assert.deepEqual(modelLabels({ id: 'claude-sonnet-5-5', displayName: '   ' }), { full: 'claude-sonnet-5-5', short: 'claude-sonnet-5-5' })
})

test('a name is trimmed', () => {
  assert.deepEqual(modelLabels({ id: 'm', displayName: '  Opus 5.5 ' }), { full: 'Opus 5.5', short: 'Opus 5.5' })
})

test('a display name too long or of too many words gives the ID', () => {
  const id = 'gpt-6.3-astra'
  assert.deepEqual(modelLabels({ id, displayName: 'G'.repeat(33) }), { full: id, short: id })
  assert.deepEqual(modelLabels({ id, displayName: 'GPT Six Point Three Astra' }), { full: id, short: id })
})

test('a catalog description never names a row, however short', () => {
  assert.deepEqual(modelLabels({ id: 'gpt-6.2-sol', description: 'Fast and cheap' }), { full: 'gpt-6.2-sol', short: 'gpt-6.2-sol' })
  assert.deepEqual(modelLabels({ id: 'claude-opus-5-5', description: 'Opus 5.5' }), { full: 'claude-opus-5-5', short: 'claude-opus-5-5' })
})

// ── Search ──

const rows = [
  { engine: 'claude', id: 'claude-opus-5-5', displayName: 'Opus 5.5', isDefault: true },
  { engine: 'claude', id: 'claude-fable-5-1', displayName: 'Fable 5.1' },
  { engine: 'claude', id: 'claude-haiku-4-5' },
]

test('the search matches the readable name', () => {
  assert.deepEqual(filterPickerModels(rows, 'fable').map((r) => r.id), ['claude-fable-5-1'])
})

test('the search matches the ID', () => {
  assert.deepEqual(filterPickerModels(rows, 'haiku-4').map((r) => r.id), ['claude-haiku-4-5'])
  assert.deepEqual(filterPickerModels(rows, 'opus-5').map((r) => r.id), ['claude-opus-5-5'])
})

test('the search ignores case and surrounding spaces', () => {
  assert.deepEqual(filterPickerModels(rows, '  OPUS 5.5 ').map((r) => r.id), ['claude-opus-5-5'])
  assert.deepEqual(filterPickerModels(rows, 'CLAUDE-HAIKU').map((r) => r.id), ['claude-haiku-4-5'])
})

test('an empty query lists every row, in order, as a new array', () => {
  const all = filterPickerModels(rows, '  ')
  assert.deepEqual(all, rows)
  assert.notEqual(all, rows)
})

test('a query nothing matches gives an empty list', () => {
  assert.deepEqual(filterPickerModels(rows, 'gpt'), [])
})

test('the search finds a Codex model by the words of its display name, not of its description', () => {
  const terra = { engine: 'codex', id: 'gpt-6.1-terra', displayName: 'GPT-6.1 Terra' }
  assert.deepEqual(filterPickerModels([terra], '6.1 terra'), [terra])
  assert.deepEqual(filterPickerModels([terra], 'gpt-6.1-terra'), [terra])
  assert.deepEqual(filterPickerModels([{ engine: 'codex', id: 'gpt-6.1-terra', description: 'GPT-6.1 Terra' }], '6.1 terra'), [])
})

// ── Rail ──

test('the rail lists Claude before Codex', () => {
  assert.deepEqual(PICKER_ENGINES, ['claude', 'codex'])
  const tabs = pickerRail({ engines: ['codex', 'claude'], engine: 'codex', locked: false, sideChat: false })
  assert.deepEqual(tabs.map((t) => t.engine), ['claude', 'codex'])
})

test('an engine with no model is not on the rail', () => {
  const tabs = pickerRail({ engines: ['claude'], engine: 'claude', locked: false, sideChat: false })
  assert.deepEqual(tabs, [{ engine: 'claude', disabled: false, inUse: true }])
})

test('the engine in use stays on the rail even with no model left', () => {
  const tabs = pickerRail({ engines: ['claude'], engine: 'codex', locked: true, sideChat: false })
  assert.deepEqual(tabs.map((t) => t.engine), ['claude', 'codex'])
  assert.deepEqual(tabs.find((t) => t.engine === 'codex'), { engine: 'codex', disabled: false, inUse: true })
})

test('a session that already ran disables the other engine, not its own', () => {
  const tabs = pickerRail({ engines: ['claude', 'codex'], engine: 'claude', locked: true, sideChat: false })
  assert.deepEqual(tabs, [
    { engine: 'claude', disabled: false, inUse: true },
    { engine: 'codex', disabled: true, inUse: false },
  ])
})

test('an unlocked session can view both engines; only its own is in use', () => {
  const tabs = pickerRail({ engines: ['claude', 'codex'], engine: 'codex', locked: false, sideChat: false })
  assert.deepEqual(tabs, [
    { engine: 'claude', disabled: false, inUse: false },
    { engine: 'codex', disabled: false, inUse: true },
  ])
})

test('the Side chat rail shows only its own engine, locked or not', () => {
  for (const locked of [false, true]) {
    const tabs = pickerRail({ engines: ['claude', 'codex'], engine: 'codex', locked, sideChat: true })
    assert.deepEqual(tabs, [{ engine: 'codex', disabled: false, inUse: true }])
  }
})

// ── Permission colour ──

test('bypassing permissions is flagged as danger and plan mode as a warning', () => {
  assert.equal(permissionTone('bypassPermissions'), 'danger')
  assert.equal(permissionTone('plan'), 'warning')
})

test('the other modes, and an unknown one, carry no flag', () => {
  for (const mode of ['auto', 'default', 'acceptEdits', 'dontAsk', '']) assert.equal(permissionTone(mode), null)
})

// ── Placement ──

const viewport = { width: 1280, height: 800 }
const panel = { width: 560, height: 340 }

test('left aligned: the popover starts at the button\'s left edge, 8px above it', () => {
  assert.deepEqual(placeModelPicker({ left: 100, right: 300, top: 700 }, panel, viewport, 'left'), { left: 100, top: 352 })
})

test('right aligned: the popover ends at the button\'s right edge', () => {
  assert.deepEqual(placeModelPicker({ left: 800, right: 1000, top: 700 }, panel, viewport, 'right'), { left: 440, top: 352 })
})

test('a right-aligned popover near the left window edge is pushed back inside', () => {
  assert.deepEqual(placeModelPicker({ left: 200, right: 300, top: 700 }, panel, viewport, 'right'), { left: 8, top: 352 })
})

test('a left-aligned popover near the right window edge is pulled back inside', () => {
  assert.deepEqual(placeModelPicker({ left: 1000, right: 1100, top: 700 }, panel, viewport, 'left'), { left: 712, top: 352 })
})

test('a button near the top keeps the popover inside the window', () => {
  assert.deepEqual(placeModelPicker({ left: 100, right: 300, top: 200 }, panel, viewport, 'left'), { left: 100, top: 8 })
})

test('a window narrower than the popover keeps its left edge visible', () => {
  assert.deepEqual(placeModelPicker({ left: 100, right: 300, top: 700 }, panel, { width: 400, height: 800 }, 'left'), { left: 8, top: 352 })
})

// ── The button's accessible name ──

test('the button\'s accessible name starts with the text it shows, then the details', () => {
  const details = ['Account: Work', 'Model: claude-opus-5-5', 'Effort: High', 'Permission mode: Auto']
  assert.equal(
    pickerTriggerName(['Opus 5.5', 'High'], details),
    'Opus 5.5 High · Account: Work · Model: claude-opus-5-5 · Effort: High · Permission mode: Auto',
  )
})

test('empty parts of the shown text and the details are skipped', () => {
  assert.equal(pickerTriggerName(['GPT-5.5', ''], ['', 'Model: gpt-5.5']), 'GPT-5.5 · Model: gpt-5.5')
})

// ── Focus leaving a closing popover ──

// A document whose elements take and drop focus; `panel` holds the given elements.
function focusDoc() {
  const doc = { body: { name: 'body' }, activeElement: null }
  const el = (name) => {
    const e = { name, focus: () => { doc.activeElement = e }, blur: () => { if (doc.activeElement === e) doc.activeElement = doc.body } }
    return e
  }
  const panelOf = (...inside) => ({ contains: (node) => inside.includes(node) })
  return { doc, el, panelOf }
}

test('focus on a row of the closing popover moves to the given button', () => {
  const { doc, el, panelOf } = focusDoc()
  const row = el('row')
  const button = el('button')
  row.focus()
  moveFocusOut(panelOf(row), () => button, doc)
  assert.equal(doc.activeElement, button)
})

test('with no button to return to, focus is dropped now so the host can place it', () => {
  const { doc, el, panelOf } = focusDoc()
  const row = el('row')
  row.focus()
  moveFocusOut(panelOf(row), null, doc)
  assert.equal(doc.activeElement, doc.body)
  row.focus()
  moveFocusOut(panelOf(row), () => null, doc)
  assert.equal(doc.activeElement, doc.body)
})

test('focus on another element outside the popover, or no popover, is left alone', () => {
  const { doc, el, panelOf } = focusDoc()
  const row = el('row')
  const composer = el('composer')
  const button = el('button')
  composer.focus()
  moveFocusOut(panelOf(row), () => button, doc)
  assert.equal(doc.activeElement, composer)
  moveFocusOut(null, () => button, doc)
  assert.equal(doc.activeElement, composer)
})

// WebKit: a mouse click does not focus the clicked button and blurs the search
// box, so a click on an effort level leaves focus on <body>.
test('focus already lost to <body> goes to the given button', () => {
  const { doc, el, panelOf } = focusDoc()
  const row = el('row')
  const button = el('button')
  doc.activeElement = doc.body
  moveFocusOut(panelOf(row), () => button, doc)
  assert.equal(doc.activeElement, button)
})

test('focus already lost to <body>, with no button, is left for the host', () => {
  const { doc, el, panelOf } = focusDoc()
  const row = el('row')
  doc.activeElement = doc.body
  moveFocusOut(panelOf(row), null, doc)
  assert.equal(doc.activeElement, doc.body)
})
