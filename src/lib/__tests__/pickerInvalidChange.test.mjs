// A date or time picker keeps its last good value while its typed text is impossible, so a form
// that saves the v-model would save that old value. The pickers tell an opted-in caller through
// `invalidChange`, and the Calendar event editor blocks Save on it; callers that do not listen
// (the note deadline, the stats ranges) behave as before.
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
  TimePicker: { path: 'components/ui/TimePicker.vue', commit: 'commitDraft' },
  DatePicker: { path: 'components/ui/DatePicker.vue', commit: 'commitText' },
}

for (const [name, { path, commit }] of Object.entries(PICKERS)) {
  test(`${name} reports its parse error to the caller and clears it on unmount`, () => {
    const src = script(read(path))
    assert.match(src, /defineEmits<\{ 'update:modelValue': \[value: string\]; invalidChange: \[invalid: boolean\] \}>\(\)/)
    // Sync, so the caller's flag lands inside the blur that failed the commit (before Save's click).
    assert.match(src, /watch\(invalid, \(v\) => emit\('invalidChange', v\), \{ flush: 'sync' \}\)/)
    assert.match(src, /onBeforeUnmount\(\(\) => \{\s*if \(invalid\.value\) emit\('invalidChange', false\)\s*\}\)/)
    assert.equal((src.match(/emit\('invalidChange'/g) ?? []).length, 2, 'only the watch and the unmount emit it')
    // A failed commit still keeps the stored value: it only marks the field.
    const body = src.slice(src.indexOf(`function ${commit}()`), src.indexOf('\n}\n', src.indexOf(`function ${commit}()`)))
    assert.match(body, /invalid\.value = true/)
    assert.doesNotMatch(body, /emit\(/)
  })
}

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
    assert.match(tag, new RegExp(`\\sv-model="form\\.${side}Time"`))
    assert.match(tag, /\s:clearable="false"/)
    assert.match(tag, new RegExp(`\\s:aria-label="t\\('calendar\\.editor\\.${side}Time'\\)"`))
    assert.match(tag, new RegExp(`\\s@invalid-change="badTime\\.${side} = \\$event"`))
  })
  const dates = tags(tpl, 'DatePicker')
  assert.equal(dates.length, 2)
  dates.forEach((tag, i) => {
    const side = ['start', 'end'][i]
    assert.match(tag, new RegExp(`\\sv-model="form\\.${side}Date"`))
    assert.match(tag, new RegExp(`\\s@invalid-change="badDate\\.${side} = \\$event"`))
  })
})

test('the event editor blocks Save while a typed date or time is invalid', () => {
  const src = script(read('components/calendar/EventEditorModal.vue'))
  assert.match(src, /const badDate = reactive\(\{ start: false, end: false \}\)/)
  assert.match(src, /const badTime = reactive\(\{ start: false, end: false \}\)/)
  const rules = src.slice(src.indexOf('const validationErrors'), src.indexOf('const firstError'))
  // The bad-input messages come before the range checks, which would read the stale values.
  assert.match(rules, /if \(badDate\.start \|\| badDate\.end\) \{\s*errs\.push\(t\('dateTimePicker\.dateInvalid', \{ format: DATE_PATTERNS\[dateFieldFormat\(locale\.value\)\] \}\)\)\s*\} else if \(form\.allDay\) \{/)
  assert.match(rules, /\} else if \(badTime\.start \|\| badTime\.end\) \{\s*errs\.push\(t\('dateTimePicker\.timeInvalid'\)\)\s*\} else \{/)
  assert.match(rules, /errs\.push\(t\('calendar\.editor\.errEndBeforeStartTime'\)\)/)
  assert.match(src, /const canSubmit = computed\(\(\) => validationErrors\.value\.length === 0 && !submitting\.value\)/)
})
