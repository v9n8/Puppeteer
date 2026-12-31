// Unit tests for the event editor's pure logic: repeat rules (lib/calendarRRule.ts),
// time-zone text (lib/calendarTimeZone.ts), and the form / payload rules
// (lib/calendarEditor.ts), plus static checks that the editor is wired to them
// (the repo has no component-mount tests).
// Run: node --test src/lib/__tests__/calendarEditor.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { buildRRule, noRecurrence, parseRRule, recurrenceProblem, weekdayOf } from '../calendarRRule.ts'
import { filterTimeZones, originalZoneNote, tzOffsetLabel, tzPlace, zonedInstant } from '../calendarTimeZone.ts'
import {
  addChips,
  addGuest,
  badNewGuest,
  buildEventPayload,
  cloneSnapshot,
  descriptionPrefill,
  isDirty,
  isNewGuest,
  keepDuration,
  saveSendUpdates,
  sendUpdatesFor,
  timedDateTime,
  timesChanged,
  withAllDay,
  withEndTime,
  writeSnapshot,
} from '../calendarEditor.ts'
import { defaultSendUpdates, seriesPayload } from '../calendarRecurrence.ts'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const HCM = 'Asia/Ho_Chi_Minh'
const NY = 'America/New_York'
const custom = (days, end = { kind: 'never' }) => ({ ...noRecurrence(), preset: 'custom', days, end })
const preset = (p) => ({ ...noRecurrence(), preset: p })

// ── Repeat rules ─────────────────────────────────────────────────────────────
test('buildRRule: presets; weekly repeats on the typed start weekday', () => {
  assert.equal(buildRRule(noRecurrence(), '2026-12-30', false, HCM), null)
  assert.equal(buildRRule(preset('daily'), '2026-12-30', false, HCM), 'RRULE:FREQ=DAILY')
  assert.equal(buildRRule(preset('monthly'), '2026-12-30', false, HCM), 'RRULE:FREQ=MONTHLY')
  assert.equal(buildRRule(preset('weekly'), '2026-12-30', false, HCM), 'RRULE:FREQ=WEEKLY;BYDAY=WE')
  // The typed date decides, whatever the machine's zone: 2026-12-29 is a Tuesday everywhere.
  assert.equal(weekdayOf('2026-12-29'), 'TU')
  assert.equal(buildRRule(preset('weekly'), '2026-12-29', false, NY), 'RRULE:FREQ=WEEKLY;BYDAY=TU')
})

test('buildRRule: custom weekdays, COUNT, UNTIL (all-day date, timed UTC in the picked zone), raw', () => {
  assert.equal(buildRRule(custom(['FR', 'MO', 'WE'], { kind: 'count', count: 5 }), '2026-12-30', false, HCM), 'RRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR;COUNT=5')
  assert.equal(buildRRule(custom(['MO'], { kind: 'until', date: '2027-01-31' }), '2026-12-30', true, HCM), 'RRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20270131')
  assert.equal(buildRRule(custom(['MO'], { kind: 'until', date: '2027-01-31' }), '2026-12-30', false, HCM), 'RRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20270131T165959Z')
  assert.equal(buildRRule(custom(['MO'], { kind: 'until', date: '2027-01-31' }), '2026-12-30', false, NY), 'RRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20270201T045959Z')
  // The day the clocks go forward in New York (EDT, UTC-4, at its end).
  assert.equal(buildRRule(custom(['SU'], { kind: 'until', date: '2027-03-14' }), '2027-03-07', false, NY), 'RRULE:FREQ=WEEKLY;BYDAY=SU;UNTIL=20270315T035959Z')
  assert.equal(buildRRule(custom([]), '2026-12-30', false, HCM), 'RRULE:FREQ=WEEKLY;BYDAY=WE', 'no weekday: the start one')
  assert.equal(buildRRule({ ...custom([]), raw: ' RRULE:FREQ=WEEKLY;INTERVAL=2 ' }, '2026-12-30', false, HCM), 'RRULE:FREQ=WEEKLY;INTERVAL=2')
})

