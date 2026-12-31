// Unit tests for lib/calendarRecurrence.ts: who Google mails about a write, the
// "this event / all events" dialog, the payload of an "all events" edit; plus
// static checks that the editor, the view and the dialog use them (the repo has
// no component-mount tests).
// Run: node --test src/lib/__tests__/calendarRecurrence.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  defaultSendUpdates,
  deleteOptions,
  guestEmails,
  notGuestEmails,
  occurrenceLabel,
  selfEmails,
  scopeDialogModel,
  seriesDateChanged,
  seriesPayload,
  seriesTimeChanged,
} from '../calendarRecurrence.ts'
import { withAuthUser } from '../calendarText.ts'

const HCM = 'Asia/Ho_Chi_Minh'
const NY = 'America/New_York'
// The editor's own shapes (buildDateTime / buildEndDateTime): local wall clock + zone, all-day end exclusive.
const at = (dt, tz = HCM) => ({ dateTime: dt, timeZone: tz })
const day = (d) => ({ date: d })

const ROOM = 'room-3f@resource.calendar.google.com'
/**
 * An occurrence 13:30–14:30 with two guests and a room, as the edit form snapshots it when it opens.
 * `attendees` (everyone but me, rooms included) follows `guests` + `rooms` unless given.
 */
const snap = ({ rooms = [ROOM], ...over } = {}) => {
  const guests = over.guests ?? ['a@x.com', 'b@x.com']
  return {
    start: at('2026-12-30T13:30:00'),
    end: at('2026-12-30T14:30:00'),
    location: 'Room 1',
    meet: false,
    ...over,
    guests,
    attendees: over.attendees ?? [...guests, ...rooms],
  }
}

// ── defaultSendUpdates (one case per row of the default table) ──

test('a create mails the guests, and nobody when there are none', () => {
  assert.equal(defaultSendUpdates(null, snap()), 'all')
  assert.equal(defaultSendUpdates(null, snap({ guests: [] })), 'none')
})

test('an edit of the time, all-day flag, recurrence, guests or place mails the guests', () => {
  const before = snap()
  const cases = {
    'start time': { start: at('2026-12-30T15:00:00') },
    'end time': { end: at('2026-12-30T15:30:00') },
    date: { start: at('2026-12-31T13:30:00'), end: at('2026-12-31T14:30:00') },
    'time zone': { start: at('2026-12-30T13:30:00', NY), end: at('2026-12-30T14:30:00', NY) },
    'all-day on': { start: day('2026-12-30'), end: day('2026-12-31') },
    recurrence: { recurrence: ['RRULE:FREQ=WEEKLY'] },
    'guest added': { guests: ['a@x.com', 'b@x.com', 'c@x.com'] },
    'guest removed': { guests: ['a@x.com'] },
    location: { location: 'Room 2' },
  }
  for (const [name, over] of Object.entries(cases)) {
    assert.equal(defaultSendUpdates(before, snap(over)), 'all', name)
  }
})

test('an untouched edit form sends the same times it opened with: no mail for a title or description fix', () => {
  // Title, description and Google reminders are not in the snapshot: changing them alone changes nothing here.
  assert.equal(defaultSendUpdates(snap(), snap()), 'none')
})

test('a Meet link added mails the guests; one already there does not', () => {
  assert.equal(defaultSendUpdates(snap(), snap({ meet: true })), 'all')
  assert.equal(defaultSendUpdates(snap({ meet: true }), snap({ meet: true })), 'none')
})

test('a room removed or swapped mails the guests: the place changed', () => {
  assert.equal(defaultSendUpdates(snap(), snap({ rooms: [] })), 'all')
  assert.equal(defaultSendUpdates(snap(), snap({ rooms: ['room-4a@resource.calendar.google.com'] })), 'all')
})

test('a room with no people to mail sends none', () => {
  assert.equal(defaultSendUpdates(snap({ guests: [] }), snap({ guests: [], rooms: [] })), 'none')
  assert.equal(defaultSendUpdates(null, snap({ guests: [] })), 'none')
})

