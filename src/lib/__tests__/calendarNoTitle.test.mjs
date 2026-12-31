// A Google event without a title comes back with an empty `title`; every place that shows it
// fills in the translated placeholder, and the reminder notification is translated too.
// Source checks on the components (the wiring, not the rendered tree) plus the en / vi strings.
// Run: node --test src/lib/__tests__/calendarNoTitle.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const SRC = fileURLToPath(new URL('../../', import.meta.url))

// Comments removed, so a commented-out line cannot satisfy a check.
const strip = (text) =>
  text
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
const read = (path) => strip(readFileSync(join(SRC, path), 'utf8'))

function sourceFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((d) => {
    const path = join(dir, d.name)
    if (d.isDirectory()) return d.name === '__tests__' ? [] : sourceFiles(path)
    return /\.(vue|ts)$/.test(d.name) ? [path] : []
  })
}

test('no English "(no title)" placeholder is left in the UI code', () => {
  const hits = sourceFiles(SRC).filter((f) => readFileSync(f, 'utf8').includes('(no title)'))
  assert.deepEqual(hits, [])
})

test('every place that shows an event title falls back to calendar.noTitle', () => {
  for (const path of [
    'components/calendar/CalendarMonthGrid.vue',
    'components/calendar/CalendarWeekGrid.vue',
    'components/calendar/EventScopeDialog.vue',
    'components/calendar/EventPanel.vue',
    'components/calendar/TodayPanel.vue',
    'components/calendar/CalendarNextCard.vue',
    'components/calendar/DayEventsModal.vue',
    'components/CalendarReminder.vue',
  ]) {
    assert.match(read(path), /t\('calendar\.noTitle'\)/, path)
  }
  assert.match(
    read('components/calendar/EventScopeDialog.vue'),
    /deleteTitle', \{ name: props\.event\?\.title \|\| t\('calendar\.noTitle'\) \}/,
  )
  assert.match(read('components/calendar/EventPanel.vue'), /store\.translated\(event\.title\) \|\| t\('calendar\.noTitle'\)/)
  assert.match(read('components/calendar/DayEventsModal.vue'), /store\.translated\(ev\.title\) \|\| t\('calendar\.noTitle'\)/)
})

test('the edit form keeps an empty title empty', () => {
  assert.match(read('components/calendar/EventEditorModal.vue'), /form\.title = ev\.title\b(?! ===)/)
})

test('the reminder notification is translated', () => {
  const src = read('components/CalendarReminder.vue')
  assert.match(src, /useI18n\(\)/)
  assert.doesNotMatch(src, /'starting now'|'Event'|starts in/)
  assert.match(src, /t\('calendarReminders\.startingNow'\)/)
  assert.match(src, /t\('calendarReminders\.startsIn', \{ n \}, n\)/)
})

test('save / delete failures show a coded backend error in the UI language', () => {
  for (const [path, key] of [
    ['components/calendar/EventEditorModal.vue', 'calendar.editor.saveFailed'],
    ['views/CalendarView.vue', 'calendar.view.deleteFailed'],
  ]) {
    const src = read(path)
    assert.match(src, /const msg = backendErrorText\(e, t\)\n/, path)
    assert.match(src, new RegExp(`t\\('${key.replace(/\./g, '\\.')}', \\{ msg \\}\\)`), path)
    // The raw text is only the toast's second line, and only when it differs from the sentence.
    assert.match(src, /msg === String\(e\) \? undefined : String\(e\)/, path)
    assert.match(src, /import \{ backendErrorText \} from '@\/lib\/backendError'/, path)
  }
})

test('en and vi carry the placeholder and the reminder strings', () => {
  for (const lang of ['en', 'vi']) {
    const cal = JSON.parse(readFileSync(join(SRC, `i18n/locales/${lang}/calendar.json`), 'utf8'))
    assert.ok(cal.noTitle, `${lang} noTitle`)
    const rem = JSON.parse(readFileSync(join(SRC, `i18n/locales/${lang}/calendarReminders.json`), 'utf8'))
    assert.ok(rem.startingNow, `${lang} calendarReminders.startingNow`)
    const forms = String(rem.startsIn ?? '').split(' | ')
    assert.equal(forms.length, 2, `${lang} calendarReminders.startsIn has two plural forms`)
    for (const form of forms) assert.match(form, /\{n\}/, `${lang} calendarReminders.startsIn`)
  }
})