test('parseRRule reads simple rules back and refuses the rest', () => {
  assert.deepEqual(parseRRule('RRULE:FREQ=DAILY', '2026-12-30', HCM), preset('daily'))
  assert.deepEqual(parseRRule('rrule:freq=monthly;interval=1', '2026-12-30', HCM), preset('monthly'))
  assert.deepEqual(parseRRule('FREQ=WEEKLY;BYDAY=WE', '2026-12-30', HCM), preset('weekly'))
  assert.deepEqual(parseRRule('RRULE:FREQ=WEEKLY;BYDAY=TH', '2026-12-30', HCM), custom(['TH']), 'another weekday')
  assert.deepEqual(parseRRule('RRULE:FREQ=WEEKLY;BYDAY=FR,MO;COUNT=5', '2026-12-30', HCM), custom(['MO', 'FR'], { kind: 'count', count: 5 }))
  assert.deepEqual(parseRRule('RRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20270131', '2026-12-30', HCM), custom(['MO'], { kind: 'until', date: '2027-01-31' }))
  assert.deepEqual(parseRRule('RRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20270201T045959Z', '2026-12-30', NY), custom(['MO'], { kind: 'until', date: '2027-01-31' }))
  for (const rule of [
    'RRULE:FREQ=WEEKLY;INTERVAL=2',
    'RRULE:FREQ=MONTHLY;BYMONTHDAY=15',
    'RRULE:FREQ=YEARLY',
    'RRULE:FREQ=WEEKLY;BYDAY=2MO',
    'RRULE:FREQ=WEEKLY;COUNT=2;UNTIL=20270101',
    'RRULE:FREQ=WEEKLY;COUNT=0',
    'RRULE:FREQ=WEEKLY;WKST=SU',
    'RRULE:',
    '',
  ]) {
    assert.equal(parseRRule(rule, '2026-12-30', HCM), null, rule)
  }
})

test('every built rule reads back to the same rule', () => {
  const choices = [
    preset('daily'),
    preset('weekly'),
    preset('monthly'),
    custom(['TU', 'TH']),
    custom(['WE'], { kind: 'count', count: 3 }),
    custom(['SA', 'SU'], { kind: 'until', date: '2027-06-30' }),
  ]
  for (const [allDay, zone] of [[false, HCM], [false, NY], [true, NY]]) {
    for (const c of choices) {
      const rule = buildRRule(c, '2026-12-30', allDay, zone)
      const back = parseRRule(rule, '2026-12-30', zone)
      assert.ok(back, rule)
      assert.equal(buildRRule(back, '2026-12-30', allDay, zone), rule)
    }
  }
})

test('recurrenceProblem blocks a raw line without RRULE:, a bad count and a missing end date', () => {
  assert.equal(recurrenceProblem(preset('weekly'), '2026-12-30'), null)
  assert.equal(recurrenceProblem({ ...custom([]), raw: 'FREQ=DAILY' }, '2026-12-30'), 'raw')
  for (const count of [0, -1, 1.5, Number.NaN]) {
    assert.equal(recurrenceProblem(custom([], { kind: 'count', count }), '2026-12-30'), 'count', String(count))
  }
  assert.equal(recurrenceProblem(custom([], { kind: 'until', date: '' }), '2026-12-30'), 'until')
  assert.equal(recurrenceProblem(custom([], { kind: 'until', date: '2026-12-29' }), '2026-12-30'), 'until')
  assert.equal(recurrenceProblem(custom([], { kind: 'until', date: '2026-12-30' }), '2026-12-30'), null)
})

// ── Times ────────────────────────────────────────────────────────────────────
const timed = (startDate, startTime, endDate, endTime) => ({ allDay: false, startDate, startTime, endDate, endTime })
const allDay = (startDate, endDate) => ({ allDay: true, startDate, startTime: '10:00', endDate, endTime: '11:00' })

test('keepDuration: moving the start keeps the length', () => {
  assert.deepEqual(keepDuration(timed('2026-12-30', '10:00', '2026-12-30', '11:00'), { startDate: '2026-12-30', startTime: '14:30' }), timed('2026-12-30', '14:30', '2026-12-30', '15:30'))
  assert.deepEqual(keepDuration(timed('2026-12-30', '23:00', '2026-12-31', '01:00'), { startDate: '2026-12-30', startTime: '22:30' }), timed('2026-12-30', '22:30', '2026-12-31', '00:30'))
  assert.deepEqual(keepDuration(timed('2027-01-10', '09:00', '2027-01-12', '09:00'), { startDate: '2027-01-31', startTime: '09:00' }), timed('2027-01-31', '09:00', '2027-02-02', '09:00'))
  assert.deepEqual(keepDuration(allDay('2026-12-30', '2027-01-01'), { startDate: '2027-01-05', startTime: '10:00' }), allDay('2027-01-05', '2027-01-07'))
  // A wall-clock length: the night the clocks go forward does not stretch it.
  assert.deepEqual(keepDuration(timed('2027-03-13', '01:30', '2027-03-13', '03:30'), { startDate: '2027-03-14', startTime: '01:30' }), timed('2027-03-14', '01:30', '2027-03-14', '03:30'))
})

