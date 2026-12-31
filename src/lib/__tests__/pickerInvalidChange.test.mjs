// A date or time picker keeps its last good value while its typed text is impossible, so a form
// that saves the v-model would save that old value. The pickers tell an opted-in caller through
// `invalidChange`, and the Calendar event editor blocks Save on it; callers that do not listen
// (the note deadline, the stats ranges) behave as before. A real date outside DatePicker's
// `min` / `max` has its own message and is re-checked when the bounds move; both pickers announce
// their error through a polite live region (spec D-4), like FormField.
// Static checks: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/pickerInvalidChange.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const template = (src) => src.slice(src.indexOf('<template>'))
const script = (src) => src.slice(0, src.indexOf('<template>'))
const tags = (tpl, name) => tpl.match(new RegExp(`<${name}\\b[^>]*>`, 'g')) ?? []

const PICKERS = {
  TimePicker: { path: 'components/ui/TimePicker.vue', commit: 'commitDraft', args: 'invalid: boolean', emitted: 'v', cleared: 'false' },
  // DatePicker also says why: a flagged text that parses failed only its bounds.
  DatePicker: {
    path: 'components/ui/DatePicker.vue', commit: 'commitText',
    args: 'invalid: boolean, outOfRange: boolean', emitted: 'v, v && !!typed\\.value', cleared: 'false, false',
  },
}

