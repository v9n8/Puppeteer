// Structure checks on .github/workflows/ci.yml: the opt-in macOS cache job and the `detect` frontend rule.
// Run: node --test src/lib/__tests__/ciWorkflow.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const ci = readFileSync(new URL('../../../.github/workflows/ci.yml', import.meta.url), 'utf8')

// Text of a top-level job: from its 2-space key to the next 2-space key.
function jobBlock(name) {
  const start = ci.indexOf(`\n  ${name}:\n`)
  assert.ok(start >= 0, `job ${name} not found in ci.yml`)
  const rest = ci.slice(start + 1)
  const next = rest.slice(1).search(/\n {2}[a-z][\w-]*:\n/)
  return next < 0 ? rest : rest.slice(0, next + 1)
}
const line = (block, key) => block.split('\n').find((l) => l.trim().startsWith(`${key}:`)) ?? ''

test('release-cache-macos runs on macOS and may not turn the run red silently', () => {
  const job = jobBlock('release-cache-macos')
  assert.match(job, /^ {4}runs-on: macos-latest$/m)
  assert.doesNotMatch(job, /continue-on-error/)
})

test('release-cache-macos is opt-in through the HAS_MACOS_RUNNER repo variable', () => {
  const cond = line(jobBlock('release-cache-macos'), 'if')
  assert.match(cond, /vars\.HAS_MACOS_RUNNER == 'true'/)
  assert.match(cond, /github\.event_name != 'pull_request'/)
  assert.match(cond, /needs\.detect\.outputs\.release-cache == 'true'/)
})

test('release-cache keeps only the Windows and Linux legs', () => {
  const job = jobBlock('release-cache')
  assert.doesNotMatch(job, /macos-latest/)
  assert.match(job, /windows-latest/)
  assert.match(job, /ubuntu-22\.04/)
})

test('ci-ok does not wait for the release cache jobs', () => {
  const needs = line(jobBlock('ci-ok'), 'needs')
  assert.ok(needs, 'ci-ok needs line not found')
  assert.doesNotMatch(needs, /release-cache/)
})

test('detect counts CHANGELOG.md as a frontend change', () => {
  // whatsNew.test.mjs compares CHANGELOG.md with releases.json, so a changelog-only commit must run it.
  assert.match(jobBlock('detect'), /frontend=\$\(has '\^CHANGELOG/)
})
