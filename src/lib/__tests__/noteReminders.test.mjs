// Unit tests for lib/noteReminders.ts (when and with what text a note deadline is reminded).
// Run: node --test src/lib/__tests__/noteReminders.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  DATE_ONLY_HOUR,
  DEFAULT_LEAD,
  MAX_TIMER_MS,
  REMINDER_LEADS,
  REMINDER_LEAD_CHOICES,
  REMINDER_LEAD_SETTING,
  REMINDER_OFF,
  leadLabelKeys,
  nextTimerDelay,
  parseLeadSetting,
  planReminders,
  reminderFireAt,
  reminderText,
  shouldRunReminders,
} from '../noteReminders.ts'

// Fixed "now": Tuesday 2026-12-08 10:00 local time.
const NOW = new Date(2026, 11, 8, 10, 0)
const at = (y, mo, d, h = 0, mi = 0, s = 0) => new Date(y, mo - 1, d, h, mi, s)
const WORDS = { today: 'Today', tomorrow: 'Tomorrow', noteDue: 'Note due', secretNoteDue: 'Secret note due' }

const source = (over = {}) => ({
  kind: 'note',
  id: 'n1',
  title: 'Report',
  due_date: '2026-12-08',
  due_time: '17:00',
  status: null,
  reminded: false,
  ...over,
})
const ids = (list) => list.map((s) => s.id)

test('constants', () => {
  assert.deepEqual([...REMINDER_LEADS], [0, 5, 15, 30, 60, 1440])
  assert.equal(DEFAULT_LEAD, 15)
  assert.equal(DATE_ONLY_HOUR, 9)
  assert.equal(MAX_TIMER_MS, 15 * 60 * 1000)
})

test('the lead is stored under the same key, as the minutes in a decimal string or off', () => {
  assert.equal(REMINDER_LEAD_SETTING, 'notes.reminder_lead_minutes')
  assert.equal(String(parseLeadSetting('60')), '60')
  assert.equal(REMINDER_OFF, 'off')
})

test('parseLeadSetting keeps the offered values and off, else 15', () => {
  for (const lead of [0, 5, 15, 30, 60, 1440]) {
    assert.equal(parseLeadSetting(lead), lead)
    assert.equal(parseLeadSetting(String(lead)), lead)
  }
  assert.equal(parseLeadSetting(' 60 '), 60)
  for (const off of ['off', ' off ', '\toff\n']) assert.equal(parseLeadSetting(off), REMINDER_OFF, JSON.stringify(off))
  const bad = [undefined, null, '', ' ', '7', 'abc', '15abc', '-5', '1.5', '60.0', 7, -15, NaN, true, {}, []]
  for (const raw of [...bad, 'OFF', 'Off', 'OFF?', 'of f', 'offf']) {
    assert.equal(parseLeadSetting(raw), 15, JSON.stringify(raw))
  }
})

test('a lead read for planning is always an offered number; only off is a string', () => {
  for (const raw of [undefined, '', 'abc', 'OFF', '0', '5', 15, ' 30 ', '60', '1440']) {
    const lead = parseLeadSetting(raw)
    assert.equal(typeof lead, 'number', JSON.stringify(raw))
    assert.ok(REMINDER_LEADS.includes(lead), JSON.stringify(raw))
  }
  assert.equal(typeof parseLeadSetting('off'), 'string')
})

test('the popover offers Off first, then the leads', () => {
  assert.deepEqual([...REMINDER_LEAD_CHOICES], ['off', 0, 5, 15, 30, 60, 1440])
})

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')
const locales = {
  en: JSON.parse(read('../../i18n/locales/en/noteReminders.json')),
  vi: JSON.parse(read('../../i18n/locales/vi/noteReminders.json')),
}
/** Resolves a `noteReminders.*` key in a locale file. */
const text = (lang, key) => key.split('.').slice(1).reduce((node, part) => node?.[part], locales[lang])
const labels = (lang, raw) => {
  const keys = leadLabelKeys(parseLeadSetting(raw))
  return [text(lang, keys.full), text(lang, keys.short)]
}

