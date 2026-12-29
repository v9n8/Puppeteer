// A running sub-agent used `primary`, which changes with the user's colour
// theme and can match warning / destructive. "Running" is `info` everywhere
// else (runStatusTone), so the sub-agent views follow it; a tool or todo that
// is busy inside the turn stays `warning` on purpose, and the doc says so.
// Run: node --test src/lib/__tests__/subagentRunningTone.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const sessions = new URL('../../components/sessions/', import.meta.url)
const read = (name) => readFileSync(new URL(name, sessions), 'utf8')

test('collapsed rail: a running sub-agent pulses in info, not primary', () => {
  const block = read('SubagentPanel.vue').match(/const RAIL_CLASS[^}]*\}/)?.[0]
  assert.ok(block, 'RAIL_CLASS block not found')
  assert.match(block, /running: 'text-info animate-pulse'/)
  assert.doesNotMatch(block, /text-primary/)
})

test('expanded list and detail: the running spinner is info, not primary', () => {
  const src = read('SubagentStateIcon.vue')
  assert.match(src, /state === 'running'" size="xs" class="[^"]*text-info/)
  assert.doesNotMatch(src, /text-primary/)
})

test('running tool and in-progress todo keep warning', () => {
  const src = read('StreamToolEntry.vue')
  assert.match(src, /text-2xs text-warning animate-pulse/)
  assert.match(src, /status === 'in_progress'" class="[^"]*text-warning animate-pulse/)
})

test('DESIGN_SYSTEM.md documents the transcript in-progress tones', () => {
  const doc = readFileSync(new URL('../../components/ui/DESIGN_SYSTEM.md', import.meta.url), 'utf8')
  const row = doc.split('\n').find((l) => l.startsWith('| Transcript in-progress |'))
  assert.ok(row, 'Transcript in-progress row not found')
  for (const word of ['SubagentPanel', 'info', 'StreamToolEntry', 'warning']) {
    assert.match(row, new RegExp(`\\b${word}\\b`))
  }
})
