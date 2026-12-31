// Runtime tests for the "this event / all events" save dialog
// (components/calendar/EventScopeDialog.vue) when the edit moves the occurrence to
// another day: "all events" is disabled, the reason line is shown and read out with
// it, and Save writes this event only. The real SFC (with ui/Modal) is mounted on the
// element tree of ./dialogFocusRuntime/harness.mjs, with real Pinia stores on a
// fake Tauri backend.
//
// The editor test opens an occurrence, types a new date and clicks Save, so the
// dialog's flag is proved through the real editor wiring too.
//
// Run: node --test src/lib/__tests__/eventScopeDialogRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { T, body, findAll, fire, h, mount, ref, settle, startRuntime, stopRuntime, textOf } from './dialogFocusRuntime/harness.mjs'
import { installTauri } from './codexContextRuntime/tauri.mjs'

let EventScopeDialog, EventEditorModal
before(async () => {
  // The calendar store loads app settings when it starts; an empty backend is enough here.
  installTauri(() => ({}))
  ;({ EventScopeDialog, EventEditorModal } = await startRuntime({
    EventScopeDialog: 'src/components/calendar/EventScopeDialog.vue',
    EventEditorModal: 'src/components/calendar/EventEditorModal.vue',
  }))
  const { createPinia, setActivePinia } = await import('pinia')
  setActivePinia(createPinia())
}, T)
after(stopRuntime)

// One occurrence of a weekly series, no guests, no Google link.
const OCCURRENCE = {
  id: 'ev_20261230', recurring_event_id: 'ev', account_id: 'acc', calendar_id: 'primary', title: 'Sprint planning',
  start: '2026-12-30T13:30:00+07:00', end: '2026-12-30T14:30:00+07:00', all_day: false, attendees: [], html_link: null,
}

const first = (pred) => findAll(body, (n) => n.nodeType === 1 && pred(n))[0] ?? null
const radio = (value) => first((n) => n.tagName === 'INPUT' && n.attrs.type === 'radio' && n.attrs.value === value)
const reason = () => first((n) => n.tagName === 'P' && textOf(n).includes('A new date applies to this event only.'))
const saveButton = () => first((n) => n.tagName === 'BUTTON' && textOf(n).trim() === 'Save')

async function openDialog(dateChanged) {
  const confirms = []
  const m = await mount(() => [
    h(EventScopeDialog, { open: true, mode: 'save', event: OCCURRENCE, dateChanged, onConfirm: (c) => confirms.push(c) }),
  ])
  await settle()
  assert.ok(radio('instance') && radio('series'), 'both radios render')
  return { m, confirms }
}

test('a date change disables "all events", shows the reason with it, and saves this event only', T, async () => {
  const { m, confirms } = await openDialog(true)
  try {
    const series = radio('series')
    assert.equal(series.disabled, true, '"all events" is disabled')
    assert.equal(radio('instance').disabled, false)
    const hint = reason()
    assert.ok(hint, 'the reason line is shown')
    assert.ok(hint.attrs.id, 'the reason line has an id')
    assert.equal(series.attrs['aria-describedby'], hint.attrs.id, 'the disabled radio is described by the reason')
    assert.match(series.parentNode.attrs.class, /cursor-not-allowed/)
    await fire(saveButton(), 'click')
    assert.deepEqual(confirms, [{ scope: 'instance', notify: false }])
  } finally { m.unmount() }
})

test('without a date change "all events" stays selectable and no reason is shown', T, async () => {
  const { m, confirms } = await openDialog(false)
  try {
    const series = radio('series')
    assert.equal(series.disabled, false)
    assert.equal(series.attrs['aria-describedby'], undefined)
    assert.equal(reason(), null)
    assert.match(series.parentNode.attrs.class, /cursor-pointer/)
    await fire(saveButton(), 'click')
    assert.deepEqual(confirms, [{ scope: 'instance', notify: false }])
  } finally { m.unmount() }
})

test('the delete dialog (no dateChanged prop) keeps "all events" enabled', T, async () => {
  const m = await mount(() => [h(EventScopeDialog, { open: true, mode: 'delete', event: OCCURRENCE })])
  try {
    await settle()
    assert.equal(radio('series').disabled, false)
    assert.equal(reason(), null)
  } finally { m.unmount() }
})

// ── Through the editor ──

async function openEditor() {
  const open = ref(false)
  const m = await mount(() => [h(EventEditorModal, { open: open.value, mode: 'edit', event: OCCURRENCE })])
  open.value = true
  await settle()
  return m
}
const editorSave = () => first((n) => n.tagName === 'BUTTON' && textOf(n).trim() === 'Save' && !n.attrs.disabled)
const startDateInput = () => first((n) => n.tagName === 'INPUT' && n.attrs['aria-label'] === 'Start')

async function typeStartDate(ymd) {
  const input = startDateInput()
  assert.ok(input, 'the start date field renders')
  input.value = ymd
  await fire(input, 'input')
  await fire(input, 'blur')
  await settle()
}

test('editor: a new date on an occurrence opens the dialog with "all events" disabled', T, async () => {
  const m = await openEditor()
  try {
    await typeStartDate('2026-12-31')
    await fire(editorSave(), 'click')
    await settle()
    assert.ok(radio('series'), 'the scope dialog is open')
    assert.equal(radio('series').disabled, true)
    assert.ok(reason(), 'the reason line is shown')
  } finally { m.unmount() }
})

test('editor: saving an occurrence on its own day leaves "all events" enabled', T, async () => {
  const m = await openEditor()
  try {
    await fire(editorSave(), 'click')
    await settle()
    assert.ok(radio('series'), 'the scope dialog is open')
    assert.equal(radio('series').disabled, false)
    assert.equal(reason(), null)
  } finally { m.unmount() }
})