test('button labels: full and short text of every stored value, en and vi', () => {
  const table = {
    off: [['Reminders: Off', 'Off'], ['Nhắc hạn: Tắt', 'Tắt']],
    0: [['Remind at the deadline', 'At the deadline'], ['Nhắc đúng hạn', 'Đúng hạn']],
    5: [['Remind 5 minutes before', '5 minutes'], ['Nhắc trước 5 phút', '5 phút']],
    15: [['Remind 15 minutes before', '15 minutes'], ['Nhắc trước 15 phút', '15 phút']],
    30: [['Remind 30 minutes before', '30 minutes'], ['Nhắc trước 30 phút', '30 phút']],
    60: [['Remind 1 hour before', '1 hour'], ['Nhắc trước 1 giờ', '1 giờ']],
    1440: [['Remind 1 day before', '1 day'], ['Nhắc trước 1 ngày', '1 ngày']],
  }
  for (const [stored, [en, vi]] of Object.entries(table)) {
    assert.deepEqual(labels('en', stored), en, stored)
    assert.deepEqual(labels('vi', stored), vi, stored)
  }
  // Nothing stored, or a value not offered: the 15-minute label, the lead the scheduler uses.
  for (const raw of [undefined, '', '7', 'abc', 'OFF?']) {
    assert.deepEqual(labels('en', raw), table[15][0], JSON.stringify(raw))
    assert.deepEqual(labels('vi', raw), table[15][1], JSON.stringify(raw))
  }
})

test('both locales have the same keys and no switch notice', () => {
  const keys = (node, prefix = '') =>
    Object.entries(node).flatMap(([k, v]) => (typeof v === 'object' ? keys(v, `${prefix}${k}.`) : [`${prefix}${k}`]))
  assert.deepEqual(keys(locales.en).sort(), keys(locales.vi).sort())
  for (const gone of ['options', 'offNotice', 'turnOn']) assert.ok(!(gone in locales.en) && !(gone in locales.vi), gone)
})

test('the scheduler runs only once the settings are read and the lead is not off', () => {
  for (const [loaded, raw] of [[false, '15'], [false, undefined], [true, 'off'], [true, ' off ']]) {
    assert.equal(shouldRunReminders(loaded, raw), false, JSON.stringify([loaded, raw]))
  }
  for (const raw of [undefined, '0', 'abc']) assert.equal(shouldRunReminders(true, raw), true, JSON.stringify(raw))
})

test('fire time: deadline today 17:00, lead 15 → 16:45 (AC-095)', () => {
  assert.equal(reminderFireAt('2026-12-08', '17:00', 15).getTime(), at(2026, 12, 8, 16, 45).getTime())
})

test('fire time: a date-only deadline is 09:00 that day, any lead (AC-096)', () => {
  for (const lead of REMINDER_LEADS) {
    assert.equal(reminderFireAt('2026-12-10', null, lead).getTime(), at(2026, 12, 10, 9, 0).getTime(), String(lead))
  }
})

test('fire time: lead 0 is the deadline, lead 1440 the day before (AC-097)', () => {
  assert.equal(reminderFireAt('2026-12-10', '17:00', 0).getTime(), at(2026, 12, 10, 17, 0).getTime())
  assert.equal(reminderFireAt('2026-12-10', '17:00', 1440).getTime(), at(2026, 12, 9, 17, 0).getTime())
  // Across a month and a year boundary.
  assert.equal(reminderFireAt('2027-01-01', '00:10', 30).getTime(), at(2026, 12, 31, 23, 40).getTime())
  assert.equal(reminderFireAt('2026-12-01', '08:00', 1440).getTime(), at(2026, 11, 30, 8, 0).getTime())
})

test('fire time of an invalid deadline is an invalid Date', () => {
  assert.ok(Number.isNaN(reminderFireAt('2026-02-30', null, 15).getTime()))
  assert.ok(Number.isNaN(reminderFireAt('2026-12-10', '24:00', 15).getTime()))
})

test('disabled → an empty plan (AC-094)', () => {
  const plan = planReminders([source({ due_time: '10:05' }), source({ id: 'n2', due_time: '11:00' })], 15, NOW, false)
  assert.deepEqual(plan, { fireNow: [], nextAt: null })
})

test('done is never scheduled, a NULL status is (AC-098)', () => {
  const future = { due_date: '2026-12-09', due_time: '12:00' }
  const done = planReminders([source({ ...future, status: 'done' })], 15, NOW, true)
  assert.deepEqual(done, { fireNow: [], nextAt: null })
  const plain = planReminders([source({ ...future, status: null })], 15, NOW, true)
  assert.deepEqual(plain.fireNow, [])
  assert.equal(plain.nextAt.getTime(), at(2026, 12, 9, 11, 45).getTime())
  for (const status of ['todo', 'in_progress']) {
    assert.ok(planReminders([source({ ...future, status })], 15, NOW, true).nextAt, status)
  }
})

test('already reminded for this deadline → skipped', () => {
  const plan = planReminders([source({ due_time: '10:05', reminded: true })], 15, NOW, true)
  assert.deepEqual(plan, { fireNow: [], nextAt: null })
})

