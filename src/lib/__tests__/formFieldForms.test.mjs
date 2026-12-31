// The three reference forms (Response style, Google account, Calendar event) frame every field with
// FormField and head their groups with SectionLabel, so later screens copy one pattern; their
// behaviour (save keys, focus, counter, error gating, IME-safe Enter, submit gating) is kept.
// Static checks: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/formFieldForms.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const template = (src) => src.slice(src.indexOf('<template>'))
const tags = (tpl, name) => tpl.match(new RegExp(`<${name}\\b[^>]*>`, 'g')) ?? []

test('the response style form shows each check under its field', () => {
  const src = read('components/settings/ResponseStyleModal.vue')
  const tpl = template(src)
  assert.doesNotMatch(tpl, /<label\b/)
  const fields = tags(tpl, 'FormField')
  assert.equal(fields.length, 3)
  for (const f of fields) assert.match(f, /:error="fieldError\('(name|description|body)'\)"/)
  assert.match(fields[0], /\brequired\b/, 'name is required')
  assert.doesNotMatch(fields[1], /\brequired\b/)
  assert.match(fields[2], /\brequired\b/, 'body is required')
  assert.match(tpl, /<template #aside>\{\{ t\('responseStyles\.bodyCount'/)
  assert.match(tpl, /<Banner v-if="saveError" tone="destructive" live>/)
  // Kept: an empty new form shows no error, the first field takes focus, ⌘/Ctrl+Enter saves.
  assert.match(src, /formError\.value && \(draft\.name \|\| draft\.body\)/)
  assert.match(src, /styleFormErrorField\(shownError\.value\) === field/)
  assert.match(src, /querySelector\('input'\)\?\.focus\(\)/)
  assert.match(tpl, /@keydown\.meta\.enter\.prevent="save" @keydown\.ctrl\.enter\.prevent="save"/)
  // Modal footer per the design system: Cancel is ghost so the primary Save stands out.
  assert.match(tpl, /<template #footer>\s*<Button variant="ghost" :disabled="saving" @click="emit\('update:open', false\)">\{\{ t\('common\.cancel'\) \}\}/)
})

test('the Google add-account form uses FormField, SectionLabel and a form-level Banner', () => {
  const src = read('components/settings/GoogleAccountsSettings.vue')
  const tpl = template(src)
  assert.doesNotMatch(tpl, /<label\b/)
  assert.equal(tags(tpl, 'FormField').length, 3)
  // The add form's heading, and the "Available tools" box below it.
  assert.equal(tags(tpl, 'SectionLabel').length, 2)
  const addBlock = tpl.slice(tpl.indexOf('<!-- Add account -->'), tpl.indexOf('<GoogleOauthPanel v-if="googleAdding"'))
  // Under the Connections editor's Modal title (h3), with 12px between fields.
  assert.ok(addBlock.includes('<SectionLabel as="h4">'))
  assert.match(addBlock, /^<!-- Add account -->\s*<div v-if="!accountId" class="[^"]*\bspace-y-3\b/)
  assert.doesNotMatch(addBlock, /uppercase|tracking-/)
  assert.match(tpl, /v-model="googleNewLabel"[^>]*@keydown\.enter="enterUnlessIme\(\$event, addGoogleAccount\)"/)
  assert.match(tpl, /<Banner v-if="googleError" tone="destructive" live>\{\{ googleError \}\}<\/Banner>/)
  assert.doesNotMatch(src, /AlertTriangle/)
})

test('the event editor is the compact form of the drawing: no field labels, every control names itself', () => {
  const tpl = template(read('components/calendar/EventEditorModal.vue'))
  assert.equal(tags(tpl, 'FormField').length, 0)
  assert.doesNotMatch(tpl, /<span class="text-xs font-medium/, 'no hand-written label span')
  for (const tag of [...tags(tpl, 'AppSelect'), ...tags(tpl, 'DatePicker'), ...tags(tpl, 'TimePicker'), ...tags(tpl, 'Input'), ...tags(tpl, 'Textarea')]) {
    assert.match(tag, /\s:aria-label=/, tag.slice(0, 60))
  }
  assert.match(tpl, /@keydown\.enter="enterUnlessIme\(\$event, addAttendee\)"/)
  assert.match(tpl, /:disabled="!canSubmit"/)
  // The error has its own line above the footer row.
  assert.match(tpl, /<p v-if="firstError" class="text-xs text-destructive">\{\{ firstError \}\}<\/p>\s*<div class="flex items-center gap-2">/)
})
