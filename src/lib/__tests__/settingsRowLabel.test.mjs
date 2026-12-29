// A Settings row names its control for screen readers (the row label via aria-labelledby, unless the
// control already has its own name), and the question answer fields (desktop and phone) and the
// Controller's login fields have names, with their errors announced. Pure helper + source checks on the wiring.
// Run: node --test src/lib/__tests__/settingsRowLabel.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { rowLabelledBy } from '../settingsRowLabel.ts'

// Comments removed, so a commented-out line cannot satisfy a check.
function source(rel) {
  return readFileSync(new URL(rel, import.meta.url), 'utf8')
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '')
}

// The opening tag of the first `<tag` whose text contains `marker`; a `>` inside quotes does not end it.
function tagWith(text, tag, marker) {
  let from = text.indexOf(`<${tag}`)
  while (from !== -1) {
    let quoted = false
    for (let i = from; i < text.length; i++) {
      if (text[i] === '"') quoted = !quoted
      else if (text[i] === '>' && !quoted) {
        const open = text.slice(from, i + 1)
        if (open.includes(marker)) return open
        break
      }
    }
    from = text.indexOf(`<${tag}`, from + 1)
  }
  return ''
}

test('a control inside a row is named by the row label', () => {
  assert.equal(rowLabelledBy('r1', {}), 'r1')
  // An empty aria-label is no name, so the row label still applies.
  assert.equal(rowLabelledBy('r1', { ariaLabel: '' }), 'r1')
})

test('a control with its own name keeps it', () => {
  assert.equal(rowLabelledBy('r1', { ariaLabel: 'Stop running' }), undefined)
  assert.equal(rowLabelledBy('r1', { ariaLabelledby: 'other' }), undefined)
})

test('a control outside a row gets nothing', () => {
  assert.equal(rowLabelledBy(null, {}), undefined)
  assert.equal(rowLabelledBy(undefined, {}), undefined)
})

test('SettingsRow gives its label an id and provides it', () => {
  const row = source('../../components/settings/SettingsRow.vue')
  assert.match(row, /useId\(\)/)
  assert.match(row, /provide\(SETTINGS_ROW_LABEL,/)
  assert.match(row, /<span :id="labelId"/)
})

test('Input, ToggleSwitch and AppSelect take the row label', () => {
  for (const rel of ['../../components/ui/Input.vue', '../../components/ui/ToggleSwitch.vue', '../../components/AppSelect.vue']) {
    const src = source(rel)
    assert.match(src, /inject\(SETTINGS_ROW_LABEL,/, rel)
    assert.match(src, /:aria-labelledby="labelledBy"/, rel)
  }
})

test('Input puts the row label before the caller attrs, so a caller name wins', () => {
  const input = source('../../components/ui/Input.vue')
  const at = input.indexOf(':aria-labelledby="labelledBy"')
  const attrs = input.indexOf('v-bind="{ ...attrs')
  assert.ok(at !== -1 && attrs !== -1 && at < attrs)
})

test('AppSelect reads the row label and then the current value', () => {
  const select = source('../../components/AppSelect.vue')
  assert.match(select, /`\$\{row\} \$\{valueId\}`/)
  assert.match(select, /<span\s+:id="valueId"\s+class="truncate min-w-0"/)
})

test('the question answer fields have a name', () => {
  const prompt = source('../../components/PermissionPrompt.vue')
  assert.match(tagWith(prompt, 'input', 'v-model="other[step]"'), /:aria-label="otherLabel"/)
  const ctrl = source('../../controller/components/ControllerPermissionPrompt.vue')
  assert.match(tagWith(ctrl, 'input', 'v-model="other[qi]"'), /:aria-label="otherLabel\(q\)"/)
})

test('the Controller link page names its fields and announces its errors', () => {
  const link = source('../../controller/components/LinkEntryView.vue')
  assert.equal(link.match(/role="alert"/g)?.length, 2)
  assert.match(link, /<label for="controller-link"/)
  assert.match(tagWith(link, 'Textarea', 'v-model="manual"'), /id="controller-link"/)
  assert.match(tagWith(link, 'Input', 'type="password"'), /:aria-label="t\('controller\.link\.passwordLabel'\)"/)
})

test('the Controller code page names its field and announces its error', () => {
  const otp = source('../../controller/components/OtpEntryView.vue')
  assert.match(tagWith(otp, 'input', 'one-time-code'), /:aria-label="t\('controller\.otp\.placeholder'\)"/)
  assert.match(tagWith(otp, 'p', 'v-if="error"'), /role="alert"/)
})

test('the two Auto backup password fields in one row keep different names', () => {
  const backup = source('../../components/settings/AutoBackupSettings.vue')
  assert.match(tagWith(backup, 'Input', 'v-model="password"'), /:aria-label="t\('autoBackup\.passwordNew', \{ n: MIN_PASSWORD \}\)"/)
  assert.match(tagWith(backup, 'Input', 'v-model="passwordConfirm"'), /:aria-label="t\('autoBackup\.passwordConfirm'\)"/)
})