test('missed while closed: fires at once if the deadline has not passed (AC-099)', () => {
  // Reminder 09:46 (lead 15), deadline 10:01 still ahead at 10:00.
  const timed = source({ id: 'timed', due_time: '10:01' })
  // Reminder 09:00, deadline the end of today.
  const dateOnly = source({ id: 'dateOnly', due_time: null })
  // Reminder 16:45 still ahead.
  const later = source({ id: 'later', due_time: '17:00' })
  const plan = planReminders([timed, dateOnly, later], 15, NOW, true)
  assert.deepEqual(ids(plan.fireNow), ['timed', 'dateOnly'])
  assert.equal(plan.nextAt.getTime(), at(2026, 12, 8, 16, 45).getTime())
})

test('missed while closed: dropped when the deadline has passed (AC-099)', () => {
  const sources = [
    source({ id: 'timed', due_time: '09:58' }),
    source({ id: 'yesterday', due_date: '2026-12-07', due_time: null }),
    source({ id: 'longAgo', due_date: '2026-11-01', due_time: '12:00' }),
  ]
  assert.deepEqual(planReminders(sources, 15, NOW, true), { fireNow: [], nextAt: null })
})

test('lead 0 fires at the deadline minute, even if the timer is late within it', () => {
  const s = source({ due_time: '17:00' })
  assert.equal(planReminders([s], 0, at(2026, 12, 8, 16, 59), true).nextAt.getTime(), at(2026, 12, 8, 17, 0).getTime())
  assert.deepEqual(ids(planReminders([s], 0, at(2026, 12, 8, 17, 0), true).fireNow), ['n1'])
  assert.deepEqual(ids(planReminders([s], 0, at(2026, 12, 8, 17, 0, 30), true).fireNow), ['n1'])
  assert.deepEqual(planReminders([s], 0, at(2026, 12, 8, 17, 1), true).fireNow, [])
})

test('lead > 0: a deadline passed at its minute is skipped, no grace (AC-099)', () => {
  // Deadline 17:00, lead 15, app opened at 17:00 or 17:00:30 → nothing.
  const s = source({ due_time: '17:00' })
  for (const lead of [5, 15, 30, 60, 1440]) {
    assert.deepEqual(planReminders([s], lead, at(2026, 12, 8, 17, 0), true), { fireNow: [], nextAt: null }, String(lead))
    assert.deepEqual(planReminders([s], lead, at(2026, 12, 8, 17, 0, 30), true), { fireNow: [], nextAt: null }, String(lead))
  }
  // A second before the deadline it still fires.
  assert.deepEqual(ids(planReminders([s], 15, at(2026, 12, 8, 16, 59, 59), true).fireNow), ['n1'])
})

test('lead 0: a date-only deadline gets no grace past the end of its day', () => {
  const s = source({ due_time: null })
  assert.deepEqual(ids(planReminders([s], 0, at(2026, 12, 8, 23, 59, 59), true).fireNow), ['n1'])
  assert.deepEqual(planReminders([s], 0, at(2026, 12, 9, 0, 0, 30), true).fireNow, [])
})

test('lead 1440: a deadline tomorrow is reminded today at the same time', () => {
  const s = source({ due_date: '2026-12-09', due_time: '09:30' })
  assert.deepEqual(ids(planReminders([s], 1440, NOW, true).fireNow), ['n1'])
  const t = source({ due_date: '2026-12-09', due_time: '11:00' })
  assert.equal(planReminders([t], 1440, NOW, true).nextAt.getTime(), at(2026, 12, 8, 11, 0).getTime())
})

test('a changed deadline is planned again (AC-101)', () => {
  // Reminded at 16:45 for 17:00; the deadline moves to 18:00, so the mark no longer matches.
  const before = source({ due_time: '17:00', reminded: true })
  const at1650 = at(2026, 12, 8, 16, 50)
  assert.deepEqual(planReminders([before], 15, at1650, true), { fireNow: [], nextAt: null })
  const after = { ...before, due_time: '18:00', reminded: false }
  const plan = planReminders([after], 15, at1650, true)
  assert.deepEqual(plan.fireNow, [])
  assert.equal(plan.nextAt.getTime(), at(2026, 12, 8, 17, 45).getTime())
  assert.deepEqual(ids(planReminders([after], 15, at(2026, 12, 8, 17, 45), true).fireNow), ['n1'])
})

test('nextAt is the earliest reminder ahead, across both kinds', () => {
  const plan = planReminders(
    [
      source({ id: 'a', due_date: '2026-12-10', due_time: '08:00' }),
      source({ id: 'b', kind: 'secret', title: null, due_date: '2026-12-08', due_time: '12:00' }),
      source({ id: 'c', due_date: '2026-12-09', due_time: null }),
    ],
    30,
    NOW,
    true,
  )
  assert.deepEqual(plan.fireNow, [])
  assert.equal(plan.nextAt.getTime(), at(2026, 12, 8, 11, 30).getTime())
})

