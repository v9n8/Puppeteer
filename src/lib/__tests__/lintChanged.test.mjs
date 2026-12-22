// Unit tests for scripts/lint-changed.mjs (which changed files CI runs eslint on).
// Run: node --test src/lib/__tests__/lintChanged.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { isLintTarget } from '../../../scripts/lint-changed.mjs'

test('every eslint extension under src/ and scripts/ is linted', () => {
  for (const ext of ['vue', 'ts', 'tsx', 'mts', 'cts', 'js', 'mjs', 'cjs']) {
    assert.equal(isLintTarget(`src/components/Foo.${ext}`), true, ext)
  }
  assert.equal(isLintTarget('scripts/lint-changed.mjs'), true)
})

test('files outside src/ and scripts/ are left out', () => {
  assert.equal(isLintTarget('sidecar/index.mjs'), false)
  assert.equal(isLintTarget('sidecar-codex/test-verify-round.mjs'), false)
  assert.equal(isLintTarget('eslint.config.mjs'), false)
  assert.equal(isLintTarget('vendor/src/a.ts'), false)
})

test('non-eslint files are left out', () => {
  assert.equal(isLintTarget('src/i18n/locales/en/common.json'), false)
  assert.equal(isLintTarget('src/assets/main.css'), false)
  assert.equal(isLintTarget('scripts/send-slack-thread.sh'), false)
  assert.equal(isLintTarget('src/types.d.ts.map'), false)
})

test('paths are git paths: a backslash path is not treated as src/', () => {
  assert.equal(isLintTarget('src\\App.vue'), false)
})

test('vendored deps are left out', () => {
  assert.equal(isLintTarget('src/node_modules/x/index.js'), false)
})
