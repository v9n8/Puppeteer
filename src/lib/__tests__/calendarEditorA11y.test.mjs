// AG-35: a stray click on the dimmed overlay must not discard a half-typed
// Calendar event; Esc, the X and Cancel still close the editor.
// AG-41: every field of the Calendar, MCP and Servers forms has an accessible
// name (screen readers read the label, not "edit text").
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
  assert.match(modal, /@close="emit\('close'\)"/, 'Esc and the X still close')
  assert.match(src, /@click="emit\('close'\)">\{\{ t\('common\.cancel'\) \}\}/, 'Cancel still closes')
})

const FORMS = [
  ['components/calendar/EventEditorModal.vue', 4, 2],
  ['components/mcp/McpServerDetail.vue', 1, 0],
  ['components/servers/ServerDetail.vue', 0, 0],
]
const template = (src) => src.slice(src.indexOf('<template>'))

test('every AppSelect and DatePicker in the forms carries an aria-label', () => {
  for (const [path, selects, pickers] of FORMS) {
    const tpl = template(read(path))
    const tags = (name) => tpl.match(new RegExp(`<${name}\\b[^>]*>`, 'g')) ?? []
    assert.equal(tags('AppSelect').length, selects, `${path}: AppSelect count`)
    assert.equal(tags('DatePicker').length, pickers, `${path}: DatePicker count`)
    for (const tag of [...tags('AppSelect'), ...tags('DatePicker')]) {
      assert.match(tag, /\s:?aria-label=/, `${path}: ${tag.slice(0, 40)} has aria-label`)
    }
  }
})

test('every label in the forms wraps the field it names', () => {
  for (const [path] of FORMS) {
    const labels = template(read(path)).match(/<label\b[\s\S]*?<\/label>/g) ?? []
    assert.ok(labels.length > 0, `${path}: has wrapping labels`)
    for (const label of labels) {
      assert.match(label, /<(Input|Textarea|input)\b/, `${path}: ${label.slice(0, 60)} wraps a field`)
    }
  }
})
