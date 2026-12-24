// Unit tests for scripts/lint-changed.mjs (which changed files CI runs eslint on).
// Run: node --test src/lib/__tests__/lintChanged.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { isLintTarget, LINT_DIR_NAMES } from '../../../scripts/lint-changed.mjs'

test('every eslint extension under a linted dir is linted', () => {
  for (const ext of ['vue', 'ts', 'tsx', 'mts', 'cts', 'js', 'mjs', 'cjs']) {
    for (const dir of ['src/components', 'sidecar', 'sidecar-codex', 'sidecar-mcp', 'sidecar-proxy']) {
      assert.equal(isLintTarget(`${dir}/Foo.${ext}`), true, `${dir} ${ext}`)
    }
  }
  assert.equal(isLintTarget('scripts/lint-changed.mjs'), true)
  assert.equal(isLintTarget('sidecar/index.mjs'), true)
  assert.equal(isLintTarget('sidecar-codex/test-verify-round.mjs'), true)
  assert.equal(isLintTarget('sidecar-mcp/server.mjs'), true)
  assert.equal(isLintTarget('sidecar-proxy/a.mjs'), true)
})

test('files outside the linted dirs are left out', () => {
  assert.equal(isLintTarget('eslint.config.mjs'), false)
  assert.equal(isLintTarget('vendor/src/a.ts'), false)
  assert.equal(isLintTarget('sidecar-other/a.mjs'), false)
  assert.equal(isLintTarget('relay/a.mjs'), false)
})

test('non-eslint files are left out', () => {
  assert.equal(isLintTarget('src/i18n/locales/en/common.json'), false)
  assert.equal(isLintTarget('src/assets/main.css'), false)
  assert.equal(isLintTarget('scripts/send-slack-thread.sh'), false)
  assert.equal(isLintTarget('src/types.d.ts.map'), false)
  assert.equal(isLintTarget('sidecar/package.json'), false)
})

test('paths are git paths: a backslash path is not treated as a linted dir', () => {
  assert.equal(isLintTarget('src\\App.vue'), false)
  assert.equal(isLintTarget('sidecar\\index.mjs'), false)
})

test('vendored deps are left out', () => {
  assert.equal(isLintTarget('src/node_modules/x/index.js'), false)
  assert.equal(isLintTarget('sidecar/node_modules/x/index.js'), false)
  assert.equal(isLintTarget('sidecar-codex/node_modules/x/index.js'), false)
})

test('the lint-sidecar CI job lints exactly the sidecar dirs lint-changed lints', () => {
  const ci = readFileSync(new URL('../../../.github/workflows/ci.yml', import.meta.url), 'utf8')
  const cmd = ci.match(/^\s*run: pnpm exec eslint (sidecar[^\n]*)$/m)
  assert.ok(cmd, 'lint-sidecar eslint step not found in ci.yml')
  const sidecarDirs = LINT_DIR_NAMES.filter((d) => d.startsWith('sidecar'))
  assert.deepEqual(cmd[1].trim().split(/\s+/).sort(), [...sidecarDirs].sort())
})