test('keepDuration: an end not after the start gives one hour (all-day: the same day)', () => {
  assert.deepEqual(keepDuration(timed('2026-12-30', '10:00', '2026-12-30', '09:00'), { startDate: '2026-12-30', startTime: '12:00' }), timed('2026-12-30', '12:00', '2026-12-30', '13:00'))
  assert.deepEqual(keepDuration(allDay('2026-12-30', '2026-12-29'), { startDate: '2027-01-02', startTime: '10:00' }), allDay('2027-01-02', '2027-01-02'))
})

test('withEndTime: an end before the start on the same day rolls to the next day; other days as typed', () => {
  assert.deepEqual(withEndTime(timed('2026-12-30', '22:00', '2026-12-30', '23:00'), '01:00'), timed('2026-12-30', '22:00', '2026-12-31', '01:00'))
  assert.deepEqual(withEndTime(timed('2026-12-30', '10:00', '2026-12-30', '11:00'), '12:00'), timed('2026-12-30', '10:00', '2026-12-30', '12:00'))
  assert.deepEqual(withEndTime(timed('2026-12-30', '10:00', '2026-12-31', '11:00'), '09:00'), timed('2026-12-30', '10:00', '2026-12-31', '09:00'))
  // A picked next day keeps its date; an automatic roll comes back once the end is after the start.
  assert.deepEqual(withEndTime(timed('2026-12-30', '14:00', '2026-12-31', '12:00'), '16:00'), timed('2026-12-30', '14:00', '2026-12-31', '16:00'))
  assert.deepEqual(withEndTime(timed('2026-12-30', '14:00', '2026-12-31', '12:00'), '16:00', true), timed('2026-12-30', '14:00', '2026-12-30', '16:00'))
  assert.deepEqual(withEndTime(timed('2026-12-30', '14:00', '2026-12-31', '12:00'), '13:00', true), timed('2026-12-30', '14:00', '2026-12-31', '13:00'))
})

test('withAllDay: on keeps the days covered, off gives back a sane range', () => {
  assert.deepEqual(withAllDay(timed('2026-12-30', '10:00', '2026-12-30', '11:00'), true), { ...timed('2026-12-30', '10:00', '2026-12-30', '11:00'), allDay: true })
  assert.equal(withAllDay(timed('2026-12-30', '23:00', '2026-12-31', '00:00'), true).endDate, '2026-12-30', 'an end at midnight does not count its day')
  assert.deepEqual(withAllDay(allDay('2026-12-30', '2027-01-01'), false), timed('2026-12-30', '10:00', '2027-01-01', '11:00'))
  assert.deepEqual(withAllDay({ ...allDay('2026-12-30', '2026-12-30'), startTime: '15:00', endTime: '09:00' }, false), timed('2026-12-30', '15:00', '2026-12-30', '16:00'))
})

test('timedDateTime carries the picked zone; timesChanged sees date, time, all-day and zone', () => {
  assert.deepEqual(timedDateTime('2026-12-30', '14:00', NY), { dateTime: '2026-12-30T14:00:00', timeZone: NY })
  const a = { ...timed('2026-12-30', '10:00', '2026-12-30', '11:00'), timeZone: HCM }
  assert.equal(timesChanged(a, { ...a }), false)
  assert.equal(timesChanged(a, { ...a, timeZone: NY }), true, 'zone only (typed numbers kept)')
  assert.equal(timesChanged(a, { ...a, endTime: '12:00' }), true)
  assert.equal(timesChanged(a, { ...a, allDay: true }), true)
  assert.equal(timesChanged({ ...a, allDay: true }, { ...a, allDay: true, startTime: '08:00', timeZone: NY }), false, 'hidden times do not count')
})

