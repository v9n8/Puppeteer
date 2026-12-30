// Tests for where a new permission window goes: the smallest slot not held by an
// open or still-closing window, kept for the window's whole life. Counting open
// windows instead put a re-asking run's window exactly on top of another one.
// Run: node --test src/lib/__tests__/permissionWindowSlot.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// Dynamic import so the source tests below still run (and report) when the helper is missing.
const { firstFreeSlot } = await import('../permissionWindowSlot.ts').catch(() => ({}))

const manager = readFileSync(new URL('../../components/PermissionWindowManager.vue', import.meta.url), 'utf8')
const script = manager.slice(0, manager.indexOf('</script>'))

// Body of the first `<head>(...) { ... }` after `head`, found by brace matching.
function bodyOf(head) {
  const start = script.indexOf(head)
  assert.ok(start >= 0, `${head} exists`)
  const open = script.indexOf('{', script.indexOf(')', start))
  let depth = 0
  for (let i = open; i < script.length; i++) {
    if (script[i] === '{') depth++
    else if (script[i] === '}' && --depth === 0) return script.slice(open + 1, i)
  }
  throw new Error(`unbalanced ${head}`)
}

// --- firstFreeSlot ------------------------------------------------------------

test('the smallest slot not in use is picked', () => {
  assert.equal(typeof firstFreeSlot, 'function', 'firstFreeSlot is exported')
  assert.equal(firstFreeSlot([]), 0)
  assert.equal(firstFreeSlot([0, 1]), 2)
  assert.equal(firstFreeSlot([1]), 0)
  assert.equal(firstFreeSlot([0, 2]), 1)
  assert.equal(firstFreeSlot(new Set([0, 1, 3])), 2)
})

test('a run asking again after its window is gone gets its slot back, not the other window\'s', () => {
  assert.equal(typeof firstFreeSlot, 'function', 'firstFreeSlot is exported')
  const open = new Map()
  const closing = new Map()
  const used = () => [...open.values(), ...closing.values()]
  open.set('A', firstFreeSlot(used()))
  open.set('B', firstFreeSlot(used()))
  assert.deepEqual([open.get('A'), open.get('B')], [0, 1])
  // A answered: its window is closing but still on screen, so slot 0 stays taken.
  closing.set('A', open.get('A'))
  open.delete('A')
  assert.equal(firstFreeSlot(used()), 2, 'another run does not land on the closing window')
  // A's window is gone; A asks again.
  closing.delete('A')
  open.set('A', firstFreeSlot(used()))
  assert.equal(open.get('A'), 0, 'not on top of B (slot 1)')
  assert.equal(open.get('B'), 1, 'B never moved')
})

// --- PermissionWindowManager.vue wiring -----------------------------------------

test('reconcile opens a window in the first free slot, not at the open-window count', () => {
  const body = bodyOf('async function reconcile(')
  assert.doesNotMatch(body, /tracked\.size/)
  assert.doesNotMatch(body, /index\+\+/)
  assert.match(body, /openFor\(runId, firstFreeSlot\(usedSlots\(\)\)\)/)
  assert.match(script, /import \{ firstFreeSlot \} from '@\/lib\/permissionWindowSlot'/)
})

test('a closing window keeps its slot until it is gone', () => {
  const used = bodyOf('function usedSlots(')
  assert.match(used, /tracked\.values\(\)/)
  assert.match(used, /closing\.values\(\)/)
  assert.match(script, /const closing = new Map<string, number>\(\)/)
  const close = bodyOf('function closeFor(')
  const untrack = close.indexOf('tracked.delete(runId)')
  assert.ok(untrack >= 0, 'closeFor untracks the run')
  assert.ok(close.indexOf('closing.set(runId, entry.slot)') > untrack, 'closeFor keeps the slot in closing')
})

test('each window keeps the slot it opened in', () => {
  const iface = script.slice(script.indexOf('interface Tracked'), script.indexOf('const tracked'))
  assert.match(iface, /\bslot: number/)
  const open = bodyOf('async function openFor(')
  assert.match(script, /async function openFor\(runId: string, slot: number\)/)
  assert.match(open, /openPermissionWindow\(runId, slot,/)
  assert.match(open.slice(open.indexOf('const entry: Tracked')), /^\s*const entry: Tracked = \{[^}]*\bslot,/)
  assert.doesNotMatch(script, /\.slot\s*=[^=]/, 'no slot is ever reassigned')
})

test('windows opened in the same pass get distinct slots', () => {
  const body = bodyOf('async function reconcile(')
  const loop = body.slice(body.indexOf('for (const runId of map.keys())'))
  assert.ok(loop.indexOf('usedSlots()') > 0, 'used slots are read fresh inside the open loop')
  // A window opened earlier in the pass is already tracked, so its slot counts.
  const open = bodyOf('async function openFor(')
  const set = open.indexOf('tracked.set(runId, entry)')
  assert.ok(set >= 0 && set < open.indexOf('win.once('), 'openFor tracks the window before returning')
})
