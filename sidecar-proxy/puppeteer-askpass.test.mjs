// Tests for puppeteer-askpass: the first prompt gets the passphrase, a retry after a wrong one
// gets an empty line so ssh-add stops instead of looping.
// Run with: node --test sidecar-proxy/puppeteer-askpass.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const askpass = fileURLToPath(new URL('./puppeteer-askpass', import.meta.url))

/** Run the helper with `prompt` as ssh-add would; `pass` undefined → the env var is absent. */
function runAskpass(prompt, pass) {
  const env = { ...process.env }
  delete env.PUPPETEER_ASKPASS_PASS
  if (pass !== undefined) env.PUPPETEER_ASKPASS_PASS = pass
  return spawnSync(process.execPath, [askpass, prompt], { env, encoding: 'utf8' })
}

test('a retry after a wrong passphrase gets an empty line', () => {
  const r = runAskpass('Bad passphrase, try again for /k: ', 'x')
  assert.equal(r.status, 0)
  assert.equal(r.stdout, '\n')
})

test('the first prompt gets the passphrase', () => {
  const r = runAskpass('Enter passphrase for /k: ', 'x')
  assert.equal(r.status, 0)
  assert.equal(r.stdout, 'x\n')
})

test('no passphrase in the env prints an empty line', () => {
  const r = runAskpass('Enter passphrase for /k: ', undefined)
  assert.equal(r.status, 0)
  assert.equal(r.stdout, '\n')
})