// ── Time zones ───────────────────────────────────────────────────────────────
test('tzOffsetLabel at the event start (DST), tzPlace, filter', () => {
  const jan = new Date('2027-01-15T12:00:00Z')
  const jul = new Date('2027-07-15T12:00:00Z')
  assert.equal(tzOffsetLabel(HCM, jan), 'GMT+7')
  assert.equal(tzOffsetLabel('Asia/Kolkata', jan), 'GMT+5:30')
  assert.equal(tzOffsetLabel('Asia/Kathmandu', jan), 'GMT+5:45')
  assert.equal(tzOffsetLabel('America/Sao_Paulo', jan), 'GMT-3')
  assert.equal(tzOffsetLabel('Etc/GMT+5', jan), 'GMT-5')
  assert.equal(tzOffsetLabel('UTC', jan), 'GMT')
  assert.equal(tzOffsetLabel(NY, jan), 'GMT-5')
  assert.equal(tzOffsetLabel(NY, jul), 'GMT-4')
  assert.equal(tzOffsetLabel('Not/AZone', jan), '')
  assert.equal(tzPlace(HCM), 'Ho Chi Minh')
  assert.equal(tzPlace('America/Argentina/Buenos_Aires'), 'Buenos Aires')
  assert.equal(tzPlace('UTC'), 'UTC')
  const zones = [HCM, NY, 'America/New_Orleans', 'Europe/London']
  assert.deepEqual(filterTimeZones(zones, 'new york'), [NY])
  assert.deepEqual(filterTimeZones(zones, 'NEW_'), [NY, 'America/New_Orleans'])
  assert.deepEqual(filterTimeZones(zones, '  '), zones)
  assert.deepEqual(filterTimeZones(zones, 'tokyo'), [])
})

test('zonedInstant and the original-zone note', () => {
  assert.equal(zonedInstant('2026-12-30', '14:00', HCM).toISOString(), '2026-12-30T07:00:00.000Z')
  const start = new Date('2026-12-30T14:00:00Z')
  const end = new Date('2026-12-30T15:00:00Z')
  assert.deepEqual(originalZoneNote(NY, HCM, start, end), { start: '09:00', end: '10:00', place: 'New York', offset: 'GMT-5' })
  assert.equal(originalZoneNote(null, HCM, start, end), null)
  assert.equal(originalZoneNote('Asia/Bangkok', HCM, start, end), null, 'same offset: the times read the same')
})

// ── Form snapshot, guests, description, chips ────────────────────────────────
function snap(over = {}) {
  return {
    title: 'Sprint planning',
    calendar: 'a|work',
    ...timed('2026-12-30', '14:00', '2026-12-30', '15:00'),
    timeZone: HCM,
    recurrence: noRecurrence(),
    guests: ['dev1@company.com', 'qa@company.com'],
    guestDraft: '',
    meet: false,
    location: '',
    description: '',
    reminders: [],
    ...over,
  }
}

test('isDirty: each field counts; a change undone, guest order / case and hidden values do not', () => {
  const base = snap()
  assert.equal(isDirty(base, cloneSnapshot(base)), false)
  const changes = {
    title: 'x',
    calendar: 'a|home',
    allDay: true,
    startDate: '2026-12-31',
    startTime: '13:00',
    endDate: '2026-12-31',
    endTime: '16:00',
    timeZone: NY,
    recurrence: preset('weekly'),
    guests: ['dev1@company.com'],
    guestDraft: 'pm@',
    meet: true,
    location: 'Room 5',
    description: 'Agenda',
    reminders: [{ method: 'popup', minutes: 10 }],
  }
  for (const [field, value] of Object.entries(changes)) {
    assert.equal(isDirty(base, { ...base, [field]: value }), true, field)
  }
  const undone = cloneSnapshot(base)
  undone.title = 'changed'
  undone.title = base.title
  assert.equal(isDirty(base, undone), false, 'changed then changed back')
  assert.equal(isDirty(base, { ...base, guests: ['QA@company.com ', 'dev1@company.com'] }), false)
  assert.equal(isDirty(base, { ...base, guestDraft: '   ' }), false)
  assert.equal(isDirty({ ...base, allDay: true }, { ...base, allDay: true, startTime: '08:00' }), false)
  assert.equal(isDirty({ ...base, recurrence: preset('daily') }, { ...base, recurrence: { ...preset('daily'), days: ['MO'] } }), false)
})

