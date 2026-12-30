// The vault gate's fields have accessible names, its errors are announced, and the
// recovery key has a Copy button that copies through the backend (cleared after 30 s).
// Static checks: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/vaultGateA11y.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const gate = read('components/secretNotes/VaultGate.vue')
const template = gate.slice(gate.indexOf('<template>'))
const script = gate.slice(0, gate.indexOf('<template>'))

test('every field is named by the label of its FormField', () => {
  const fields = [...template.matchAll(/<FormField\b[^>]*:label="t\('(secretNotes\.[\w.]+)'\)"[^>]*>\s*<Input\b/g)]
  assert.deepEqual(
    fields.map((m) => m[1]),
    ['secretNotes.setup.password', 'secretNotes.setup.confirm', 'secretNotes.unlock.password', 'secretNotes.unlock.recovery'],
  )
  assert.equal((template.match(/<Input\b/g) ?? []).length, 4, 'no Input outside a FormField')
})

test('the load error is an alert, the setup and unlock errors are field errors', () => {
  assert.match(template, /<Banner v-if="loadError" tone="destructive" live>/)
  // FormField announces its error (aria-live) and marks the Input aria-invalid.
  assert.match(template, /:error="setupProblem === 'short' \? t\('secretNotes\.password\.short'\) : null"/)
  assert.match(template, /:error="setupProblem === 'mismatch' \? t\('secretNotes\.password\.mismatch'\) : null"/)
  assert.equal((template.match(/:error="unlockError \|\| null"/g) ?? []).length, 2)
})

test('the recovery key has a Copy button that copies through the backend', () => {
  assert.match(template, /<Button\b[^>]*@click="copyRecovery\(recoveryKey\)"/)
  assert.match(script, /await vaultCopyRecovery\(key\)/)
  assert.match(template, /<p role="status"[^>]*>\s*\{\{[^}]*t\('secretNotes\.copied', \{ n: copiedSecs \}\)/)
  assert.match(template, /@click="ackRecovery"/, 'Done resets the copied line for the next key')
  assert.doesNotMatch(script, /console\./, 'the key is never logged')
  assert.doesNotMatch(script, /navigator\.clipboard/, 'a FE copy would lose the clear when the window closes')
})

test('the Copied line goes when the clipboard is cleared', () => {
  assert.match(script, /copiedTimer = setTimeout\(clearCopied, secs \* 1000\)/, 'gone after the returned delay')
  assert.match(script, /clearCopied\(\)\s*copiedSecs\.value = secs/, 'a new copy restarts the one timer')
  assert.match(script, /function clearCopied\(\) \{\s*clearTimeout\(copiedTimer\)\s*copiedSecs\.value = null/)
  assert.match(script, /function ackRecovery\(\) \{\s*clearCopied\(\)/, 'Done clears it')
  assert.match(script, /onBeforeUnmount\(clearCopied\)/, 'no timer outlives the gate')
  assert.match(
    script,
    /watch\(\s*\(\) => props\.status\?\.unlocked,\s*\(open\) => \{\s*if \(!open\) clearCopied\(\)/,
    'a lock (which empties the clipboard) clears it',
  )
})

test('the wrapper calls the recovery copy command', () => {
  const lib = read('lib/secretVault.ts')
  assert.match(lib, /invoke<number>\('secret_vault_copy_recovery', \{ recoveryKey \}\)/)
})
