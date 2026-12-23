import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const src = readFileSync(new URL('../../components/slack/SlackThreadPane.vue', import.meta.url), 'utf8')

test('SlackThreadPane never swallows an error', () => {
  assert.doesNotMatch(src, /catch\s*\(\s*\)\s*=>\s*\{\s*(\/\*[^*]*\*\/\s*)?\}/)
  assert.match(src, /openUrl\(href\)\.catch\(\(err\) => toast\.error/)
  assert.match(src, /opened\.catch\(\(err\) => toastError\(err,/)
})