test('guests: added once (case ignored), invalid refused, "new" against the opening list', () => {
  assert.deepEqual(addGuest(['a@x.com'], ' B@x.com '), ['a@x.com', 'B@x.com'])
  assert.deepEqual(addGuest(['a@x.com'], 'A@X.com'), ['a@x.com'])
  assert.deepEqual(addGuest(['a@x.com'], '  '), ['a@x.com'])
  assert.equal(addGuest([], 'not-an-email'), 'invalid')
  const initial = [{ email: 'Old@x.com' }, { email: 'room@resource.calendar.google.com' }]
  assert.equal(isNewGuest(initial, 'old@x.com'), false)
  assert.equal(isNewGuest(initial, 'new@x.com'), true)
  // A guest Google already had is never re-checked; a new bad one is.
  assert.equal(badNewGuest([{ email: 'odd address' }], ['odd address']), null)
  assert.equal(badNewGuest([], ['ok@x.com', 'bad']), 'bad')
})

test('descriptionPrefill: real tags become plain text; plain comparisons stay', () => {
  assert.deepEqual(descriptionPrefill('<b>Agenda</b><br>1. Demo'), { text: 'Agenda\n1. Demo', hadHtml: true })
  assert.deepEqual(descriptionPrefill('a < b and 5 > 3'), { text: 'a < b and 5 > 3', hadHtml: false })
  assert.deepEqual(descriptionPrefill(''), { text: '', hadHtml: false })
  assert.equal(descriptionPrefill('<a href="https://x.y">x</a>').hadHtml, true)
})

test('addChips: fields without a value or open row, in the drawing order; no repeat chip on an occurrence', () => {
  const empty = snap({ guests: [] })
  assert.deepEqual(addChips(empty, new Set(), false), ['guests', 'meet', 'recurrence', 'location', 'description', 'reminders'])
  assert.deepEqual(addChips(snap({ meet: true, recurrence: preset('weekly') }), new Set(), false), ['location', 'description', 'reminders'], 'the drawing')
  assert.deepEqual(addChips(empty, new Set(['location']), true), ['guests', 'meet', 'description', 'reminders'])
  const full = snap({ meet: true, recurrence: preset('daily'), location: 'x', description: 'y', reminders: [{ method: 'popup', minutes: 5 }] })
  assert.deepEqual(addChips(full, new Set(), false), [])
})

// ── Payload ──────────────────────────────────────────────────────────────────
const attendee = (email, over = {}) => ({
  email, display_name: null, response_status: 'accepted', organizer: false, is_self: false,
  optional: false, resource: false, comment: null, additional_guests: 0, ...over,
})
const INITIAL = {
  attendees: [attendee('dev1@company.com', { display_name: 'Dev One' }), attendee('qa@company.com', { response_status: 'tentative' })],
  reminders: { use_default: false, overrides: [{ method: 'popup', minutes: 10 }] },
}

function edit(change, { instance = false, base = snap({ reminders: [{ method: 'popup', minutes: 10 }], description: 'Agenda' }) } = {}) {
  const form = cloneSnapshot(base)
  change(form)
  return buildEventPayload({ mode: 'edit', baseline: base, form, initial: INITIAL, instance, meetRequestId: 'req-1' })
}

test('edit payload: a title-only save sends the title alone', () => {
  assert.deepEqual(edit(f => { f.title = 'New name' }), { summary: 'New name' })
})

test('edit payload: description only when changed, "" when cleared', () => {
  assert.deepEqual(edit(f => { f.description = 'Agenda v2' }), { summary: 'Sprint planning', description: 'Agenda v2' })
  assert.deepEqual(edit(f => { f.description = '' }), { summary: 'Sprint planning', description: '' })
})

test('edit payload: times only when changed, in the picked zone; all-day end exclusive', () => {
  assert.deepEqual(edit(f => { f.startTime = '16:00'; f.endTime = '17:00' }), {
    summary: 'Sprint planning',
    start: { dateTime: '2026-12-30T16:00:00', timeZone: HCM },
    end: { dateTime: '2026-12-30T17:00:00', timeZone: HCM },
  })
  assert.deepEqual(edit(f => { f.timeZone = NY }).start, { dateTime: '2026-12-30T14:00:00', timeZone: NY })
  assert.deepEqual(edit(f => { f.startTime = '16:00'; f.startTime = '14:00' }), { summary: 'Sprint planning' }, 'changed back')
  // The backend clears the other kind's keys (Google merges `start`); the editor sends dates only.
  assert.deepEqual(edit(f => Object.assign(f, withAllDay(f, true))), {
    summary: 'Sprint planning',
    start: { date: '2026-12-30' },
    end: { date: '2026-12-31' },
  })
})

