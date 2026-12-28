// FU-58: a `result` whose only errors are auto-mode skips ([auto_mode_unchecked])
// on a turn that ended well is not a failure. Same rule as
// src-tauri/src/runs/auto_mode_unchecked.rs.
// Run: node --test src/lib/__tests__/autoModeUnchecked.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

const { autoModeUncheckedReasons, AUTO_MODE_UNCHECKED_MARKER } = await import('../autoModeUnchecked.ts')

// A real CLI text, word for word.
const SKIP =
  'Auto mode could not check some actions Claude tried, so they did not run: Bash (2 calls). To run them, try again or use another permission mode. [auto_mode_unchecked]'

test('only auto-mode skips on a successful turn: the CLI texts, trimmed', () => {
  assert.equal(AUTO_MODE_UNCHECKED_MARKER, '[auto_mode_unchecked]')
  assert.deepEqual(autoModeUncheckedReasons({ subtype: 'success', is_error: true, errors: [SKIP] }), [SKIP])
  assert.deepEqual(autoModeUncheckedReasons({ subtype: 'success', is_error: true, errors: [` ${SKIP}\n`, SKIP] }), [SKIP, SKIP])
})

test('any other error, an error subtype or no errors: not a match', () => {
  const cases = [
    { subtype: 'success', is_error: true, errors: [SKIP, 'API Error: 500'] },
    { subtype: 'error_during_execution', is_error: true, errors: [SKIP] },
    { subtype: 'error_max_turns', is_error: true, errors: [SKIP] },
    { subtype: 'success', is_error: true, errors: [] },
    { subtype: 'success', is_error: true },
    { subtype: 'success', is_error: true, errors: [SKIP, { code: 'auto_mode_unchecked' }] },
    { subtype: 'success', is_error: true, errors: [SKIP, '  '] },
    { is_error: true, errors: [SKIP] },
  ]
  for (const e of cases) assert.equal(autoModeUncheckedReasons(e), null, JSON.stringify(e))
})
