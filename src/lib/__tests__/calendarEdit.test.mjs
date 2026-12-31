// Unit tests for lib/calendarEdit.ts: an event edit must not drop guests or
// reminders on Google (PATCH replaces arrays), plus static checks that the
// editor uses it (the repo has no component-mount tests).
// Run: node --test src/lib/__tests__/calendarEdit.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  attendeeEmails,
  reminderRows,
  attendeesPatch,
  remindersPatch,
  guestAndReminderPatch,
} from '../calendarEdit.ts'

const guest = (email, over = {}) => ({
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

const eight = [
  guest('me@x.com', { display_name: 'Me', response_status: 'accepted', organizer: true, is_self: true }),
  guest('b@x.com', { response_status: 'declined', optional: true, comment: 'Away', additional_guests: 2 }),
  guest('Room@resource.calendar.google.com', { response_status: 'accepted', resource: true }),
  guest('d@x.com', { response_status: 'tentative' }),
  guest('e@x.com'),
  guest('f@x.com', { response_status: 'accepted' }),
  guest('g@x.com'),
  guest('h@x.com'),
]
const emails = attendeeEmails(eight)

// ── Guests ───────────────────────────────────────────────────────────────────
test('prefill lists every guest email', () => {
  assert.equal(emails.length, 8)
  assert.equal(emails[2], 'Room@resource.calendar.google.com')
})

test('an unchanged guest list is not sent, whatever the case, spaces or order', () => {
  assert.equal(attendeesPatch(eight, emails), undefined)
  assert.equal(attendeesPatch(eight, [...emails].reverse().map(e => ` ${e.toUpperCase()} `)), undefined)
})

test('adding one guest to eight sends all nine, the old ones whole', () => {
  const sent = attendeesPatch(eight, [...emails, 'new@x.com'])
  assert.equal(sent.length, 9)
  assert.deepEqual(sent[0], { email: 'me@x.com', displayName: 'Me', responseStatus: 'accepted', organizer: true })
  assert.deepEqual(sent[1], {
    email: 'b@x.com',
    responseStatus: 'declined',
    optional: true,
    comment: 'Away',
    additionalGuests: 2,
  })
  assert.deepEqual(sent[2], { email: 'Room@resource.calendar.google.com', responseStatus: 'accepted', resource: true })
  assert.deepEqual(sent[3], { email: 'd@x.com', responseStatus: 'tentative' })
  assert.deepEqual(sent[8], { email: 'new@x.com' })
})

test('a kept guest goes out with its original email, not the typed text', () => {
  const sent = attendeesPatch(eight, ['  ROOM@Resource.Calendar.Google.com ', 'new@x.com'])
  assert.deepEqual(sent, [
    { email: 'Room@resource.calendar.google.com', responseStatus: 'accepted', resource: true },
    { email: 'new@x.com' },
  ])
})

test('removing one guest sends the other seven whole', () => {
  const sent = attendeesPatch(eight, emails.filter(e => e !== 'd@x.com'))
  assert.equal(sent.length, 7)
  assert.ok(!sent.some(a => a.email === 'd@x.com'))
  assert.equal(sent[1].responseStatus, 'declined')
})

test('removing every guest sends an empty list', () => {
  assert.deepEqual(attendeesPatch(eight, []), [])
})

test('a guest typed twice is sent once', () => {
  assert.deepEqual(attendeesPatch([], ['a@x.com', 'A@X.com ']), [{ email: 'a@x.com' }])
})

test('create mode: no guests sends nothing, guests send bare emails', () => {
  assert.equal(attendeesPatch([], []), undefined)
  assert.deepEqual(attendeesPatch([], ['a@x.com', 'b@x.com']), [{ email: 'a@x.com' }, { email: 'b@x.com' }])
})

// ── Reminders ────────────────────────────────────────────────────────────────
const custom = { use_default: false, overrides: [{ method: 'popup', minutes: 10 }, { method: 'email', minutes: 60 }] }

test('prefill: default reminders show no rows, custom ones show a copy', () => {
  assert.deepEqual(reminderRows(null), [])
  assert.deepEqual(reminderRows({ use_default: true, overrides: [] }), [])
  const rows = reminderRows(custom)
  assert.deepEqual(rows, custom.overrides)
  rows[0].minutes = 5
  assert.equal(custom.overrides[0].minutes, 10, 'editing a row leaves the event untouched')
})

test('unchanged reminders are not sent', () => {
  assert.equal(remindersPatch({ use_default: true, overrides: [] }, []), undefined)
  assert.equal(remindersPatch({ use_default: false, overrides: [] }, []), undefined, 'an event with no reminders')
  assert.equal(remindersPatch(custom, [...custom.overrides].reverse()), undefined)
  const twice = { use_default: false, overrides: [{ method: 'popup', minutes: 10 }, { method: 'email', minutes: 5 }, { method: 'popup', minutes: 10 }] }
  assert.equal(remindersPatch(twice, [twice.overrides[2], twice.overrides[1], twice.overrides[0]]), undefined)
})

test('a changed or added reminder sends every row', () => {
  assert.deepEqual(remindersPatch(custom, [{ method: 'popup', minutes: 15 }, custom.overrides[1]]), {
    useDefault: false,
    overrides: [{ method: 'popup', minutes: 15 }, { method: 'email', minutes: 60 }],
  })
  assert.deepEqual(remindersPatch({ use_default: true, overrides: [] }, [{ method: 'popup', minutes: 10 }]), {
    useDefault: false,
    overrides: [{ method: 'popup', minutes: 10 }],
  })
})

test('clearing every reminder goes back to the default ones', () => {
  assert.deepEqual(remindersPatch(custom, []), { useDefault: true, overrides: [] })
})

test('create mode: rows are sent, no rows sends nothing', () => {
  assert.equal(remindersPatch(null, []), undefined)
  assert.deepEqual(remindersPatch(null, [{ method: 'email', minutes: 30 }]), {
    useDefault: false,
    overrides: [{ method: 'email', minutes: 30 }],
  })
})

// ── Payload ──────────────────────────────────────────────────────────────────
test('a title-only edit has neither attendees nor reminders in the payload', () => {
  const initial = { attendees: eight, reminders: custom }
  const part = guestAndReminderPatch(initial, attendeeEmails(eight), reminderRows(custom))
  assert.deepEqual(Object.keys(part), [])
  const payload = { summary: 'New title', ...part }
  assert.ok(!('attendees' in payload) && !('reminders' in payload))
})

test('a guest-only edit has attendees but no reminders', () => {
  const part = guestAndReminderPatch({ attendees: eight, reminders: custom }, [...emails, 'n@x.com'], reminderRows(custom))
  assert.deepEqual(Object.keys(part), ['attendees'])
})

// ── Editor wiring ────────────────────────────────────────────────────────────
test('the editor prefills from the event and diffs against it', () => {
  const src = readFileSync(new URL('../../components/calendar/EventEditorModal.vue', import.meta.url), 'utf8')
  assert.match(src, /initial = \{ attendees: ev\.attendees, reminders: ev\.reminders \}/)
  assert.match(src, /form\.guests = attendeeEmails\(ev\.attendees\)/)
  assert.match(src, /form\.reminders = reminderRows\(ev\.reminders\)/)
  assert.match(src, /buildEventPayload\(\{ mode: props\.mode, baseline, form, initial,/)
  // The payload builder diffs guests and reminders against what Google had.
  const lib = readFileSync(new URL('../calendarEditor.ts', import.meta.url), 'utf8')
  assert.match(lib, /guestAndReminderPatch\(i\.initial, form\.guests, form\.reminders\)/)
  assert.doesNotMatch(src + lib, /\.map\(email => \(\{ email \}\)\)/, 'no longer bare emails only')
})
