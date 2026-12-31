// Unit tests for lib/calendarPanel.ts (the Calendar screen's right panel: Today, an
// event's detail, open / closed per window, the narrow window's drawer), plus source
// checks on the wiring the repo cannot mount (no component-mount tests here).
// Run: node --test src/lib/__tests__/calendarPanel.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  PANEL_OPEN_KEY, escapeGoesBack, eventKey, eventWhen, guestParts, guestRows, guestSummary, hasGuests, hasMeet,
  nextTodayList, nextUp, originalTime, panelMenuItems, panelView, readPanelOpen, reselect, todayInBounds, todayRows,
  writePanelOpen,
} from '../calendarPanel.ts'

const d = (y, m, day, h = 0, min = 0, s = 0) => new Date(y, m - 1, day, h, min, s, 0)
const timed = (title, s, e, extra = {}) => ({
  title, start: s.toISOString(), end: e.toISOString(), all_day: false, self_response: null,
  recurring_event_id: null, location: null, calendar_summary: 'Work', ...extra,
})
const allDay = (title, s, eExcl, extra = {}) => ({
  title, start: s, end: eExcl, all_day: true, self_response: null,
  recurring_event_id: null, location: null, calendar_summary: 'Holidays', ...extra,
})
const guest = (email, response_status, extra = {}) => ({
  email, display_name: null, response_status, organizer: false, is_self: false, resource: false, ...extra,
})
const NOW = d(2026, 12, 30, 15, 52)

// ── AC-002: Today or the detail, open / closed ─────────────────────────────

test('panelView: Today or the detail while open, nothing while closed; the narrow window lists, then opens the drawer', () => {
  assert.equal(panelView(false, false, true), 'today')
  assert.equal(panelView(true, false, true), 'event')
  assert.equal(panelView(true, false, false), 'hidden')
  assert.equal(panelView(false, false, false), 'hidden')
  assert.equal(panelView(true, true, true), 'drawer')
  assert.equal(panelView(false, true, true), 'list')
  // The stored open / closed state does not matter in a narrow window.
  assert.equal(panelView(true, true, false), 'drawer')
  assert.equal(panelView(false, true, false), 'list')
})

test('readPanelOpen: open unless stored closed; missing, garbage or refusing storage keeps it open', () => {
  const store = (v) => ({ getItem: (k) => (k === PANEL_OPEN_KEY ? v : null) })
  assert.equal(PANEL_OPEN_KEY, 'puppeteer.calendar.panelOpen')
  assert.equal(readPanelOpen(store(null)), true)
  assert.equal(readPanelOpen(store('1')), true)
  assert.equal(readPanelOpen(store('0')), false)
  assert.equal(readPanelOpen(store('false')), true)
  assert.equal(readPanelOpen(store('')), true)
  assert.equal(readPanelOpen(null), true)
  assert.equal(readPanelOpen({ getItem: () => { throw new Error('denied') } }), true)
})

test('writePanelOpen: "1" / "0"; false (no throw) when there is no storage or it refuses', () => {
  const writes = []
  const store = { setItem: (k, v) => writes.push([k, v]) }
  assert.equal(writePanelOpen(store, true), true)
  assert.equal(writePanelOpen(store, false), true)
  assert.deepEqual(writes, [[PANEL_OPEN_KEY, '1'], [PANEL_OPEN_KEY, '0']])
  assert.equal(writePanelOpen(null, true), false)
  assert.equal(writePanelOpen({ setItem: () => { throw new Error('quota') } }, false), false)
})

test('escapeGoesBack: only from a docked detail with no dialog over it', () => {
  assert.equal(escapeGoesBack({ hasSelection: true, narrow: false, modalOpen: false }), true)
  assert.equal(escapeGoesBack({ hasSelection: false, narrow: false, modalOpen: false }), false)
  assert.equal(escapeGoesBack({ hasSelection: true, narrow: false, modalOpen: true }), false)
  // The narrow drawer closes on its own Esc.
  assert.equal(escapeGoesBack({ hasSelection: true, narrow: true, modalOpen: false }), false)
})

test('reselect: the fresh copy of the picked event after a reload, the old one when it left the list', () => {
  const old = { account_id: 'a', calendar_id: 'c', id: 'e1', self_response: 'needsAction' }
  const fresh = { ...old, self_response: 'accepted' }
  const sameIdOtherCalendar = { ...old, calendar_id: 'c2', self_response: 'declined' }
  assert.equal(reselect(old, [sameIdOtherCalendar, fresh]), fresh)
  assert.equal(reselect(old, [sameIdOtherCalendar]), old)
  assert.equal(reselect(null, [fresh]), null)
  assert.equal(eventKey(old), 'a|c|e1')
})

