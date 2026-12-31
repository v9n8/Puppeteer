// AG-35: a stray click on the dimmed overlay must not discard a half-typed
// Calendar event; Esc, the X and Cancel still close the editor.
// AG-41: every field of the Calendar, MCP and Servers forms has an accessible
// name (screen readers read the label, not "edit text").
// AG-79: the Schedules form selects read their field name, not the value.
// A control that is the only one of a FormField (not `group`) is named by the field label instead.
// Static checks: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/calendarEditorA11y.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

test('the event editor ignores overlay clicks but still closes on Esc, X and Cancel', () => {
  const src = read('components/calendar/EventEditorModal.vue')
  const modal = src.match(/<Modal\b[^>]*>/)?.[0] ?? ''
  assert.match(modal, /:dismiss-on-overlay="false"/, 'a stray click outside does not dismiss')
  // Through requestClose: it closes at once, or asks first when the form changed.
  assert.match(modal, /@close="requestClose"/, 'Esc and the X still close')
  assert.match(src, /@click="requestClose">\{\{ t\('common\.cancel'\) \}\}/, 'Cancel still closes')
})

const FORMS = [
  ['components/calendar/EventEditorModal.vue', 2, 2],
  ['components/mcp/McpServerDetail.vue', 1, 0],
  ['components/servers/ServerConfigForm.vue', 0, 0],
]
const template = (src) => src.slice(src.indexOf('<template>'))

// The tag at `at` is the only control of a single-control FormField: the nearest FormField opened
// before it is still open and is not a `group`.
function inSingleField(tpl, at) {
  const open = tpl.lastIndexOf('<FormField', at)
  if (open === -1 || tpl.lastIndexOf('</FormField>', at) > open) return false
  return !/\sgroup\b/.test(tpl.slice(open, tpl.indexOf('>', open)))
}

test('every AppSelect and DatePicker in the forms carries an aria-label or a FormField label', () => {
  for (const [path, selects, pickers] of FORMS) {
    const tpl = template(read(path))
    const tags = (name) => [...tpl.matchAll(new RegExp(`<${name}\\b[^>]*>`, 'g'))]
    assert.equal(tags('AppSelect').length, selects, `${path}: AppSelect count`)
    assert.equal(tags('DatePicker').length, pickers, `${path}: DatePicker count`)
    for (const m of [...tags('AppSelect'), ...tags('DatePicker')]) {
      const named = /\s:?aria-label=/.test(m[0]) || inSingleField(tpl, m.index)
      assert.ok(named, `${path}: ${m[0].slice(0, 40)} has aria-label or a FormField label`)
    }
  }
})

test('the event editor names every field: its own aria-label, or a label pointing at its checkbox', () => {
  for (const path of ['EventEditorModal', 'RecurrencePicker', 'TimeZoneSelect'].map((n) => `components/calendar/${n}.vue`)) {
    const tpl = template(read(path))
    for (const m of tpl.matchAll(/<(Input|Textarea|AppSelect|DatePicker|TimePicker)\b[^>]*>/g)) {
      assert.match(m[0], /\s:aria-label=/, `${path}: ${m[0].slice(0, 50)} has aria-label`)
    }
    for (const label of tpl.match(/<label\b[\s\S]*?<\/label>/g) ?? []) {
      const forAttr = label.match(/^<label\b(?:[^>"]|"[^"]*")*\s:for="([^"]+)"/)?.[1]
      const named = forAttr ? new RegExp(`<Checkbox\\b[^>]*\\s:id="${forAttr}"`).test(label) : /<input\b[^>]*type="radio"/.test(label)
      assert.ok(named, `${path}: ${label.slice(0, 60)} wraps its field`)
    }
  }
})

test('every field of the forms is named: by its FormField, its own aria-label, or a label that wraps it', () => {
  for (const [path] of FORMS.filter(([p]) => !p.includes('EventEditorModal'))) {
    const tpl = template(read(path))
    const labels = tpl.match(/<label\b[\s\S]*?<\/label>/g) ?? []
    for (const label of labels) {
      assert.match(label, /<(Input|Textarea|input)\b/, `${path}: ${label.slice(0, 60)} wraps a field`)
    }
    const fields = [...tpl.matchAll(/<(Input|Textarea)\b[^>]*>/g)]
    assert.ok(fields.length > 0, `${path}: has fields`)
    for (const m of fields) {
      const named = /\s:?aria-label=/.test(m[0]) || inSingleField(tpl, m.index) || labels.some((l) => l.includes(m[0]))
      assert.ok(named, `${path}: ${m[0].slice(0, 40)} is named`)
    }
  }
})

// The Schedules drawer's form: What + When hold its fields; engine and mode are radios (schedulesUi.test.mjs).
const scheduleForm = () =>
  template(read('components/schedules/ScheduleWhatSection.vue')) + template(read('components/schedules/ScheduleWhenSection.vue'))

test('the Schedules form selects carry the field name and the weekday labels point at their box', () => {
  const tpl = scheduleForm()
  const selects = tpl.match(/<AppSelect\b[^>]*>/g) ?? []
  assert.equal(selects.length, 3, 'project, interval unit, missed-slot policy')
  // A select alone in a FormField is named by its label; the unit, beside N in a group, by its own aria-label.
  const framed = tpl.match(/<FormField :label="t\('schedules\.[\w.]+'\)"[^>]*>\s*<AppSelect\b/g) ?? []
  assert.equal(framed.length, 2, 'project and missed-slot policy sit alone in a FormField')
  const own = selects.filter((s) => /\s:aria-label="t\('schedules\.when\.unitLabel'\)"/.test(s))
  assert.equal(own.length, 1, 'the unit select names itself')
  const day = tpl.match(/<label v-for="d in WEEK"[\s\S]*?<\/label>/)?.[0] ?? ''
  const forAttr = day.match(/^<label\b[^>]*\s:for="([^"]+)"/)?.[1]
  assert.ok(forAttr, 'the weekday label has :for')
  assert.match(day, new RegExp(`<Checkbox\\b[^>]*\\s:id="${forAttr.replace(/[$()`{}]/g, '\\$&')}"`), 'the Checkbox id matches')
})

test('the Schedules form shows its one error under the field it belongs to', () => {
  const tpl = scheduleForm()
  assert.doesNotMatch(tpl, /<p v-if="invalidField"/, 'no shared error line under the form')
  for (const field of ['name', 'prompt', 'project', 'every_minutes', 'anchor', 'time', 'weekdays', 'once_at', 'once_past']) {
    assert.match(tpl, new RegExp(`<FormField\\b[^>]*:error="[^"]*fieldError\\('${field}'\\)`), field)
  }
  for (const lang of ['en', 'vi']) {
    const msgs = JSON.parse(read(`i18n/locales/${lang}/schedules.json`))
    assert.ok(msgs.field.weekdays?.trim(), `${lang} schedules.field.weekdays`)
  }
})