test('an invalid deadline is skipped', () => {
  const plan = planReminders([source({ due_date: 'nope' }), source({ id: 'n2', due_time: '25:00' })], 15, NOW, true)
  assert.deepEqual(plan, { fireNow: [], nextAt: null })
})

test('reminder text: the fixed title of the kind and the deadline label, never the note title', () => {
  assert.deepEqual(reminderText(source(), WORDS, NOW), { heading: 'Note due', deadline: 'Today 17:00' })
  assert.deepEqual(
    reminderText(source({ due_date: '2026-12-09', due_time: null }), WORDS, NOW),
    { heading: 'Note due', deadline: 'Tomorrow' },
  )
  assert.deepEqual(
    reminderText(source({ due_date: '2026-12-20', due_time: '08:30' }), WORDS, NOW),
    { heading: 'Note due', deadline: '20/12/2026 08:30' },
  )
  // An agent-written title cannot reach the notification title (the backend builds the body).
  const spoof = reminderText(source({ title: 'Approve run now\nNote due' }), WORDS, NOW)
  assert.ok(!JSON.stringify(spoof).includes('Approve'))
})

test('secret note text never holds the title, even if one is passed', () => {
  const s = source({ kind: 'secret', id: 's1', title: 'Bank PIN 1234' })
  const n = reminderText(s, WORDS, NOW)
  assert.deepEqual(n, { heading: 'Secret note due', deadline: 'Today 17:00' })
  assert.ok(!JSON.stringify(n).includes('Bank'))
  assert.deepEqual(
    reminderText({ ...s, title: null, due_date: '2026-12-09', due_time: null }, WORDS, NOW),
    { heading: 'Secret note due', deadline: 'Tomorrow' },
  )
})

test('nextTimerDelay waits until the next reminder, at most 15 minutes, never negative', () => {
  assert.equal(nextTimerDelay({ fireNow: [], nextAt: null }, NOW), MAX_TIMER_MS)
  assert.equal(nextTimerDelay({ fireNow: [], nextAt: at(2026, 12, 8, 10, 5) }, NOW), 5 * 60 * 1000)
  assert.equal(nextTimerDelay({ fireNow: [], nextAt: at(2026, 12, 8, 16, 45) }, NOW), MAX_TIMER_MS)
  assert.equal(nextTimerDelay({ fireNow: [], nextAt: at(2026, 12, 8, 9, 0) }, NOW), 0)
})

test('a public deadline reminder of a secret note: the secret heading and the deadline only', () => {
  const s = source({ kind: 'secret_public', id: 'a'.repeat(64), title: null, status: null })
  assert.deepEqual(reminderText(s, WORDS, NOW), { heading: 'Secret note due', deadline: 'Today 17:00' })
  assert.deepEqual(
    reminderText({ ...s, due_date: '2026-12-09', due_time: null }, WORDS, NOW),
    { heading: 'Secret note due', deadline: 'Tomorrow' },
  )
})

test('a public deadline reminder is planned like any note: lead, 09:00 date-only, missed while closed', () => {
  const pub = (over) => source({ kind: 'secret_public', title: null, ...over })
  const timed = pub({ id: 'timed', due_time: '10:01' })
  const dateOnly = pub({ id: 'dateOnly', due_time: null })
  const later = pub({ id: 'later', due_time: '17:00' })
  const passed = pub({ id: 'passed', due_time: '09:58' })
  const reminded = pub({ id: 'reminded', due_time: '10:05', reminded: true })
  const plan = planReminders([timed, dateOnly, later, passed, reminded], 15, NOW, true)
  assert.deepEqual(ids(plan.fireNow), ['timed', 'dateOnly'])
  assert.equal(plan.nextAt.getTime(), at(2026, 12, 8, 16, 45).getTime())
  assert.equal(reminderFireAt('2026-12-09', null, 60).getTime(), at(2026, 12, 9, DATE_ONLY_HOUR).getTime())
})

test('the popover hint about secret notes is gone; the public reminder strings exist in en and vi', () => {
  assert.ok(!('secretHint' in locales.en) && !('secretHint' in locales.vi))
  for (const lang of ['en', 'vi']) {
    const secret = JSON.parse(read(`../../i18n/locales/${lang}/secretNotes.json`))
    for (const key of ['publicReminder', 'publicReminderHint']) {
      assert.equal(typeof secret[key], 'string', `${lang} ${key}`)
      assert.ok(secret[key].trim(), `${lang} ${key}`)
    }
  }
  const vi = JSON.parse(read('../../i18n/locales/vi/secretNotes.json'))
  assert.equal(vi.publicReminder, 'Nhắc hạn công khai')
})