// ── AC-001: guest line ─────────────────────────────────────────────────────

const FIVE = [
  guest('me@x.com', 'accepted', { is_self: true, organizer: true }),
  guest('an@x.com', 'accepted', { display_name: 'An' }),
  guest('binh@x.com', 'accepted', { display_name: '  ' }),
  guest('chi@x.com', 'needsAction', { display_name: 'Chi' }),
  guest('dung@x.com', 'declined', { display_name: 'Dũng' }),
  guest('room-1@resource.calendar.google.com', 'accepted', { resource: true, display_name: 'Phòng 1' }),
]

test('guestSummary counts people by answer, me included, rooms left out', () => {
  assert.deepEqual(guestSummary(FIVE), { total: 5, accepted: 3, tentative: 0, needsAction: 1, declined: 1 })
  assert.deepEqual(guestSummary([]), { total: 0, accepted: 0, tentative: 0, needsAction: 0, declined: 0 })
  // An answer Google may add later reads as "not answered".
  assert.deepEqual(guestSummary([guest('x@x.com', 'weird')]), { total: 1, accepted: 0, tentative: 0, needsAction: 1, declined: 0 })
})

test('guestParts names answers with a count, in the order yes · maybe · not answered · no', () => {
  assert.deepEqual(guestParts(guestSummary(FIVE)), [
    { status: 'accepted', n: 3 }, { status: 'needsAction', n: 1 }, { status: 'declined', n: 1 },
  ])
  assert.deepEqual(guestParts(guestSummary([guest('a@x', 'declined'), guest('b@x', 'tentative')])), [
    { status: 'tentative', n: 1 }, { status: 'declined', n: 1 },
  ])
})

test('hasGuests: someone besides me; me alone, or me with a room, is no guest list', () => {
  assert.equal(hasGuests(FIVE), true)
  assert.equal(hasGuests([]), false)
  assert.equal(hasGuests([FIVE[0]]), false)
  assert.equal(hasGuests([FIVE[0], FIVE[5]]), false)
  assert.equal(hasGuests([FIVE[5]]), false)
})

test('guestRows: Google order, rooms left out, the name falls back to the email', () => {
  const rows = guestRows(FIVE)
  assert.deepEqual(rows.map((r) => r.name), ['me@x.com', 'An', 'binh@x.com', 'Chi', 'Dũng'])
  assert.deepEqual(rows[0], { email: 'me@x.com', name: 'me@x.com', isSelf: true, organizer: true, status: 'accepted' })
  assert.equal(rows[3].status, 'needsAction')
  assert.equal(rows[4].status, 'declined')
  // Two guests with the same name stay two rows, told apart by email.
  const twins = guestRows([guest('a1@x', 'accepted', { display_name: 'An' }), guest('a2@x', 'accepted', { display_name: 'An' })])
  assert.deepEqual(twins.map((r) => r.email), ['a1@x', 'a2@x'])
})

// ── AC-001: the "Next" card ────────────────────────────────────────────────

test('nextUp picks the earliest timed event still to start today; skips ongoing, past, all-day, declined, tomorrow', () => {
  const events = [
    timed('Ongoing', d(2026, 12, 30, 15, 30), d(2026, 12, 30, 16, 30)),
    timed('Past', d(2026, 12, 30, 9), d(2026, 12, 30, 9, 15)),
    allDay('Holiday', '2026-12-30', '2026-12-31'),
    timed('Declined', d(2026, 12, 30, 15, 55), d(2026, 12, 30, 16), { self_response: 'declined' }),
    timed('Later', d(2026, 12, 30, 18), d(2026, 12, 30, 19)),
    timed('1:1 với tech lead', d(2026, 12, 30, 16), d(2026, 12, 30, 16, 30), { self_response: 'tentative' }),
    timed('Tomorrow', d(2026, 12, 31, 8), d(2026, 12, 31, 9)),
  ]
  const n = nextUp(events, NOW)
  assert.equal(n.event.title, '1:1 với tech lead')
  assert.equal(n.minutes, 8)
  assert.equal(nextUp([], NOW), null)
  assert.equal(nextUp(events.filter((e) => !['1:1 với tech lead', 'Later'].includes(e.title)), NOW), null)
})