test('nobody left to mail after the edit sends none, even when the last guest was removed', () => {
  assert.equal(defaultSendUpdates(snap(), snap({ guests: [] })), 'none')
  assert.equal(defaultSendUpdates(snap(), snap({ guests: [], start: at('2026-12-30T16:00:00') })), 'none')
})

test('fields not sent count as unchanged; spacing in the place and case in emails do not count', () => {
  assert.equal(defaultSendUpdates(snap(), snap({ start: undefined, end: undefined, location: undefined })), 'none')
  assert.equal(defaultSendUpdates(snap(), snap({ location: '  Room 1 ' })), 'none')
  const guests = guestEmails([' A@x.com', 'b@X.com', 'a@x.com'], [])
  assert.deepEqual(guests, ['a@x.com', 'b@x.com'])
  assert.equal(defaultSendUpdates(snap(), snap({ guests })), 'none')
  assert.equal(defaultSendUpdates(snap(), snap({ attendees: ['A@x.com', ROOM, 'b@x.com'].map(e => e.toLowerCase()) })), 'none')
})

// ── Guests: everyone but me and rooms ──

const attendee = (email, over = {}) => ({
  email,
  display_name: null,
  response_status: 'needsAction',
  organizer: false,
  is_self: false,
  optional: false,
  resource: false,
  comment: null,
  additional_guests: 0,
  ...over,
})
const event = (over = {}) => ({
  id: 'S_20261230T063000Z',
  account_id: 'acc1',
  calendar_id: 'primary',
  title: 'Sprint planning',
  start: '2026-12-30T13:30:00+07:00',
  end: '2026-12-30T14:30:00+07:00',
  all_day: false,
  html_link: 'https://www.google.com/calendar/event?eid=abc',
  recurring_event_id: 'S',
  time_zone: HCM,
  attendees: [
    attendee('me@x.com', { is_self: true, organizer: true }),
    attendee('room@resource.calendar.google.com', { resource: true }),
    attendee('a@x.com'),
    attendee('b@x.com'),
  ],
  ...over,
})

test('me and rooms are not guests; the change list keeps rooms', () => {
  const not = notGuestEmails(event(), 'Me@x.com')
  assert.deepEqual(guestEmails(event().attendees.map(a => a.email), not), ['a@x.com', 'b@x.com'])
  assert.deepEqual(
    guestEmails(event().attendees.map(a => a.email), selfEmails(event(), 'Me@x.com')),
    ['room@resource.calendar.google.com', 'a@x.com', 'b@x.com'],
  )
  assert.deepEqual(notGuestEmails(null, null), [])
  // A create: only the account itself is left out.
  assert.deepEqual(guestEmails(['me@x.com', 'c@x.com'], notGuestEmails(null, 'me@x.com')), ['c@x.com'])
})

// ── Delete dialog model ──

test('the guest box counts people other than me (rooms excluded on purpose) and is on by default', () => {
  assert.deepEqual(scopeDialogModel(event(), 'me@x.com'), { recurring: true, guestCount: 2, notifyDefault: true })
})

test('on a shared calendar the user is not counted as a guest of the delete box', () => {
  // A colleague's calendar: Google marks the colleague `self`; the account's own email is just an attendee.
  const shared = event({ attendees: [attendee('pal@x.com', { is_self: true }), attendee('Me@x.com')] })
  assert.equal(scopeDialogModel(shared, 'me@x.com').guestCount, 0)
  assert.equal(scopeDialogModel(shared, null).guestCount, 1)
})

test('no guest other than me: no box, nothing mailed', () => {
  const onlyMe = event({ attendees: [attendee('me@x.com', { is_self: true })], recurring_event_id: null })
  assert.deepEqual(scopeDialogModel(onlyMe, 'me@x.com'), { recurring: false, guestCount: 0, notifyDefault: false })
  assert.deepEqual(scopeDialogModel(event({ attendees: [] }), 'me@x.com').guestCount, 0)
  assert.deepEqual(scopeDialogModel(null, null), { recurring: false, guestCount: 0, notifyDefault: false })
})

test('the scope radios follow recurring_event_id', () => {
  assert.equal(scopeDialogModel(event(), 'me@x.com').recurring, true)
  assert.equal(scopeDialogModel(event({ recurring_event_id: null }), 'me@x.com').recurring, false)
})

