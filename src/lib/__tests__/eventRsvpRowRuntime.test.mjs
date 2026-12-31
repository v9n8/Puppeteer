// Runtime tests for the invitation answer row (components/calendar/EventRsvpRow.vue):
// while an event's answer is in flight, its buttons stay disabled in that row and in
// a row mounted again for it (the panel unmounts the row whenever no event is
// shown), and they come back once the answer settles, on success and on error. An
// event with nothing in flight is not held up. The real SFC is mounted on the element
// tree of ./dialogFocusRuntime/harness.mjs, with real Pinia stores on a fake Tauri
// backend whose answer command waits until the test settles it.
//
// Run: node --test src/lib/__tests__/eventRsvpRowRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { T, body, findAll, fire, h, mount, settle, startRuntime, stopRuntime, textOf } from './dialogFocusRuntime/harness.mjs'
import { installTauri } from './codexContextRuntime/tauri.mjs'

// Each answer command waits here until the test resolves or rejects it.
const sends = []
let EventRsvpRow
before(async () => {
  installTauri((cmd, args) => {
    if (cmd !== 'respond_google_calendar_event') return {}
    return new Promise((resolve, reject) => { sends.push({ args, resolve, reject }) })
  })
  ;({ EventRsvpRow } = await startRuntime({ EventRsvpRow: 'src/components/calendar/EventRsvpRow.vue' }))
  const { createPinia, setActivePinia } = await import('pinia')
  setActivePinia(createPinia())
}, T)
after(stopRuntime)

const invite = (id) => ({
  id, account_id: 'acc', account_label: 'me@example.com', calendar_id: 'primary', calendar_summary: 'Me', title: id,
  start: '2026-12-31T09:00:00+07:00', end: '2026-12-31T10:00:00+07:00', all_day: false, location: null, html_link: null,
  color: null, description: null, meet_link: null, attachments: [], organizer_email: 'boss@example.com',
  recurring_event_id: null, time_zone: null, reminders: null, self_response: 'needsAction',
  attendees: [{ email: 'me@example.com', is_self: true, organizer: false }, { email: 'boss@example.com', is_self: false, organizer: true }],
})

const buttons = () => findAll(body, (n) => n.nodeType === 1 && n.tagName === 'BUTTON')
const button = (text) => buttons().find((b) => textOf(b).trim() === text)
const allDisabled = () => buttons().length === 3 && buttons().every((b) => b.disabled)
const noneDisabled = () => buttons().length === 3 && buttons().every((b) => !b.disabled)

async function row(event) {
  const m = await mount(() => [h(EventRsvpRow, { event })])
  assert.equal(buttons().length, 3, 'the three answers render')
  return m
}

test('a row mounted again for an event whose answer is in flight keeps its buttons disabled until it succeeds', T, async () => {
  const a = invite('ev_a')
  const first = await row(a)
  await fire(button('Yes'), 'click')
  await settle()
  assert.equal(sends.length, 1)
  assert.deepEqual(sends[0].args, { accountId: 'acc', calendarId: 'primary', eventId: 'ev_a', response: 'accepted', sendUpdates: 'all' })
  assert.ok(allDisabled(), 'the answering row waits')
  first.unmount()

  // Another event meanwhile: nothing of its own in flight, so its buttons work.
  const other = await row(invite('ev_b'))
  assert.ok(noneDisabled(), 'an event with nothing in flight is not held up')
  other.unmount()

  const again = await row(a)
  try {
    assert.ok(allDisabled(), 'the remounted row still waits for the answer in flight')
    await fire(button('No'), 'click')
    await settle()
    assert.equal(sends.length, 1, 'no second answer goes out')
    sends.shift().resolve(null)
    await settle()
    assert.ok(noneDisabled(), 'the buttons come back once the answer is sent')
  } finally { again.unmount() }
})

test('a failed answer frees the event too', T, async () => {
  const a = invite('ev_c')
  const first = await row(a)
  await fire(button('Maybe'), 'click')
  await settle()
  assert.equal(sends.length, 1)
  first.unmount()

  const again = await row(a)
  try {
    assert.ok(allDisabled(), 'the remounted row waits')
    sends.shift().reject('network down')
    await settle()
    assert.ok(noneDisabled(), 'the buttons come back after the error')
    await fire(button('Maybe'), 'click')
    await settle()
    assert.equal(sends.length, 1, 'the event can be answered again')
    sends.shift().resolve(null)
    await settle()
  } finally { again.unmount() }
})