test('edit payload: guests whole and kept with their fields when changed; [] when all removed', () => {
  assert.deepEqual(edit(f => { f.guests = [...f.guests, 'pm@company.com'] }).attendees, [
    { email: 'dev1@company.com', responseStatus: 'accepted', displayName: 'Dev One' },
    { email: 'qa@company.com', responseStatus: 'tentative' },
    { email: 'pm@company.com' },
  ])
  assert.deepEqual(edit(f => { f.guests = [] }).attendees, [])
  assert.equal(edit(f => { f.guests = ['QA@company.com', 'dev1@company.com'] }).attendees, undefined, 'same set')
})

test('edit payload: location, reminders, Meet only when changed', () => {
  assert.equal(edit(f => { f.location = 'Room 5' }).location, 'Room 5')
  assert.equal(edit(f => { f.location = '' }, { base: snap({ location: 'Room 5' }) }).location, '')
  assert.equal(edit(f => { f.title = 'x' }).location, undefined)
  assert.equal(edit(f => { f.title = 'x' }).reminders, undefined)
  assert.deepEqual(edit(f => { f.reminders = [] }).reminders, { useDefault: true, overrides: [] })
  assert.deepEqual(edit(f => { f.meet = true }).conferenceData, { createRequest: { requestId: 'req-1', conferenceSolutionKey: { type: 'hangoutsMeet' } } })
  assert.equal(edit(f => { f.title = 'x' }, { base: snap({ meet: true }) }).conferenceData, undefined, 'an existing Meet is not asked for again')
})

test('payload: a repeat rule on create or a single event; never on an occurrence', () => {
  assert.deepEqual(edit(f => { f.recurrence = preset('weekly') }).recurrence, ['RRULE:FREQ=WEEKLY;BYDAY=WE'])
  assert.equal(edit(f => { f.recurrence = preset('weekly') }, { instance: true }).recurrence, undefined)
  const base = snap({ guests: [], title: '' })
  const form = { ...cloneSnapshot(base), title: 'Standup', recurrence: preset('daily'), guests: ['a@x.com'] }
  assert.deepEqual(buildEventPayload({ mode: 'create', baseline: base, form, initial: { attendees: [], reminders: null }, instance: false, meetRequestId: 'r' }), {
    summary: 'Standup',
    start: { dateTime: '2026-12-30T14:00:00', timeZone: HCM },
    end: { dateTime: '2026-12-30T15:00:00', timeZone: HCM },
    attendees: [{ email: 'a@x.com' }],
    recurrence: ['RRULE:FREQ=DAILY'],
  })
})

test('sendUpdatesFor: the box decides; hidden (no guests) or off is nobody', () => {
  assert.equal(sendUpdatesFor(2, true), 'all')
  assert.equal(sendUpdatesFor(2, false), 'none')
  assert.equal(sendUpdatesFor(0, true), 'none')
})

test('saveSendUpdates: the click wins; untouched, an "all events" save of a date-only move mails nobody', () => {
  const people = { guests: ['dev1@company.com', 'qa@company.com'], attendees: ['dev1@company.com', 'qa@company.com'] }
  const before = writeSnapshot({ start: { dateTime: '2026-12-30T14:00:00', timeZone: HCM }, end: { dateTime: '2026-12-30T15:00:00', timeZone: HCM }, location: '' }, people, false)
  const moved = edit(f => { f.startDate = '2026-12-31'; f.endDate = '2026-12-31' }, { instance: true })
  assert.equal(saveSendUpdates(null, before, moved, people, false), 'all', 'this event: the date changed')
  const series = seriesPayload(before, moved, HCM)
  assert.deepEqual(series, { summary: 'Sprint planning' }, 'the series keeps its days')
  assert.equal(saveSendUpdates(null, before, series, people, false), 'none', 'all events: nothing that matters is sent')
  assert.equal(saveSendUpdates(true, before, series, people, false), 'all', 'the user ticked the box')
  assert.equal(saveSendUpdates(false, before, moved, people, false), 'none')
  assert.equal(saveSendUpdates(true, before, moved, { guests: [], attendees: [] }, false), 'none', 'nobody to mail')
})

