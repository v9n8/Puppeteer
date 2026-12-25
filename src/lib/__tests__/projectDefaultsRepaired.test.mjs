// Unit tests for lib/projectDefaultsRepaired.ts: the event name matches the
// backend, a payload keeps only well-formed rows, and the toast lists each project
// with the model it had saved.
// Run: node --test src/lib/__tests__/projectDefaultsRepaired.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { PROJECT_DEFAULTS_REPAIRED_EVENT, parseRepaired, repairedNames } from '../projectDefaultsRepaired.ts'

test('the event name matches the backend', () => {
  const rust = readFileSync(new URL('../../../src-tauri/src/commands/models/project_defaults.rs', import.meta.url), 'utf8')
  assert.equal(PROJECT_DEFAULTS_REPAIRED_EVENT, 'models:project_defaults_repaired')
  assert.ok(rust.includes(`pub(crate) const EVENT: &str = "${PROJECT_DEFAULTS_REPAIRED_EVENT}";`))
})

test('parseRepaired keeps the well-formed rows of one engine', () => {
  const got = parseRepaired({
    engine: 'claude',
    projects: [
      { id: 'p1', name: 'Client', from: 'claude-opus-4-1' },
      { id: '', name: 'No id', from: 'x' },
      { id: 'p2', name: 'No model' },
      null,
      { id: 'p3', name: '', from: 'claude-sonnet-4' },
    ],
  })
  assert.deepEqual(got, {
    engine: 'claude',
    projects: [
      { id: 'p1', name: 'Client', from: 'claude-opus-4-1' },
      { id: 'p3', name: '', from: 'claude-sonnet-4' },
    ],
  })
  for (const bad of [null, undefined, 'x', {}, { engine: 'gemini', projects: [] }, { engine: 'codex', projects: 'p1' }]) {
    assert.equal(parseRepaired(bad), null, JSON.stringify(bad))
  }
})

test('repairedNames lists each project with its saved model', () => {
  const repaired = parseRepaired({
    engine: 'codex',
    projects: [
      { id: 'p1', name: 'Client', from: 'gpt-gone' },
      { id: 'p3', name: '', from: 'gpt-old' },
    ],
  })
  assert.equal(repairedNames(repaired), 'Client (gpt-gone), p3 (gpt-old)')
})
