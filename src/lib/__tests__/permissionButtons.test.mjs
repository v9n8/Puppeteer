// Source tests for the normal permission footer row: only "Allow" is the primary button,
// "Always allow" is demoted, and the three shortcut buttons announce their keys.
// Run: node --test src/lib/__tests__/permissionButtons.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const prompt = read('../../components/PermissionPrompt.vue')
const template = prompt.slice(prompt.indexOf('<template>'))
const enPermission = JSON.parse(read('../../i18n/locales/en/permission.json'))

// The footer row of an ordinary permission request is the last `<template v-else>` of the file.
const start = template.lastIndexOf('<template v-else>')
const row = template.slice(start, template.indexOf('</template>', start))

// Each <Button ...> opening tag (attribute values may contain `>`) with its body up to </Button>.
const buttons = [...row.matchAll(/<Button\b((?:[^>"']|"[^"]*"|'[^']*')*)>([\s\S]*?)<\/Button>/g)].map(
  (m) => ({ attrs: m[1], body: m[2] }),
)
const byLabel = (key) => {
  const found = buttons.filter((b) => b.body.includes(`t('${key}')`))
  assert.equal(found.length, 1, `exactly one button shows ${key}`)
  return found[0].attrs
}

test('the footer row is found and holds the five permission buttons', () => {
  assert.equal(buttons.length, 5)
})

test('only Allow is primary; Always allow is outline', () => {
  assert.equal((row.match(/variant="primary"/g) ?? []).length, 1)
  assert.match(byLabel('permission.allow'), /variant="primary"/)
  assert.match(byLabel('permission.always'), /variant="outline"/)
})

test('Deny, Always allow and Allow carry aria-keyshortcuts', () => {
  assert.match(byLabel('permission.deny'), /aria-keyshortcuts="Escape"/)
  assert.match(byLabel('permission.always'), /aria-keyshortcuts="Shift\+Enter"/)
  assert.match(byLabel('permission.allow'), /aria-keyshortcuts="Enter"/)
})

test('en label says what the button does, and the broad-scope warning quotes it', () => {
  assert.equal(enPermission.always, 'Always allow')
  assert.ok(enPermission.broadScopeWarning.includes('"Always allow"'))
})
