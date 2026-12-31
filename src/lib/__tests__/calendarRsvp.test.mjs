// Unit tests for lib/calendarRsvp.ts (the invitation answer row and the
// "hide events I declined" switch of the Calendar screen) and
// lib/calendarRsvpPending.ts (the answers still being sent).
// Run: node --test src/lib/__tests__/calendarRsvp.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  HIDE_DECLINED_SETTING, RSVP_RESPONSES, isDeclined, parseHideDeclined, showsRsvp, withoutDeclined,
} from '../calendarRsvp.ts'
import { eventsOfShownCalendars } from '../calendarPicker.ts'
import { calendarDisplayState } from '../calendarSync.ts'
import { isRsvpPending, rsvpKey, trackRsvp } from '../calendarRsvpPending.ts'

const me = (o = {}) => ({ is_self: true, organizer: false, ...o })
const guest = (o = {}) => ({ is_self: false, organizer: false, ...o })
const ev = (id, self_response, attendees = [], o = {}) =>
  ({ id, account_id: 'A', calendar_id: 'work', self_response, attendees, ...o })

test('the setting key matches the backend and the answers keep the drawn order', () => {
  assert.equal(HIDE_DECLINED_SETTING, 'calendar.hide_declined')
  assert.deepEqual(RSVP_RESPONSES, ['accepted', 'tentative', 'declined'])
})

test('parseHideDeclined: on unless explicitly "0"', () => {
  for (const raw of [undefined, null, '', '1', 'true', 'junk']) assert.equal(parseHideDeclined(raw), true, String(raw))
  assert.equal(parseHideDeclined('0'), false)
})

test('isDeclined reads only my own answer', () => {
  assert.equal(isDeclined(ev('a', 'declined')), true)
  for (const r of ['accepted', 'tentative', 'needsAction', null]) assert.equal(isDeclined(ev('a', r)), false, String(r))
})

test('withoutDeclined drops my declined events while on and keeps everything while off', () => {
  const list = [ev('a', 'accepted'), ev('b', 'declined'), ev('c', null), ev('d', 'needsAction')]
  assert.deepEqual(withoutDeclined(list, true).map(e => e.id), ['a', 'c', 'd'])
  assert.equal(withoutDeclined(list, false), list)
})

test('showsRsvp: only when I am invited and not the organizer alone', () => {
  // No guest list at all.
  assert.equal(showsRsvp(ev('a', null)), false)
  // I organise and nobody else is invited.
  assert.equal(showsRsvp(ev('a', 'accepted', [me({ organizer: true })])), false)
  // I organise with guests.
  assert.equal(showsRsvp(ev('a', 'accepted', [me({ organizer: true }), guest()])), true)
  // Plain guest.
  assert.equal(showsRsvp(ev('a', 'needsAction', [guest({ organizer: true }), me()])), true)
})

test('declined events leave after the calendar filter, and a range of only declined ones reads as empty', () => {
  const cals = [{ account_id: 'A', calendar_id: 'work', selected: true, primary: true, access_role: 'owner' },
    { account_id: 'A', calendar_id: 'team', selected: true, primary: false, access_role: 'owner' }]
  const list = [ev('a', 'declined'), ev('b', 'accepted', [], { calendar_id: 'team' })]
  const shown = eventsOfShownCalendars(list, cals, ['A|work'])
  const visible = withoutDeclined(shown, true)
  assert.deepEqual(visible, [])
  const state = (eventCount) => calendarDisplayState({
    hasData: true, error: false, stale: false, accountCount: 1, accountErrorCount: 0, eventCount,
  })
  assert.equal(state(visible.length), 'empty')
  assert.equal(state(withoutDeclined(shown, false).length), 'ok')
})

test('an answer is pending until it settles, on success and on error, per event', async () => {
  const a = rsvpKey({ calendar_id: 'work', id: 'a' })
  const b = rsvpKey({ calendar_id: 'work', id: 'b' })
  let done
  const sent = trackRsvp(a, () => new Promise((resolve) => { done = resolve }))
  assert.equal(isRsvpPending(a), true)
  assert.equal(isRsvpPending(b), false)
  done('ok')
  assert.equal(await sent, 'ok')
  assert.equal(isRsvpPending(a), false)
  await assert.rejects(trackRsvp(b, () => Promise.reject(new Error('412'))), /412/)
  assert.equal(isRsvpPending(b), false)
})