test('nextUp boundaries: start == now is not next, 30 s ahead is "1 min", ties by title', () => {
  const at = d(2026, 12, 30, 16)
  assert.equal(nextUp([timed('Now', at, d(2026, 12, 30, 17))], at), null)
  assert.equal(nextUp([timed('Soon', d(2026, 12, 30, 16, 0, 30), d(2026, 12, 30, 17))], at).minutes, 1)
  assert.equal(nextUp([timed('Hour', d(2026, 12, 30, 17), d(2026, 12, 30, 18))], at).minutes, 60)
  const tie = nextUp([timed('B', d(2026, 12, 30, 17), d(2026, 12, 30, 18)), timed('A', d(2026, 12, 30, 17), d(2026, 12, 30, 18))], at)
  assert.equal(tie.event.title, 'A')
  // 23:30 with only tomorrow left: no card.
  assert.equal(nextUp([timed('Tomorrow', d(2026, 12, 31, 0, 0), d(2026, 12, 31, 1))], d(2026, 12, 30, 23, 30)), null)
})

// ── Today's list ───────────────────────────────────────────────────────────

test('todayRows: today only, all-day first then by start, with past and ongoing flags', () => {
  const rows = todayRows([
    timed('Sprint planning', d(2026, 12, 30, 13, 30), d(2026, 12, 30, 16)),
    timed('Daily standup', d(2026, 12, 30, 9), d(2026, 12, 30, 9, 15)),
    allDay('Release freeze', '2026-12-29', '2027-01-02'),
    allDay('Yesterday only', '2026-12-29', '2026-12-30'),
    timed('Late', d(2026, 12, 29, 22), d(2026, 12, 30, 1)),
    timed('Ends at midnight', d(2026, 12, 29, 22), d(2026, 12, 30, 0)),
    timed('Tomorrow', d(2026, 12, 31, 9), d(2026, 12, 31, 10)),
    timed('1:1', d(2026, 12, 30, 16), d(2026, 12, 30, 16, 30)),
  ], NOW)
  assert.deepEqual(rows.map((r) => [r.event.title, r.past, r.ongoing]), [
    ['Release freeze', false, false],
    ['Late', true, false],
    ['Daily standup', true, false],
    ['Sprint planning', false, true],
    ['1:1', false, false],
  ])
  assert.deepEqual(todayRows([], NOW), [])
})

test('todayInBounds: the grid holds today when today\'s midnight is in [start, end)', () => {
  const week = { start: d(2026, 12, 28), end: d(2027, 1, 4) }
  assert.equal(todayInBounds(NOW, week), true)
  assert.equal(todayInBounds(d(2027, 1, 4, 0, 30), week), false)
  assert.equal(todayInBounds(d(2026, 12, 28, 0, 0), week), true)
  assert.equal(todayInBounds(d(2026, 12, 27, 23, 59), week), false)
})

test('nextTodayList: an account that went offline keeps its last events for today; another day does not', () => {
  const DAY = d(2026, 12, 30).getTime()
  const a1 = { account_id: 'a', id: 'standup' }
  const b1 = { account_id: 'b', id: 'review' }
  const first = nextTodayList(null, { events: [a1, b1], errors: [] }, DAY, 1000)
  assert.deepEqual(first, { events: [a1, b1], errors: [], ts: 1000, day: DAY })
  // Wi-Fi drops: the command answers with an error row, not a throw.
  const offline = nextTodayList(first, { events: [], errors: [{ account_id: 'a', code: 'network' }, { account_id: 'b', code: 'network' }] }, DAY, 2000)
  assert.deepEqual(offline.events.map((e) => e.id).sort(), ['review', 'standup'])
  assert.equal(offline.ts, 1000)
  // `a` still offline on the next answer: still kept (a kept account counts as loaded fine);
  // `b` is back and has nothing today any more.
  const again = nextTodayList(offline, { events: [], errors: [{ account_id: 'a', code: 'network' }] }, DAY, 3000)
  assert.deepEqual(again.events.map((e) => e.id), ['standup'])
  // A refused account (auth) is not kept: its events are gone, as on the grid.
  const auth = nextTodayList(first, { events: [b1], errors: [{ account_id: 'a', code: 'auth' }] }, DAY, 4000)
  assert.deepEqual(auth.events, [b1])
  // Midnight: yesterday's list is not carried into today.
  const tomorrow = nextTodayList(first, { events: [], errors: [{ account_id: 'a', code: 'network' }] }, DAY + 86_400_000, 5000)
  assert.deepEqual(tomorrow.events, [])
})

// ── The detail's lines ─────────────────────────────────────────────────────

