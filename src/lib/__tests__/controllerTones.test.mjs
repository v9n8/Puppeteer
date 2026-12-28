// The phone controller uses the desktop's run status tones (runStatusTone.ts) and the
// shared ToggleSwitch, so a colour means the same thing on both screens.
// Run: node --test src/lib/__tests__/controllerTones.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const tagsOf = (src, name) => [...src.matchAll(new RegExp(`<${name}\\b[^>]*>`, 'g'))].map((m) => m[0])

test('RunBrowserView colours the run dot with runStatusBgClass, not its own status sets', () => {
  const src = read('controller/components/RunBrowserView.vue')
  assert.match(src, /import \{[^}]*\brunStatusBgClass\b[^}]*\} from '@\/lib\/runStatusTone'/)
  assert.doesNotMatch(src, /bg-success/)
  assert.doesNotMatch(src, /RUNNING_STATUSES|FAILED_STATUSES/)
})

test('ProjectTogglesView uses two md ToggleSwitch with a label instead of hand-drawn switches', () => {
  const src = read('controller/components/ProjectTogglesView.vue')
  const switches = tagsOf(src, 'ToggleSwitch')
  assert.equal(switches.length, 2)
  for (const tag of switches) {
    assert.match(tag, /\ssize="md"/, tag)
    assert.match(tag, /\s:label="/, tag)
  }
  assert.doesNotMatch(src, /role="switch"/)
  assert.doesNotMatch(src, /translate-x-\[22px\]/)
})