test('delete options: mail only with guests and the box on; a single event is always this one', () => {
  const recurring = scopeDialogModel(event(), 'me@x.com')
  assert.deepEqual(deleteOptions(recurring, { scope: 'series', notify: true }), { sendUpdates: 'all', scope: 'series' })
  assert.deepEqual(deleteOptions(recurring, { scope: 'instance', notify: false }), { sendUpdates: 'none', scope: 'instance' })
  const single = scopeDialogModel(event({ recurring_event_id: null, attendees: [] }), 'me@x.com')
  assert.deepEqual(deleteOptions(single, { scope: 'series', notify: true }), { sendUpdates: 'none', scope: 'instance' })
})

// ── The payload of an "all events" edit ──

const payload = (over = {}) => ({
  summary: 'Sprint planning (new)',
  location: 'Room 1',
  description: '',
  start: at('2026-12-30T13:30:00'),
  end: at('2026-12-30T14:30:00'),
  ...over,
})

test('a title-only change for all events sends no start / end', () => {
  const out = seriesPayload(snap(), payload(), HCM)
  assert.equal('start' in out, false)
  assert.equal('end' in out, false)
  assert.equal(out.summary, 'Sprint planning (new)')
})

test('a date-only move for all events sends no start / end: the series keeps its days', () => {
  const p = payload({ start: at('2026-12-31T13:30:00'), end: at('2026-12-31T14:30:00') })
  assert.equal(seriesTimeChanged(snap(), p), false)
  const out = seriesPayload(snap(), p, HCM)
  assert.equal('start' in out || 'end' in out, false)
  // And so nobody is mailed for it.
  assert.equal(defaultSendUpdates(snap(), snap({ start: out.start, end: out.end })), 'none')
})

test('a new start day is a date change; time, length, zone or all-day on the same day is not', () => {
  const changed = (over, before = snap()) => seriesDateChanged(before, payload(over))
  assert.equal(changed({ start: at('2026-12-31T13:30:00'), end: at('2026-12-31T14:30:00') }), true, 'date')
  assert.equal(changed({ start: at('2026-12-31T15:00:00'), end: at('2026-12-31T16:00:00') }), true, 'date and time')
  assert.equal(changed({ start: at('2026-12-30T15:00:00'), end: at('2026-12-30T16:00:00') }), false, 'time')
  assert.equal(changed({ end: at('2026-12-30T15:00:00') }), false, 'length')
  assert.equal(changed({ start: at('2026-12-30T13:30:00', NY), end: at('2026-12-30T14:30:00', NY) }), false, 'zone')
  assert.equal(changed({ start: day('2026-12-30'), end: day('2026-12-31') }), false, 'all-day, same day')
  assert.equal(changed({ start: undefined, end: undefined }), false, 'no start sent')
  const titleOnly = payload()
  delete titleOnly.start
  delete titleOnly.end
  assert.equal(seriesDateChanged(snap(), titleOnly), false, 'title only')
  // All-day series: a new first day counts, a longer span alone does not.
  const allDay = snap({ start: day('2026-12-30'), end: day('2026-12-31') })
  assert.equal(changed({ start: day('2027-01-06'), end: day('2027-01-07') }, allDay), true, 'all-day new day')
  assert.equal(changed({ start: day('2026-12-30'), end: day('2027-01-01') }, allDay), false, 'all-day end only')
})

test('a new time, length, all-day flag or zone for all events sends both start and end', () => {
  for (const [name, over] of Object.entries({
    time: { start: at('2026-12-30T15:00:00'), end: at('2026-12-30T16:00:00') },
    length: { end: at('2026-12-30T15:00:00') },
    'all-day': { start: day('2026-12-30'), end: day('2026-12-31') },
    zone: { start: at('2026-12-30T13:30:00', NY), end: at('2026-12-30T14:30:00', NY) },
  })) {
    const out = seriesPayload(snap(), payload(over), null)
    assert.ok(out.start && out.end, name)
  }
  // All-day: only the length counts, not the day.
  const allDay = snap({ start: day('2026-12-30'), end: day('2026-12-31') })
  assert.equal(seriesTimeChanged(allDay, payload({ start: day('2027-01-06'), end: day('2027-01-07') })), false)
  assert.equal(seriesTimeChanged(allDay, payload({ start: day('2026-12-30'), end: day('2027-01-01') })), true)
})

