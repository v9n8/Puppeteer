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
  assert.equal(isLintTarget('scripts/macos-signing-cert.sh'), false)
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

test('the frontend CI job lints the whole tree after the changed files, as a gate', () => {
  const ci = readFileSync(new URL('../../../.github/workflows/ci.yml', import.meta.url), 'utf8')
  const start = ci.indexOf('\n  frontend:\n')
  assert.ok(start >= 0, 'frontend job not found in ci.yml')
  const rest = ci.slice(start + 1)
  const next = rest.slice(1).search(/\n {2}[\w-]+:\n/)
  const job = next < 0 ? rest : rest.slice(0, next + 1)
  const changed = job.indexOf('node scripts/lint-changed.mjs')
  const stepAt = job.indexOf('- name: Lint the whole tree\n')
  assert.ok(changed >= 0, 'lint-changed step not found in the frontend job')
  assert.ok(stepAt > changed, 'no "Lint the whole tree" step after lint-changed in the frontend job')
  // The step ends at a blank line or the next step / comment at step indent.
  const tail = job.slice(stepAt)
  const end = tail.slice(1).search(/\n\s*\n|\n {6}[-#]/)
  const step = end < 0 ? tail : tail.slice(0, end + 1)
  assert.match(step, /^\s*run: pnpm lint:check$/m)
  assert.doesNotMatch(step, /continue-on-error/, 'the whole-tree lint must fail the job')
  assert.doesNotMatch(step, /^\s*if:/m, 'the whole-tree lint must run on every event')
})