test('the box default follows the rules for mailing guests (create on; edit on for time, guests, place, Meet)', () => {
  const people = { guests: ['dev1@company.com', 'qa@company.com'], attendees: ['dev1@company.com', 'qa@company.com'] }
  const base = snap({ reminders: [{ method: 'popup', minutes: 10 }] })
  const before = writeSnapshot({ start: { dateTime: '2026-12-30T14:00:00', timeZone: HCM }, end: { dateTime: '2026-12-30T15:00:00', timeZone: HCM }, location: '' }, people, false)
  const auto = (change, who = people) => defaultSendUpdates(before, writeSnapshot(edit(change, { base }), who, base.meet || false))
  assert.equal(auto(f => { f.title = 'x'; f.description = 'y' }), 'none', 'title and description only')
  assert.equal(auto(f => { f.reminders = [] }), 'none', 'reminders only')
  assert.equal(auto(f => { f.startTime = '15:00'; f.endTime = '16:00' }), 'all')
  assert.equal(auto(f => { f.location = 'Room 5' }), 'all')
  assert.equal(auto(f => { f.guests = ['dev1@company.com'] }, { guests: ['dev1@company.com'], attendees: ['dev1@company.com'] }), 'all')
  assert.equal(defaultSendUpdates(before, writeSnapshot(edit(f => { f.meet = true }, { base }), people, true)), 'all', 'Meet added')
  assert.equal(defaultSendUpdates(null, writeSnapshot({}, people, false)), 'all', 'create')
})

// ── Editor wiring (static: the repo has no mount tests) ─────────────────────
const editor = read('components/calendar/EventEditorModal.vue')
const script = editor.slice(0, editor.indexOf('</script>'))
const template = editor.slice(editor.indexOf('<template>'))

