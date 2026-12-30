// Tests for where a new permission window goes: the smallest slot not held by an
// open or still-closing window, kept for the window's whole life. Counting open
// windows instead put a re-asking run's window exactly on top of another one.
// Then where that slot sits: slots fill the right edge leftward and wrap into rows
// lower down, so no window opens off its monitor.
// Run: node --test src/lib/__tests__/permissionWindowSlot.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

// Dynamic import so the source tests below still run (and report) when the helper is missing.
const { firstFreeSlot, permissionWindowPlacement, PERMISSION_WINDOW_MIN_HEIGHT } = await import('../permissionWindowSlot.ts').catch(() => ({}))

const manager = readFileSync(new URL('../../components/PermissionWindowManager.vue', import.meta.url), 'utf8')
const script = manager.slice(0, manager.indexOf('</script>'))

const slotSource = readFileSync(new URL('../permissionWindowSlot.ts', import.meta.url), 'utf8')
const windowSource = readFileSync(new URL('../permissionWindow.ts', import.meta.url), 'utf8')

// Body of the first `<head>(...) { ... }` after `head`, found by brace matching.
function bodyOf(head, src = script) {
  const start = src.indexOf(head)
  assert.ok(start >= 0, `${head} exists`)
  const open = src.indexOf('{', src.indexOf(')', start))
  let depth = 0
  for (let i = open; i < src.length; i++) {
    if (src[i] === '{') depth++
    else if (src[i] === '}' && --depth === 0) return src.slice(open + 1, i)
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

// --- permissionWindowPlacement ------------------------------------------------

const WIDTH = 460
const STEP = 472 // width + gap between columns
const ROW = 40

const M1920 = { x: 0, y: 0, width: 1920, height: 1080 }
const M1512 = { x: 0, y: 0, width: 1512, height: 982 }
const MLEFT = { x: -1920, y: 0, width: 1920, height: 1080 }
const MTINY = { x: 0, y: 0, width: 400, height: 300 }
const MONITORS = [M1920, M1512, MLEFT, MTINY]
// Short monitors, where every wrapped row used to clamp to the same y.
const M1366 = { x: 0, y: 0, width: 1366, height: 768 }
const M1280x800 = { x: 0, y: 0, width: 1280, height: 800 }
const M1280x720 = { x: 0, y: 0, width: 1280, height: 720 }
const M955 = { x: 0, y: 0, width: 955, height: 300 }
const ALL_MONITORS = [...MONITORS, M1366, M1280x800, M1280x720, M955]

// The dock the window got before wrapping: right edge, margin 24, height capped at
// 720 and centred. Row 0 must stay exactly here.
function todayDock(m, width = WIDTH, margin = 24, maxHeight = 720) {
  const height = Math.round(Math.min(m.height - margin * 2, maxHeight))
  return {
    x: Math.round(m.x + m.width - width - margin),
    y: Math.round(m.y + (m.height - height) / 2),
    height,
  }
}

const capacity = (m) => Math.max(1, 1 + Math.floor((m.width - 24 - WIDTH) / STEP))

// The placement before rows got shorter: full height, y clamped so the bottom stays
// on the monitor. Row 0 and every row it did not clamp must stay exactly here.
function pw08(slot, m) {
  const height = Math.round(Math.min(m.height - 48, 720))
  const dockX = Math.round(m.x + m.width - WIDTH - 24)
  const dockY = Math.round(m.y + (m.height - height) / 2)
  const cap = capacity(m)
  const col = slot % cap
  const row = Math.floor(slot / cap)
  const maxY = Math.floor(m.y + m.height - height)
  const y = Math.max(Math.ceil(m.y), Math.min(dockY + row * ROW, maxY))
  return { x: dockX - col * STEP, y, height }
}

const place = (slot, m) => {
  assert.equal(typeof permissionWindowPlacement, 'function', 'permissionWindowPlacement is exported')
  const { x, y, height } = permissionWindowPlacement(slot, m)
  return { x, y, height }
}

function pos(slot, m) {
  assert.equal(typeof permissionWindowPlacement, 'function', 'permissionWindowPlacement is exported')
  const { x, y } = permissionWindowPlacement(slot, m)
  return { x, y }
}

test('the placement is a pure function in an import-free module', () => {
  assert.equal(typeof permissionWindowPlacement, 'function', 'permissionWindowPlacement is exported')
  const p = permissionWindowPlacement(0, M1920)
  assert.ok(Number.isFinite(p.x) && Number.isFinite(p.y))
  assert.doesNotMatch(slotSource, /^\s*import\b/m, 'no imports, so node --test can load it')
})

test('a row holds 4 windows on a 1920 monitor and 3 on a 1512 one', () => {
  assert.deepEqual(pos(3, M1920), { x: 20, y: 180 })
  assert.equal(pos(4, M1920).x, 1436, 'slot 4 wraps')
  assert.deepEqual(pos(2, M1512), { x: 84, y: 131 })
  assert.equal(pos(3, M1512).x, 1028, 'slot 3 wraps')
})

test('wrapped slots sit over row 0\'s columns, 40 px lower per row', () => {
  assert.deepEqual(pos(4, M1920), { x: 1436, y: 220 })
  assert.deepEqual(pos(5, M1920), { x: 964, y: 220 })
  assert.deepEqual(pos(8, M1920), { x: 1436, y: 260 })
  assert.deepEqual(pos(3, M1512), { x: 1028, y: 171 })
  assert.deepEqual(pos(8, M1512), { x: 84, y: 211 })
  for (const m of [M1920, M1512]) {
    const cap = capacity(m)
    const maxY = m.y + m.height - todayDock(m).height
    for (let s = 0; s <= 20; s++) {
      const p = pos(s, m)
      assert.equal(p.x, pos(s % cap, m).x, `slot ${s} x on ${m.width}`)
      const y = pos(0, m).y + Math.floor(s / cap) * ROW
      if (y <= maxY) assert.equal(p.y, y, `slot ${s} y on ${m.width}`)
    }
  }
})

test('every window stays inside its monitor horizontally', () => {
  // MTINY is narrower than one window, so its column starts left of it (known limit).
  for (const m of ALL_MONITORS.filter((m) => m !== MTINY)) {
    for (let s = 0; s <= 8; s++) {
      const { x } = pos(s, m)
      assert.ok(x >= m.x, `slot ${s} left edge on ${m.x},${m.width}: ${x}`)
      assert.ok(x + WIDTH <= m.x + m.width, `slot ${s} right edge on ${m.x},${m.width}: ${x}`)
    }
  }
})

test('rows that run past the bottom are made shorter, still on the monitor', () => {
  assert.equal(pos(12, M1512).y, 291, 'not 262, shorter instead')
  for (const m of MONITORS) {
    for (let s = 0; s <= 30; s++) {
      const { y, height } = permissionWindowPlacement(s, m)
      assert.ok(y >= m.y && y + height <= m.y + m.height, `slot ${s} y ${y} height ${height} on ${m.width}x${m.height}`)
    }
  }
})

test('row 0 is exactly where windows opened before', () => {
  const docks = new Map([[M1920, [1436, 180]], [M1512, [1028, 131]], [MLEFT, [-484, 180]], [MTINY, [-84, 24]]])
  for (const m of MONITORS) {
    const dock = todayDock(m)
    assert.deepEqual(pos(0, m), { x: dock.x, y: dock.y })
    assert.deepEqual([dock.x, dock.y], docks.get(m))
    assert.equal(permissionWindowPlacement(0, m).height, dock.height)
    for (let s = 0; s < capacity(m); s++) {
      assert.deepEqual(pos(s, m), { x: dock.x - s * STEP, y: dock.y }, `slot ${s} on ${m.width}`)
      assert.equal(permissionWindowPlacement(s, m).height, dock.height)
    }
  }
})

test('a monitor away from the origin gives the same layout, shifted', () => {
  assert.deepEqual(pos(3, MLEFT), { x: -1900, y: 180 })
  assert.deepEqual(pos(4, MLEFT), { x: -484, y: 220 })
  for (const [dx, dy] of [[-1920, 0], [0, 300], [-1920, -200]]) {
    const m = { ...M1920, x: dx, y: dy }
    const height = todayDock(m).height
    for (let s = 0; s <= 12; s++) {
      const base = pos(s, M1920)
      const p = pos(s, m)
      assert.deepEqual(p, { x: base.x + dx, y: base.y + dy }, `slot ${s} at ${dx},${dy}`)
      assert.ok(p.x >= m.x && p.x + WIDTH <= m.x + m.width)
      assert.ok(p.y >= m.y && p.y <= m.y + m.height - height)
    }
  }
})

test('a monitor too narrow for two columns stacks every window in one column', () => {
  for (const width of [955, 483, 400, 1]) {
    for (const height of [300, 1080]) {
      const m = { x: 0, y: 0, width, height }
      // On 300 px a lower row can't get shorter, so it steps left (tested below).
      if (height === 1080) assert.equal(pos(1, m).x, pos(0, m).x, `width ${width}`)
      for (let s = 0; s <= 10; s++) {
        const p = permissionWindowPlacement(s, m)
        assert.ok(Number.isFinite(p.x) && Number.isFinite(p.y) && Number.isFinite(p.height), `slot ${s} on ${width}x${height}`)
      }
    }
  }
  for (let s = 0; s <= 10; s++) assert.equal(pos(s, MTINY).x, -84)
  assert.equal(pos(0, MTINY).y, 24)
  assert.equal(pos(1, MTINY).y, 48, '64 clamped')
  const m956 = { x: 0, y: 0, width: 956, height: 1080 }
  assert.equal(pos(1, m956).x, todayDock(m956).x - STEP, 'width 956 fits a second column')
})

// --- shorter lower rows ----------------------------------------------------------

test('row 0 keeps its place and height on every monitor', () => {
  for (const m of ALL_MONITORS) {
    for (let s = 0; s < capacity(m); s++) {
      assert.deepEqual(place(s, m), pw08(s, m), `slot ${s} on ${m.width}x${m.height}`)
    }
  }
})

test('a row that fitted before keeps its place and height', () => {
  for (const m of ALL_MONITORS) {
    const h0 = pw08(0, m).height
    const lastFit = Math.floor(m.y + m.height) - h0
    for (let s = 0; s <= 30; s++) {
      const row = Math.floor(s / capacity(m))
      if (pw08(0, m).y + row * ROW > lastFit) continue
      assert.deepEqual(place(s, m), pw08(s, m), `slot ${s} on ${m.width}x${m.height}`)
    }
  }
  for (let s = 0; s <= 8; s++) assert.equal(place(s, M1512).height, 720, `slot ${s} on 1512`)
  for (let s = 0; s <= 12; s++) assert.equal(place(s, M1920).height, 720, `slot ${s} on 1920`)
})

test('a row that would run past the bottom keeps the 40 px step and gets shorter', () => {
  assert.deepEqual(place(2, M1366), { x: 882, y: 64, height: 704 })
  assert.deepEqual(place(3, M1366), { x: 410, y: 64, height: 704 })
  assert.deepEqual(place(8, M1366), { x: 882, y: 184, height: 584 })
  assert.deepEqual(place(2, M1280x800), { x: 796, y: 80, height: 720 })
  assert.deepEqual(place(4, M1280x800), { x: 796, y: 120, height: 680 })
  assert.deepEqual(place(8, M1280x800), { x: 796, y: 200, height: 600 })
  assert.deepEqual(place(2, M1280x720), { x: 796, y: 64, height: 656 })
  assert.deepEqual(place(8, M1280x720), { x: 796, y: 184, height: 536 })
  assert.deepEqual(place(12, M1512), { x: 1028, y: 291, height: 691 })
})

test('every window stays on its monitor and between the min and max height', () => {
  for (const m of ALL_MONITORS) {
    const h0 = pw08(0, m).height
    const shortest = Math.min(PERMISSION_WINDOW_MIN_HEIGHT, h0)
    for (let s = 0; s <= 30; s++) {
      const { x, y, height } = place(s, m)
      const at = `slot ${s} on ${m.width}x${m.height}: ${x},${y} h ${height}`
      assert.ok(Number.isInteger(x) && Number.isInteger(y) && Number.isInteger(height), at)
      assert.ok(y >= m.y && y + height <= m.y + m.height, at)
      assert.ok(height >= shortest && height <= h0, at)
    }
  }
})

test('a row that can\'t get shorter holds y and steps left, never off the monitor', () => {
  assert.deepEqual(place(0, M955), { x: 471, y: 24, height: 252 })
  assert.deepEqual(place(1, M955), { x: 431, y: 48, height: 252 })
  assert.deepEqual(place(2, M955), { x: 391, y: 48, height: 252 })
  assert.deepEqual(place(12, M955), { x: 0, y: 48, height: 252 })
  // A column already left of the monitor stays where it was.
  for (let s = 0; s <= 10; s++) assert.equal(place(s, MTINY).x, -84, `slot ${s} on 400x300`)
  assert.deepEqual(place(1, MTINY), { x: -84, y: 48, height: 252 })
})

test('no two of 9 windows sit on the same spot', () => {
  const distinct = (m) => {
    const keys = new Set()
    for (let s = 0; s <= 8; s++) {
      const { x, y } = permissionWindowPlacement(s, m)
      keys.add(`${x},${y}`)
    }
    return keys.size === 9
  }
  for (const m of [M1366, M1280x800, M1280x720, M1512, M1920]) {
    assert.ok(distinct(m), `${m.width}x${m.height}`)
  }
  let firstBad = null
  for (let width = 1280; width <= 3840 && !firstBad; width++) {
    for (let height = 720; height <= 2160; height += 7) {
      if (!distinct({ x: 0, y: 0, width, height })) { firstBad = `${width}x${height}`; break }
    }
  }
  assert.equal(firstBad, null, `first monitor with two windows on one spot: ${firstBad}`)
})

// --- permissionWindow.ts wiring -----------------------------------------------

test('a new window takes its x / y from the placement of its slot', () => {
  assert.match(windowSource, /import \{[^}]*\bpermissionWindowPlacement\b[^}]*\} from '@\/lib\/permissionWindowSlot'/)
  assert.match(windowSource, /import \{[^}]*\bPERMISSION_WINDOW_WIDTH\b[^}]*\} from '@\/lib\/permissionWindowSlot'/)
  assert.match(windowSource, /import \{[^}]*\bcurrentMonitorBounds\b[^}]*\} from '@\/lib\/windowCascade'/)
  const body = bodyOf('export async function openPermissionWindow(', windowSource)
  assert.match(body, /permissionWindowPlacement\(slot, monitor\)/)
  assert.match(body, /width: PERMISSION_WINDOW_WIDTH,/)
  assert.match(body, /height: place\?\.height \?\? 640,/)
  assert.doesNotMatch(windowSource, /dockRightOnCurrentMonitor/)
  assert.doesNotMatch(windowSource, /\bshift\b/)
  assert.doesNotMatch(windowSource, /indexFromRight/)
})

test('the window\'s min height is the one the placement shrinks to', () => {
  assert.equal(PERMISSION_WINDOW_MIN_HEIGHT, 320)
  assert.match(windowSource, /import \{[^}]*\bPERMISSION_WINDOW_MIN_HEIGHT\b[^}]*\} from '@\/lib\/permissionWindowSlot'/)
  const body = bodyOf('export async function openPermissionWindow(', windowSource)
  assert.match(body, /minHeight: PERMISSION_WINDOW_MIN_HEIGHT,/)
  assert.match(body, /height: place\?\.height \?\? 640,/)
})

test('an unknown monitor passes no x / y, as before', () => {
  const body = bodyOf('export async function openPermissionWindow(', windowSource)
  assert.match(body, /monitor \? permissionWindowPlacement\(/)
  assert.ok(body.includes('...(place ? { x: place.x, y: place.y } : {})'), 'x / y only with a placement')
  assert.equal(body.split('currentMonitorBounds()').length - 1, 1, 'the monitor is read once')
})
