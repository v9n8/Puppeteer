// Unit tests for lib/calendarMeeting.ts (meeting note template + composer text of a Calendar event).
// Run: node --test src/lib/__tests__/calendarMeeting.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { meetingDateText, meetingGuests, meetingNoteDraft, meetingSessionText } from '../calendarMeeting.ts'

const labels = { noTitle: '(No title)', time: 'Time', guests: 'Guests', meet: 'Google Meet' }

const full = {
  title: 'Sprint planning',
  dateText: '30/12/2026',
  whenText: 'Wed 30/12, 10:00 – 11:00',
  guests: ['An', 'binh@example.com'],
  meetLink: 'https://meet.google.com/abc-defg-hij',
  description: 'Agenda:<br>1. Demo<br>2. Plan',
}

test('meetingNoteDraft builds the title and every content line', () => {
  assert.deepEqual(meetingNoteDraft(full, labels), {
    title: 'Sprint planning · 30/12/2026',
    content: [
      'Time: Wed 30/12, 10:00 – 11:00',
      'Guests: An, binh@example.com',
      'Google Meet: https://meet.google.com/abc-defg-hij',
      '',
      'Agenda:\n1. Demo\n2. Plan',
    ].join('\n'),
  })
})

test('meetingNoteDraft leaves out the parts without a value, with no stray blank line', () => {
  const bare = { ...full, guests: [], meetLink: null, description: null }
  assert.equal(meetingNoteDraft(bare, labels).content, 'Time: Wed 30/12, 10:00 – 11:00')
  const onlyDescription = { ...bare, whenText: '', description: '<p>Notes</p>' }
  assert.equal(meetingNoteDraft(onlyDescription, labels).content, 'Notes')
  const nothing = { ...bare, whenText: ' ', meetLink: ' ', description: '<br>' }
  assert.equal(meetingNoteDraft(nothing, labels).content, '')
})

test('meetingNoteDraft turns an HTML description into plain text', () => {
  const html = { ...full, guests: [], meetLink: null, whenText: '', description: '<ul><li>a &amp; b</li></ul>' }
  assert.equal(meetingNoteDraft(html, labels).content, '• a & b')
})

test('meetingNoteDraft names an untitled event with the fallback', () => {
  assert.equal(meetingNoteDraft({ ...full, title: '  ' }, labels).title, '(No title) · 30/12/2026')
})

test('meetingGuests keeps Google order, prefers the display name and skips rooms', () => {
  const guests = meetingGuests([
    { email: 'an@example.com', display_name: 'An' },
    { email: 'room@resource.calendar.google.com', display_name: 'Room 1', resource: true },
    { email: 'binh@example.com', display_name: null },
    { email: 'chi@example.com', display_name: ' ', resource: false },
  ])
  assert.deepEqual(guests, ['An', 'binh@example.com', 'chi@example.com'])
  assert.deepEqual(meetingGuests([]), [])
})

test('meetingDateText reads an all-day date as that day, in any time zone', () => {
  // `new Date('2026-12-30')` is UTC midnight: the day before west of Greenwich.
  const tz = process.env.TZ
  try {
    for (const zone of ['America/Los_Angeles', 'Asia/Ho_Chi_Minh', 'UTC']) {
      process.env.TZ = zone
      const allDay = { start: '2026-12-30', end: '2026-12-31', all_day: true }
      assert.equal(meetingDateText(allDay), '30/12/2026', zone)
      const timed = { start: '2026-12-30T10:00:00', end: '2026-12-30T11:00:00', all_day: false }
      assert.equal(meetingDateText(timed), '30/12/2026', zone)
    }
  } finally {
    if (tz === undefined) delete process.env.TZ
    else process.env.TZ = tz
  }
})

test('meetingSessionText starts with the reference and adds the request only when asked', () => {
  const p = {
    reference: '[Note] Sprint planning · 30/12/2026 (id: n-1)',
    context: 'Meeting “Sprint planning”, Wed 30/12, 10:00 – 11:00.',
    prepare: false,
    prepareRequest: 'Help me prepare for this meeting.',
  }
  assert.deepEqual(meetingSessionText(p).split('\n'), [p.reference, p.context])
  assert.deepEqual(meetingSessionText({ ...p, prepare: true }).split('\n'), [
    p.reference,
    p.context,
    p.prepareRequest,
  ])
})
