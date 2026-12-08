// Unit tests for lib/compactWindow.ts: the auto-compact ceiling's default,
// choices and size rule, plus static checks of the Settings row (the repo has
// no component-mount tests).
// Run: node --test src/lib/__tests__/compactWindow.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  COMPACT_WINDOW_PRESETS,
  CUSTOM,
  DEFAULT_COMPACT_WINDOW,
  compactWindowChoice,
  isCompactWindowSize,
} from '../compactWindow.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

test('the size rule matches the backend is_size cases', () => {
  // Same cases as `a_value_that_is_no_size_is_left_out_with_a_log_line` in runs/compact_window.rs.
  for (const bad of ['abc', '0', '-5', '400kk', '04k', 'k', '1.5M', '400 k', '']) {
    assert.equal(isCompactWindowSize(bad), false, bad)
  }
  for (const good of ['400k', '300000', '1M', '350k', '2m', '300K']) {
    assert.equal(isCompactWindowSize(good), true, good)
  }
})

test('the default is 400k, the same as the backend', () => {
  assert.equal(DEFAULT_COMPACT_WINDOW, '400k')
  assert.match(read('../../../src-tauri/src/runs/compact_window.rs'), /pub const DEFAULT: &str = "400k";/)
  assert.match(read('../../components/settings/useSettingsForm.ts'), /claude_auto_compact_window: DEFAULT_COMPACT_WINDOW,/)
})

test('a listed value selects itself; any other shows as Custom', () => {
  assert.deepEqual([...COMPACT_WINDOW_PRESETS], ['', '300k', '400k'])
  for (const v of COMPACT_WINDOW_PRESETS) assert.equal(compactWindowChoice(v), v)
  for (const v of ['350k', '1M', 'abc']) assert.equal(compactWindowChoice(v), CUSTOM, v)
})

test('Settings offers Custom and saves a typed value only when it is a size', () => {
  const src = read('../../components/settings/SessionDefaultsSettings.vue')
  assert.match(src, /\{ value: CUSTOM, label: t\('compactWindow\.custom'\) \}/)
  // Picking "Custom…" itself saves nothing.
  assert.match(src, /function pickCompactWindow\(v: string\) \{[\s\S]*?if \(v !== CUSTOM\) settings\.value\.claude_auto_compact_window = v\n\}/)
  const commit = src.match(/function commitCompactWindow\(\) \{([\s\S]*?)\n\}/)
  assert.ok(commit, 'commitCompactWindow not found')
  assert.match(commit[1], /if \(!isCompactWindowSize\(v\)\) \{[\s\S]*?return\n {2}\}[\s\S]*settings\.value\.claude_auto_compact_window = v/)
  assert.equal(src.match(/settings\.value\.claude_auto_compact_window = /g).length, 2, 'saved from those two places only')
  assert.match(src, /<Input\s+v-if="compactChoice === CUSTOM"[\s\S]*?@change="commitCompactWindow"/)
})

test('both languages say both engines compact, and Off is no Claude-only choice', () => {
  for (const lang of ['en', 'vi']) {
    const ai = JSON.parse(read(`../../i18n/locales/${lang}/settings.json`)).ai
    assert.ok(ai.compactWindowHint.includes('Claude Code') && ai.compactWindowHint.includes('Codex'), lang)
    assert.ok(!ai.compactWindowOff.includes('Claude'), lang)
  }
})