test('hasMeet and the ⋯ rows', () => {
  for (const link of [null, '', '   ']) assert.equal(hasMeet({ meet_link: link }), false)
  assert.equal(hasMeet({ meet_link: 'https://meet.google.com/abc' }), true)
  const link = 'https://www.google.com/calendar/event?eid=x'
  assert.deepEqual(panelMenuItems({ html_link: link }, true), ['delete', 'openInGoogle', 'copyLink'])
  assert.deepEqual(panelMenuItems({ html_link: link }, false), ['openInGoogle', 'copyLink'])
  assert.deepEqual(panelMenuItems({ html_link: null }, true), ['delete'])
  assert.deepEqual(panelMenuItems({ html_link: null }, false), [])
})

test('eventWhen: one day with times, one day all day, or a span', () => {
  const w = eventWhen(timed('x', d(2026, 12, 30, 13, 30), d(2026, 12, 30, 14, 30)))
  assert.deepEqual({ ...w, day: w.day.getDate() }, { kind: 'timed', day: 30, start: '13:30', end: '14:30' })
  const tillMidnight = eventWhen(timed('x', d(2026, 12, 30, 22), d(2026, 12, 31, 0)))
  assert.deepEqual([tillMidnight.kind, tillMidnight.start, tillMidnight.end], ['timed', '22:00', '00:00'])
  const one = eventWhen(allDay('x', '2027-01-01', '2027-01-02'))
  assert.deepEqual([one.kind, one.day.getDate()], ['allDay', 1])
  const span = eventWhen(allDay('x', '2026-12-30', '2027-01-02'))
  assert.deepEqual([span.kind, span.from.getDate(), span.to.getDate(), span.fromTime], ['span', 30, 1, null])
  const night = eventWhen(timed('x', d(2026, 12, 30, 22), d(2026, 12, 31, 1)))
  assert.deepEqual([night.kind, night.fromTime, night.toTime, night.to.getDate()], ['span', '22:00', '01:00', 31])
})

test('originalTime: the event\'s own times only when its zone is at another offset', () => {
  const ev = {
    start: '2026-12-30T14:00:00Z', end: '2026-12-30T15:00:00Z', all_day: false, time_zone: 'America/New_York',
  }
  assert.deepEqual(originalTime(ev, 'Asia/Ho_Chi_Minh'), { start: '09:00', end: '10:00', offset: 'GMT-5' })
  assert.equal(originalTime(ev, 'America/New_York'), null)
  // Same offset, other city: nothing to add.
  assert.equal(originalTime(ev, 'America/Toronto'), null)
  assert.equal(originalTime({ ...ev, time_zone: null }, 'Asia/Ho_Chi_Minh'), null)
  assert.equal(originalTime({ ...ev, time_zone: 'Not/AZone' }, 'Asia/Ho_Chi_Minh'), null)
  assert.equal(originalTime({ ...ev, all_day: true, start: '2026-12-30', end: '2026-12-31' }, 'Asia/Ho_Chi_Minh'), null)
  // Summer in New York (DST): the offset of the event's own date.
  const july = { ...ev, start: '2027-07-01T13:00:00Z', end: '2027-07-01T14:00:00Z' }
  assert.deepEqual(originalTime(july, 'Asia/Ho_Chi_Minh'), { start: '09:00', end: '10:00', offset: 'GMT-4' })
})

// ── Wiring (source checks) ─────────────────────────────────────────────────

const SRC = fileURLToPath(new URL('../../', import.meta.url))
const strip = (text) =>
  text.replace(/<!--[\s\S]*?-->/g, '').replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '')
const read = (p) => strip(readFileSync(join(SRC, p), 'utf8'))

function sourceFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = join(dir, e.name)
    if (e.isDirectory()) return e.name === '__tests__' ? [] : sourceFiles(p)
    return /\.(vue|ts)$/.test(e.name) ? [p] : []
  })
}

test('the old detail drawer is gone and nothing imports it', () => {
  assert.equal(existsSync(join(SRC, 'components/calendar/EventDetailDrawer.vue')), false)
  const hits = sourceFiles(SRC).filter((f) => readFileSync(f, 'utf8').includes('EventDetailDrawer'))
  assert.deepEqual(hits, [])
})

