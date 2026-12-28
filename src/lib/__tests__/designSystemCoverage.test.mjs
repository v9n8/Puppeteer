// DESIGN_SYSTEM.md is where a screen author looks for a primitive before
// hand-writing one; a primitive missing from it gets re-invented (hand-written
// count chips and skeletons did). Every ui/*.vue must be named there, and so
// must the shared tone tables.
// Run: node --test src/lib/__tests__/designSystemCoverage.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'

const uiDir = new URL('../../components/ui/', import.meta.url)
const doc = readFileSync(new URL('DESIGN_SYSTEM.md', uiDir), 'utf8')
const named = (name) => new RegExp(`\\b${name}\\b`).test(doc)

const primitives = readdirSync(uiDir)
  .filter((f) => f.endsWith('.vue'))
  .map((f) => f.slice(0, -'.vue'.length))

test('ui/ has primitives to check', () => {
  assert.ok(primitives.length > 0)
})

test('DESIGN_SYSTEM.md names every primitive in src/components/ui', () => {
  assert.deepEqual(primitives.filter((name) => !named(name)), [])
})

test('DESIGN_SYSTEM.md names the shared tone tables', () => {
  for (const name of ['runStatusTone', 'diffTone', 'chartTheme', 'useChartTheme']) {
    assert.ok(named(name), `${name} is not in DESIGN_SYSTEM.md`)
  }
})
