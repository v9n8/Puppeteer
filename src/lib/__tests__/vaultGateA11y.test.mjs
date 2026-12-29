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

test('every field is named by its placeholder text', () => {
  const inputs = template.match(/<Input\b[^>]*>/g) ?? []
  assert.equal(inputs.length, 4)
  for (const input of inputs) {
    const placeholder = input.match(/:placeholder="t\('(secretNotes\.[\w.]+)'\)"/)?.[1]
    assert.ok(placeholder, `no placeholder key: ${input}`)
    assert.match(input, new RegExp(`:aria-label="t\\('${placeholder.replace(/\./g, '\\.')}'\\)"`), input)
  }
})

test('the load, setup and unlock errors are alerts', () => {
  for (const cond of ['loadError', 'setupProblem', 'unlockError']) {
    const p = template.match(new RegExp(`<p v-if="${cond}"[^>]*>`))?.[0] ?? ''
    assert.match(p, /role="alert"/, `${cond}: ${p}`)
  }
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