test('EventPanel keeps what the drawer had: RSVP, snooze, translation, links, attachments, account link', () => {
  const src = read('components/calendar/EventPanel.vue')
  assert.match(src, /<div v-if="canEdit && showsRsvp\(event\)"[^>]*>\s*<EventRsvpRow :event="event" \/>/)
  assert.match(src, /store\.snoozeReminder\(event\)/)
  assert.match(src, /reminderKey\(props\.event\) === store\.reminderOpenedKey/)
  assert.match(src, /onBeforeUnmount\(\(\) => store\.clearReminderOpened\(\)\)/)
  assert.match(src, /translateText\(base, props\.targetLang\)/)
  assert.match(src, /descSegments/)
  assert.match(src, /event\.attachments/)
  assert.match(src, /import \{ stripHtml, withAuthUser \} from '@\/lib\/calendarText'/)
  assert.doesNotMatch(src, /function withAuthUser/)
  // One primary button: Meet, only with a link.
  assert.match(src, /<Button\s+v-if="hasMeet\(event\)"\s+variant="primary"/)
  assert.equal(src.match(/variant="primary"/g).length, 1)
})

test('EventPanel re-translates on another event, text or language, not on a fresh copy of the same event', () => {
  const src = read('components/calendar/EventPanel.vue')
  assert.match(src, /const descSource = \(\) => `\$\{eventKey\(props\.event\)\}\\n\$\{props\.event\.description \?\? ''\}`/)
  assert.match(src, /\[\(\) => store\.autoTranslate, descSource, \(\) => props\.targetLang\]/)
  assert.doesNotMatch(src, /\(\) => props\.event\]/)
})

test('the guest line is a button that says whether its list is open', () => {
  const src = read('components/calendar/EventPanel.vue')
  const btn = src.match(/<button[^>]*:aria-expanded="guestsOpen"[^>]*>/)
  assert.ok(btn, 'guest button with :aria-expanded')
  assert.match(btn[0], /:aria-controls="guestsOpen \? guestListId : undefined"/)
  assert.match(src, /<ul v-if="guestsOpen" :id="guestListId"/)
})

test('the view: panel toggle is pressed while open, Esc goes back through escapeGoesBack, narrow drawer named', () => {
  const src = read('views/CalendarView.vue')
  assert.match(src, /:aria-pressed="panelOpen"/)
  assert.match(src, /:aria-label="t\('calendarPanel\.toggle'\)"/)
  assert.match(src, /if \(action === 'back'\) return goBack\(\)/)
  assert.match(src, /escapeGoesBack\(\{ hasSelection: !!selected\.value, narrow: store\.narrow, modalOpen: hasOpenModal\(\) \}\)/)
  assert.match(src, /<Drawer\s[^>]*:aria-label="t\('calendar\.view\.eventDetails'\)"/)
  // Picking an event while the panel is closed opens it.
  assert.match(src, /if \(!store\.narrow && !panelOpen\.value\) setPanelOpen\(true\)/)
  // The picked event is refreshed from the grid's events and from today's own list.
  assert.match(src, /reselect\(selected\.value, \[\.\.\.events, \.\.\.today\]\)/)
  assert.match(src, /watch\(\[\(\) => store\.events, todayEvents\]/)
  // An unused Esc is left alone.
  assert.match(src, /detailOpen\.value\) return action === 'back' \? false : undefined/)
  // MergeBackButton stays mounted in a narrow window: the "Open windows" overlay calls it.
  assert.match(src, /<MergeBackButton v-if="standalone" v-show="!store\.narrow" ref="mergeBack"/)
})

test('icon-only buttons of the panel, the Next card and the ⋯ menus have a name and a tooltip', () => {
  for (const f of ['EventPanel.vue', 'TodayPanel.vue', 'CalendarMoreMenu.vue']) {
    const src = read(`components/calendar/${f}`)
    const icons = [...src.matchAll(/<Button\b[^>]*size="icon(?:-sm)?"[^>]*>/g)].map((m) => m[0])
    assert.ok(icons.length > 0, f)
    for (const b of icons) {
      assert.match(b, /:aria-label=/, `${f}: ${b}`)
      assert.match(b, /:title=/, `${f}: ${b}`)
    }
  }
})

test('en and vi carry the same calendarPanel keys', () => {
  const keys = (o, p = '') => Object.entries(o).flatMap(([k, v]) => (typeof v === 'object' ? keys(v, `${p}${k}.`) : [`${p}${k}`]))
  const en = JSON.parse(readFileSync(join(SRC, 'i18n/locales/en/calendarPanel.json'), 'utf8'))
  const vi = JSON.parse(readFileSync(join(SRC, 'i18n/locales/vi/calendarPanel.json'), 'utf8'))
  assert.deepEqual(keys(vi).sort(), keys(en).sort())
  assert.equal(vi.emptyToday, 'Hôm nay không có sự kiện')
  assert.equal(vi.next.inMinutes, 'Tiếp theo · sau {n} phút')
})