test('Esc, the X and Cancel go through requestClose, which asks only when the form changed', () => {
  assert.match(template, /<Modal\b[^>]*@close="requestClose"/)
  assert.match(template, /@click="requestClose">\{\{ t\('common\.cancel'\) \}\}/)
  const fn = script.slice(script.indexOf('async function requestClose'), script.indexOf('\n}\n', script.indexOf('async function requestClose')))
  assert.match(fn, /if \(!isDirty\(baseline, form\)\) \{\s*emit\('close'\)/)
  const ask = fn.slice(fn.indexOf('confirm({'), fn.indexOf('})') + 2)
  assert.doesNotMatch(ask, /title:/, 'the drawing has the question only')
  assert.match(ask, /message: t\('calendarEditor\.discard'\)/)
  assert.match(ask, /cancelLabel: t\('calendarEditor\.discardKeep'\)/)
  assert.match(ask, /confirmLabel: t\('calendarEditor\.discardConfirm'\)/)
  assert.match(ask, /focusCancel: true/)
  // A save closes on its own, without asking.
  assert.doesNotMatch(script.slice(script.indexOf('async function submit')), /requestClose\(/)
})

test('the baseline is taken when the form opens, before a quick-create title', () => {
  const reset = script.slice(script.indexOf('function reset()'), script.indexOf('\n}\n', script.indexOf('function reset()')))
  const title = reset.indexOf('if (props.defaultTitle) form.title = props.defaultTitle')
  assert.ok(title > 0 && reset.lastIndexOf('baseline = cloneSnapshot(form)') < title)
  assert.match(reset, /descriptionPrefill\(ev\.description \?\? ''\)/)
  assert.match(reset, /quickCreateDefaultCalendar\(writable, lastCalendar\(\), store\.accounts\)/)
  assert.match(reset, /rangeFields\(quickCreateRange\(props\.defaultStart\)\)/, 'a one-hour default set on the clock (DST)')
  assert.doesNotMatch(script, /60 \* 60 \* 1000|getTime\(\) \+ 3600/)
})

test('a save asks the scope first, then sends the box value; only a create remembers the calendar', () => {
  const fn = script.slice(script.indexOf('async function submit'), script.indexOf('\n}\n', script.indexOf('async function submit')))
  const ask = fn.indexOf('const choice = await askScope()')
  assert.ok(ask > 0 && ask < fn.indexOf('submitting.value = true') && ask < fn.indexOf('store.'), 'asked before anything is sent')
  assert.match(fn, /if \(!choice\) return\n/)
  assert.match(fn, /const sendUpdates = saveSendUpdates\(sendTouched\.value \? sendChoice\.value : null, before, payload, people\(\), form\.meet\)/)
  const remember = fn.indexOf("if (props.mode === 'create') void rememberCalendar(form.calendar)")
  assert.ok(remember > fn.indexOf('await store.createEvent'), 'after the create succeeded')
  const store = read('composables/useLastCalendar.ts')
  assert.match(store, /await invoke\('update_setting', \{ key: LAST_CALENDAR_SETTING, value: key \}\)/)
  assert.match(store, /console\.warn\('\[calendar\] could not remember the last calendar', e\)/)
})

test('the editor layout: rows on value, chips, email box only with guests, split pickers', () => {
  assert.match(template, /<Input\s+ref="titleEl"[^>]*:placeholder="t\('calendarEditor\.titlePlaceholder'\)"/)
  assert.match(script, /void nextTick\(\(\) => titleEl\.value\?\.\$el\?\.focus\(\)\)/)
  assert.match(template, /<label v-if="guestCount > 0" :for="sendId"/)
  assert.match(template, /<RecurrencePicker\b/)
  assert.match(template, /<TimeZoneSelect v-if="!form\.allDay"/)
  assert.match(template, /v-if="!instance && rowShown\('recurrence'\)"/)
  assert.match(template, /<AppSelect\s+v-model="form\.calendar"[\s\S]*?:disabled="isEdit"/)
  assert.match(template, /v-for="f in chips"/)
  assert.doesNotMatch(editor, /moreOptions|Thêm tuỳ chọn|holdHours/)
  const vi = JSON.parse(read('i18n/locales/vi/calendarEditor.json'))
  assert.equal(vi.discard, 'Bỏ các thay đổi vừa sửa?')
  assert.equal(vi.rec.weekly.replace('{weekday}', vi.weekdays.WE), 'Hằng tuần vào thứ Tư')
})

test('a save adds the typed guest first and stays open on a bad one', () => {
  const fn = script.slice(script.indexOf('async function submit'), script.indexOf('\n}\n', script.indexOf('async function submit')))
  const draft = fn.indexOf('if (form.guestDraft.trim()) {')
  assert.ok(draft > 0 && draft < fn.indexOf('await askScope()') && draft < fn.indexOf('payloadFor('), 'before the scope and the payload')
  assert.match(fn, /if \(next === 'invalid'\) \{\s*draftError\.value = true\s*return\s*\}/)
  assert.match(script, /const badGuest = draftError\.value \? form\.guestDraft\.trim\(\) : badNewGuest\(initial\.attendees, form\.guests\)/)
  assert.match(script, /watch\(\(\) => form\.guestDraft, \(\) => \{ draftError\.value = false \}\)/)
})

test('a raw rule turns the weekday and end choices off', () => {
  const rp = read('components/calendar/RecurrencePicker.vue')
  assert.match(rp, /const rawRule = computed\(\(\) => props\.modelValue\.raw\.trim\(\) !== ''\)/)
  // 7 weekday buttons (one v-for), 3 radios, the count and the end date.
  assert.equal((rp.match(/:disabled="rawRule"/g) ?? []).length, 6)
})

test('the zone list closes on Esc or a click elsewhere before the editor does', () => {
  const tz = read('components/calendar/TimeZoneSelect.vue')
  assert.match(tz, /useEscapeClose\(picking\)/)
  assert.match(tz, /onClickOutside\(pickerEl, \(\) => \{ picking\.value = false \}, \{ ignore: \['\[data-app-select-dropdown\]'\] \}\)/)
  assert.match(tz, /:aria-label="t\('calendarEditor\.tzFilter'\)"/)
  assert.match(tz, /:aria-label="t\('calendarEditor\.tzSelect'\)"/)
})

test('calendarEditor.json has the same keys in en and vi', () => {
  const keys = (o, p = '') => Object.entries(o).flatMap(([k, v]) => (typeof v === 'object' ? keys(v, `${p}${k}.`) : [`${p}${k}`])).sort()
  const en = JSON.parse(read('i18n/locales/en/calendarEditor.json'))
  const vi = JSON.parse(read('i18n/locales/vi/calendarEditor.json'))
  assert.deepEqual(keys(vi), keys(en))
  // Every key is used by the editor or its two parts (chips and weekdays through a template key).
  const src = editor + read('components/calendar/RecurrencePicker.vue') + read('components/calendar/TimeZoneSelect.vue')
  for (const k of keys(en)) {
    const used = src.includes(`'calendarEditor.${k}'`) || /^(chips|weekdays)\./.test(k)
    assert.ok(used, k)
  }
})