for (const [name, { path, commit, args, emitted, cleared }] of Object.entries(PICKERS)) {
  test(`${name} reports its parse error to the caller and clears it on unmount`, () => {
    const src = script(read(path))
    assert.ok(src.includes(`defineEmits<{ 'update:modelValue': [value: string]; invalidChange: [${args}] }>()`))
    // Sync, so the caller's flag lands inside the blur that failed the commit (before Save's click).
    assert.match(src, new RegExp(`watch\\(invalid, \\(v\\) => emit\\('invalidChange', ${emitted}\\), \\{ flush: 'sync' \\}\\)`))
    assert.match(src, new RegExp(`onBeforeUnmount\\(\\(\\) => \\{\\s*if \\(invalid\\.value\\) emit\\('invalidChange', ${cleared}\\)\\s*\\}\\)`))
    assert.equal((src.match(/emit\('invalidChange'/g) ?? []).length, 2, 'only the watch and the unmount emit it')
    // A failed commit still keeps the stored value: it only marks the field.
    const body = src.slice(src.indexOf(`function ${commit}()`), src.indexOf('\n}\n', src.indexOf(`function ${commit}()`)))
    assert.match(body, /invalid\.value = true/)
    assert.doesNotMatch(body, /emit\(/)
  })

  test(`${name} announces its error politely from a region that is always there (D-4)`, () => {
    const tpl = template(read(path))
    assert.doesNotMatch(tpl, /role="alert"/)
    const region = tags(tpl, 'span').filter((tag) => tag.includes('aria-live'))
    assert.equal(region.length, 1)
    // Same pattern as FormField: no v-if (a region inserted with its text is often not announced),
    // empty and without height until invalid, the 4px gap moved onto the error.
    assert.match(region[0], /^<span :id="errorId" aria-live="polite" :class="cn\(s\.fieldErrorText, invalid && 'mt-1'\)">$/)
    assert.match(tpl, /'mt-1'\)">\{\{ invalid \? /)
    assert.doesNotMatch(tpl, /flex-col gap-1/)
  })

  test(`${name} describes its input with the error only while it shows, after the field's description`, () => {
    const src = read(path)
    // Tabbing back to a flagged field then reads why, not only "invalid".
    assert.match(script(src), /const errorId = useId\(\)/)
    // The caller's / FormField's description (already merged in fieldAttrs) stays first and is never replaced;
    // without the error it is exactly what it was, so no id points at the empty line.
    assert.match(script(src), new RegExp([
      String.raw`const describedBy = computed\(\(\) => \{`,
      String.raw`const own = \(fieldAttrs\.value\['aria-describedby'\] \?\? attrs\['aria-describedby'\]\) as string \| undefined`,
      String.raw`if \(!invalid\.value\) return own`,
      'return own \\? `\\$\\{own\\} \\$\\{errorId\\}` : errorId',
      String.raw`\}\)`,
    ].join(String.raw`\s*`)))
    const input = tags(template(src), 'input')
    assert.equal(input.length, 1)
    // After the v-bind spread, so this binding wins over fieldAttrs' copy of the same value.
    const spread = input[0].indexOf('v-bind="{ ...attrs, class: undefined, ...fieldAttrs }"')
    assert.ok(spread >= 0 && input[0].indexOf(':aria-describedby="describedBy"') > spread)
  })
}

test('DatePicker tells a real date outside min / max apart from a malformed one', () => {
  const src = read('components/ui/DatePicker.vue')
  const errorText = script(src).slice(script(src).indexOf('const errorText'))
  assert.match(errorText, /if \(!typed\.value\) return t\('dateTimePicker\.dateInvalid', \{ format: DATE_PATTERNS\[fmt\.value\] \}\)/)
  assert.match(errorText, /t\('dateTimePicker\.dateOutOfRange\.both', \{ min: day\(min\), max: day\(max\) \}\)/)
  assert.match(errorText, /t\('dateTimePicker\.dateOutOfRange\.min', \{ date: day\(min\) \}\)/)
  assert.match(errorText, /t\('dateTimePicker\.dateOutOfRange\.max', \{ date: day\(max/)
  assert.match(template(src), /\{\{ invalid \? errorText : '' \}\}/)
  for (const lang of ['en', 'vi']) {
    const msgs = JSON.parse(read(`i18n/locales/${lang}/dateTimePicker.json`)).dateOutOfRange
    assert.match(msgs.min, /\{date\}/, lang)
    assert.match(msgs.max, /\{date\}/, lang)
    assert.match(msgs.both, /\{min\}.*\{max\}/, lang)
  }
})

test('DatePicker re-checks a date flagged for its bounds when the bounds move', () => {
  const src = script(read('components/ui/DatePicker.vue'))
  // Only a flagged text that parses; a now-valid one is committed like its blur would have.
  // Post: a modelValue change in the same tick has already reset the flag and the text.
  assert.match(src, /watch\(\[\(\) => props\.min, \(\) => props\.max\], \(\) => \{\s*if \(invalid\.value && typed\.value\) commitText\(\)\s*\}, \{ flush: 'post' \}\)/)
})

test('callers that do not listen keep their behaviour', () => {
  for (const path of [
    'components/notes/DeadlineField.vue',
    'components/stats/StorageBreakdown.vue',
    'components/stats/SessionsTab.vue',
  ]) {
    assert.doesNotMatch(read(path), /@invalid-change|@invalidChange|onInvalidChange/, path)
  }
})

test('the event editor uses TimePicker for both times and wires every picker to its guard', () => {
  const tpl = template(read('components/calendar/EventEditorModal.vue'))
  assert.doesNotMatch(tpl, /type="time"/)
  const times = tags(tpl, 'TimePicker')
  assert.equal(times.length, 2)
  times.forEach((tag, i) => {
    const side = ['start', 'end'][i]
    assert.match(tag, /\sv-if="!form\.allDay"/)
    // The start time keeps the length, the end time rolls an overnight end to the next day.
    assert.match(tag, new RegExp(`\\sv-model="${side}Time"`))
    assert.match(tag, /\s:clearable="false"/)
    assert.match(tag, new RegExp(`\\s:aria-label="t\\('calendar\\.editor\\.${side}Time'\\)"`))
    assert.match(tag, new RegExp(`\\s@invalid-change="badTime\\.${side} = \\$event"`))
  })
  const dates = tags(tpl, 'DatePicker')
  assert.equal(dates.length, 2)
  dates.forEach((tag, i) => {
    const side = ['start', 'end'][i]
    // Setters: the start date keeps the length, the end date ends an automatic overnight roll.
    assert.match(tag, new RegExp(`\\sv-model="${side}Date"`))
  })
  assert.match(dates[0], /\s@invalid-change="badDate\.start = \$event"/)
  // End's `min` is the start date: it also says when the typed end is before the start.
  assert.match(dates[1], /\s:min="form\.startDate"/)
  assert.match(dates[1], /\s@invalid-change="onEndDateInvalid"/)
})

test('the event editor blocks Save while a typed date or time is invalid', () => {
  const src = script(read('components/calendar/EventEditorModal.vue'))
  assert.match(src, /const badDate = reactive\(\{ start: false, end: false, endBeforeStart: false \}\)/)
  assert.match(src, /function onEndDateInvalid\(bad: boolean, outOfRange: boolean\) \{\s*badDate\.end = bad\s*badDate\.endBeforeStart = outOfRange\s*\}/)
  assert.match(src, /const badTime = reactive\(\{ start: false, end: false \}\)/)
  const rules = src.slice(src.indexOf('const validationErrors'), src.indexOf('const firstError'))
  // The bad-input messages come before the range checks, which would read the stale values.
  assert.match(rules, /if \(badDate\.start \|\| \(badDate\.end && !badDate\.endBeforeStart\)\) \{\s*errs\.push\(t\('dateTimePicker\.dateInvalid', \{ format: DATE_PATTERNS\[dateFieldFormat\(locale\.value\)\] \}\)\)\s*\} else if \(badDate\.end\) \{/)
  // A real end date typed before the start gets the editor's own end-before-start message, not "invalid date".
  assert.match(rules, /\} else if \(badDate\.end\) \{\s*(\/\/[^\n]*\s*)*errs\.push\(t\('calendar\.editor\.errEndBeforeStartDate'\)\)\s*\} else if \(form\.allDay\) \{/)
  assert.match(rules, /\} else if \(badTime\.start \|\| badTime\.end\) \{\s*errs\.push\(t\('dateTimePicker\.timeInvalid'\)\)\s*\} else \{/)
  assert.match(rules, /errs\.push\(t\('calendar\.editor\.errEndBeforeStartTime'\)\)/)
  assert.match(src, /const canSubmit = computed\(\(\) => validationErrors\.value\.length === 0 && !submitting\.value\)/)
})
