#!/usr/bin/env node
// error-text.mjs: the `_puppeteer_error` text. An SDK "error result" throw keeps
// only its message (the turn's result already explained the failure); every
// other error keeps its stack, as before.
//
// Run: node test-error-text.mjs   (from the sidecar/ dir)
import assert from 'node:assert/strict'
import { errorText } from './error-text.mjs'

const checks = {}
function check(name, fn) {
  try { fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

check('error result: message only, no stack frames', () => {
  const err = new Error('Claude Code returned an error result: x')
  const text = errorText(err)
  assert.equal(text, err.message)
  assert.ok(!text.includes('\n    at '), 'stack frame kept')
})
check('other error: stack kept', () => {
  const err = new Error('boom')
  assert.equal(errorText(err), err.stack)
  assert.ok(errorText(err).includes('\n    at '))
})
check('non-Error values: String(value)', () => {
  for (const v of ['str', undefined, {}, null]) assert.equal(errorText(v), String(v))
})
check('prefix not at the start: stack kept', () => {
  const err = new Error('wrap: Claude Code returned an error result: x')
  assert.equal(errorText(err), err.stack)
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, pass }))
process.exit(pass ? 0 : 1)
