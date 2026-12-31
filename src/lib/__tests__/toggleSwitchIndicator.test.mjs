// ToggleSwitch has an `indicator` mode (track + knob only) so a full-row
// <button role="switch"> can show the shared switch instead of a hand-drawn one.
// Run: node --test src/lib/__tests__/toggleSwitchIndicator.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const template = (src) => src.slice(src.indexOf('<template>'))
const count = (src, re) => (src.match(re) ?? []).length

// Full-row switches in popovers / the event editor, per file.
const ROWS = {
  'components/calendar/CalendarOptionsPopover.vue': 1,
  'components/calendar/CalendarPicker.vue': 2,
  'components/prInbox/PrInboxDisplayPopover.vue': 2,
  'components/calendar/EventEditorModal.vue': 2,
}

test('ToggleSwitch: `indicator` draws a hidden span and keeps the button for the normal mode', () => {
  const src = read('components/ui/ToggleSwitch.vue')
  assert.match(src, /indicator\?: boolean/)
  assert.match(src, /indicator: false/)
  assert.match(src, /<span\s+v-if="indicator"\s+aria-hidden="true"/)
  // The row is the switch: the indicator must not add a focus stop, a role or a click.
  const tag = src.match(/<span\s+v-if="indicator"[^>]*>/)[0]
  assert.doesNotMatch(tag, /tabindex|role=|@click|v-on:click/)
  assert.match(src, /<button\s+v-else\b/)
  // One shared track computed, so both modes get the same (visible) off colour.
  assert.equal(count(src, /bg-muted-foreground\/30/g), 1)
})

for (const [path, rows] of Object.entries(ROWS)) {
  test(`${path}: ${rows} rows use <ToggleSwitch indicator> and stay role="switch"`, () => {
    const tpl = template(read(path))
    assert.doesNotMatch(tpl, /translate-x-0\.5/)
    assert.doesNotMatch(tpl, /translate-x-4/)
    assert.doesNotMatch(tpl, /inline-flex h-5 w-9/)
    assert.equal(count(tpl, /<ToggleSwitch\s+indicator\b/g), rows)
    assert.equal(count(tpl, /role="switch"\s+:aria-checked=/g), rows)
  })
}

test('DESIGN_SYSTEM.md documents the indicator mode in the On/off entry', () => {
  const doc = read('components/ui/DESIGN_SYSTEM.md')
  assert.match(doc, /\*\*On\/off\*\*[^*]*`indicator`/)
})