test('a changed time is re-expressed in the event zone', () => {
  // Machine in Ho Chi Minh City, series in New York: 21:00 HCM on 30/12 is 09:00 NY.
  const out = seriesPayload(snap(), payload({ start: at('2026-12-30T21:00:00'), end: at('2026-12-30T22:30:00') }), NY)
  assert.deepEqual(out.start, { dateTime: '2026-12-30T09:00:00', timeZone: NY })
  assert.deepEqual(out.end, { dateTime: '2026-12-30T10:30:00', timeZone: NY })
})

test('a wall clock in a DST gap moves to the later time', () => {
  const before = snap({ start: at('2026-03-01T10:00:00', NY), end: at('2026-03-01T11:00:00', NY) })
  const out = seriesPayload(before, payload({ start: at('2026-03-08T02:30:00', NY), end: at('2026-03-08T04:00:00', NY) }), 'UTC')
  assert.deepEqual(out.start, { dateTime: '2026-03-08T07:30:00', timeZone: 'UTC' })
})

test('all-day values, the same zone, or no event zone are sent as they are', () => {
  const allDay = payload({ start: day('2026-12-30'), end: day('2026-12-31') })
  assert.deepEqual(seriesPayload(snap(), allDay, NY).start, day('2026-12-30'))
  const moved = payload({ start: at('2026-12-30T15:00:00'), end: at('2026-12-30T16:00:00') })
  assert.deepEqual(seriesPayload(snap(), moved, HCM).start, at('2026-12-30T15:00:00'))
  assert.deepEqual(seriesPayload(snap(), moved, null).start, at('2026-12-30T15:00:00'))
})

// ── Labels and links ──

test('the occurrence day reads 30/12 in Vietnamese and Dec 30 in English', () => {
  assert.equal(occurrenceLabel(new Date(2026, 11, 30, 13, 30), 'vi'), '30/12')
  assert.equal(occurrenceLabel(new Date(2027, 0, 5), 'vi'), '05/01')
  assert.equal(occurrenceLabel(new Date(2026, 11, 30), 'en'), 'Dec 30')
})

test('withAuthUser opens the link under the event account', () => {
  assert.equal(
    withAuthUser('https://www.google.com/calendar/event?eid=abc', 'me@x.com'),
    'https://www.google.com/calendar/event?eid=abc&authuser=me%40x.com',
  )
  assert.equal(withAuthUser('https://x.test/e', null), 'https://x.test/e')
  assert.equal(withAuthUser('not a url', 'me@x.com'), 'not a url')
})

// ── i18n ──

const LOCALES = new URL('../../i18n/locales/', import.meta.url)
const messages = (lang) => JSON.parse(readFileSync(new URL(`${lang}/calendarRecurrence.json`, LOCALES), 'utf8'))

test('the Vietnamese copy is the drawing, and en has the same keys', () => {
  const vi = messages('vi')
  assert.equal(vi.scopeTitle, 'Áp dụng thay đổi cho…')
  assert.equal(vi.thisOne, 'Chỉ buổi này ({date})')
  assert.equal(vi.all, 'Mọi buổi')
  assert.equal(vi.dateThisOnly, 'Ngày mới chỉ áp dụng cho buổi này.')
  assert.equal(vi.followingHint, 'Muốn đổi từ buổi này trở đi?')
  assert.equal(vi.openGoogle, 'Làm trên Google Calendar')
  assert.equal(vi.deleteTitle, 'Xoá “{name}”?')
  assert.equal(vi.notifyGuests, 'Báo cho {n} khách qua email')
  assert.equal(vi.saveDialogLabel, 'Lưu sự kiện lặp')
  assert.equal(vi.deleteDialogLabel, 'Xoá sự kiện')
  assert.deepEqual(Object.keys(messages('en')).sort(), Object.keys(vi).sort())
  assert.equal(messages('en').notifyGuests.split(' | ').length, 2, 'en has a singular and a plural')
})

// ── Wiring (source checks, comments removed so a commented-out line cannot pass) ──

