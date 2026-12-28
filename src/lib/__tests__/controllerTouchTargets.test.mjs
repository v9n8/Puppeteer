// Controller tap targets and focus: small phone controls get an invisible `before:` hit
// area (WCAG 2.5.8 asks for at least 24 px), the search field shows a real focus ring,
// and placeholders use the muted token instead of a faint foreground opacity.
// Run: node --test src/lib/__tests__/controllerTouchTargets.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const SRC = new URL('../../', import.meta.url).pathname
const read = (file) => readFileSync(SRC + file, 'utf8')

// Opening tags of one element type (attributes span several lines).
const tagsOf = (src, name) => [...src.matchAll(new RegExp(`<${name}\\b[^>]*>`, 'g'))].map((m) => m[0])
const classesOf = (tag) => (tag.match(/\sclass="([^"]*)"/)?.[1] ?? '').split(/\s+/)

test('SearchField clear button has an aria-label and a hit area larger than its 20 px box', () => {
  const tag = tagsOf(read('controller/components/SearchField.vue'), 'button').find((t) => t.includes('clearLabel'))
  assert.ok(tag, 'clear button not found')
  assert.match(tag, /\s:aria-label="clearLabel"/)
  const cls = classesOf(tag)
  assert.ok(cls.includes('before:absolute') && cls.includes('before:-inset-2'), tag)
})

test('SearchField input is named, shows a focus ring and a muted placeholder', () => {
  const [tag] = tagsOf(read('controller/components/SearchField.vue'), 'input')
  assert.ok(tag, 'search input not found')
  assert.match(tag, /\s:aria-label="placeholder"/)
  const cls = classesOf(tag)
  // The clear button's hit area reaches 8 px left of its box: keep it off the typed text.
  assert.ok(cls.includes('pr-9') && !cls.includes('pr-7'), tag)
  assert.ok(cls.includes('focus-visible:ring-2'), tag)
  assert.ok(cls.includes('focus-visible:ring-ring'), tag)
  assert.ok(cls.includes('placeholder:text-muted-foreground'), tag)
  assert.doesNotMatch(tag, /placeholder:text-foreground\//)
})

test('ControllerPermissionPrompt placeholders use the muted token and the inputs are named', () => {
  const src = read('controller/components/ControllerPermissionPrompt.vue')
  for (const tag of tagsOf(src, 'input')) assert.match(tag, /\s:aria-label=/, tag)
  assert.doesNotMatch(src, /placeholder:text-foreground\//)
  assert.match(src, /placeholder:text-muted-foreground/)
})

// The switch controls are 24 px tall; the hit area grows to 44 px inside the py-2.5 row.
// ToggleSwitch draws the `before:absolute` layer at -inset-1; the `!` makes this inset win.
test('ProjectTogglesView switches have a 44 px hit area', () => {
  const switches = tagsOf(read('controller/components/ProjectTogglesView.vue'), 'ToggleSwitch')
  assert.equal(switches.length, 2)
  for (const tag of switches) assert.ok(classesOf(tag).includes('before:-inset-2.5!'), tag)
  assert.match(read('components/ui/ToggleSwitch.vue'), /before:absolute before:-inset-1 /)
})

test('SessionComposer file remove button has a 32 px hit area', () => {
  const tag = tagsOf(read('controller/components/SessionComposer.vue'), 'button').find((t) =>
    t.includes("t('controller.composer.removeFile')"),
  )
  assert.ok(tag, 'file remove button not found')
  assert.ok(classesOf(tag).includes('before:-inset-2'), tag)
})