const strip = (text) =>
  text
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
const read = (path) => strip(readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8'))

test('the dialog uses native radios and the Checkbox primitive inside labels, with no close button', () => {
  const src = read('components/calendar/EventScopeDialog.vue')
  assert.equal(src.match(/<label[^>]*>\s*<input[^>]*type="radio"/g)?.length, 2)
  assert.match(src, /<label\b[^\n]*\n\s*<Checkbox :id="notifyId" v-model="notify" :label="notifyText" \/>/)
  assert.match(src, /role="radiogroup"/)
  assert.match(src, /<Modal[^>]*\bhide-header\b/)
  assert.match(src, /variant="destructive"/)
  assert.match(src, /if \(props\.mode === 'delete'\) cancelBtn\.value\?\.\$el\?\.focus\(\)/)
  assert.match(src, /scope\.value = 'instance'/, 'each opening starts on "this event"')
  assert.match(src, /withAuthUser\(ev\.html_link,/)
  // A date change leaves only "this event", with the reason read out with the disabled radio.
  assert.match(src, /dateChanged\?: boolean/)
  assert.match(src, /value="series"[^>]*:disabled="dateChanged"|:disabled="dateChanged"[^>]*value="series"/)
  assert.match(src, /dateChanged \? dateHintId : undefined/)
  assert.match(src, /<p v-if="dateChanged" :id="dateHintId"/)
})

test('the editor asks the scope before writing and sends the computed options', () => {
  const src = read('components/calendar/EventEditorModal.vue')
  const ask = src.indexOf('const choice = await askScope()')
  assert.ok(ask > 0, 'asks the scope')
  assert.ok(ask < src.indexOf('submitting.value = true'), 'before anything is sent')
  assert.match(src, /if \(!choice\) return\n/)
  assert.match(src, /const instance = computed\(\(\) => !!editing\.value\?\.recurring_event_id\)/)
  assert.match(src, /seriesPayload\(before, payload, props\.event!\.time_zone\)/)
  // The footer box decides; its default is GC-06's rule on what the edit sends.
  assert.match(src, /defaultSendUpdates\(before, writeSnapshot\(payloadFor\(''\), people\(\), form\.meet\)\) === 'all'/)
  // Untouched, the rule judges the payload actually sent (after seriesPayload).
  assert.match(src, /const sendUpdates = saveSendUpdates\(sendTouched\.value \? sendChoice\.value : null, before, payload, people\(\), form\.meet\)/)
  assert.ok(src.indexOf('const sendUpdates = saveSendUpdates(') > src.indexOf('payload = seriesPayload(before, payload'))
  assert.match(src, /store\.createEvent\(cal\.accountId, cal\.calendarId, payload, \{ sendUpdates \}\)/)
  assert.match(src, /payload,\n\s*\{ sendUpdates, scope \},\n\s*\)/)
  assert.match(src, /<EventScopeDialog mode="save" :open="!!scopeAsk"/)
  // The date check is taken when the dialog is asked for: `before` is not reactive, so no computed.
  assert.match(src, /scopeDateChanged\.value = !!before && seriesDateChanged\(before, payloadFor\(''\)\)\n\s*const choice = await askScope\(\)/)
  assert.doesNotMatch(src, /computed\([^\n]*seriesDateChanged/)
  assert.match(src, /<EventScopeDialog mode="save" :open="!!scopeAsk"[^>]*:date-changed="scopeDateChanged"/)
})

test('the view deletes through the dialog with its options', () => {
  const src = read('views/CalendarView.vue')
  const fn = src.slice(src.indexOf('async function confirmDelete'), src.indexOf('\n}\n', src.indexOf('async function confirmDelete')))
  assert.doesNotMatch(fn, /confirm\(\{/)
  assert.match(fn, /deleteEvent\(ev\.account_id, ev\.calendar_id, ev\.id, deleteOptions\(scopeDialogModel\(ev, accountEmail\), choice\)\)/)
  assert.match(src, /<EventScopeDialog mode="delete" :open="!!deleteAsk"/)
  assert.doesNotMatch(src, /<EventScopeDialog mode="delete"[^>]*date-changed/)
})
