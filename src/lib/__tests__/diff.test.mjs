// Unit tests for lib/diff.ts (line diff of file-editing tool calls) and the
// badge counts editStats.ts takes from it.
// Run: node --test src/lib/__tests__/diff.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { computeDiff } = await import('../diff.ts')
const { editParts, editStats } = await import('../editStats.ts')

// Seeded PRNG (mulberry32), so a failure replays the same inputs.
function rng(seed) {
  let s = seed >>> 0
  return () => {
    s = (s + 0x6d2b79f5) >>> 0
    let t = s
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}
const pick = (r, n) => Math.floor(r() * n)
const lines = (r, n, alphabet) => Array.from({ length: n }, () => `l${pick(r, alphabet)}`)

// Reference LCS length: the textbook DP with two rolling rows.
function lcsLength(a, b) {
  let prev = new Array(b.length + 1).fill(0)
  for (let i = a.length - 1; i >= 0; i--) {
    const cur = new Array(b.length + 1).fill(0)
    for (let j = b.length - 1; j >= 0; j--) cur[j] = a[i] === b[j] ? prev[j + 1] + 1 : Math.max(prev[j], cur[j + 1])
    prev = cur
  }
  return prev[0]
}

const split = (s) => (s ? (s.endsWith('\n') ? s.slice(0, -1) : s).split('\n') : [])

// The unfolded rows must replay `before` (ctx + del) and `after` (ctx + add)
// with consecutive line numbers, and keep as many ctx rows as the LCS has lines.
function assertExact(before, after, label) {
  const a = split(before)
  const b = split(after)
  const { rows, added, removed } = computeDiff(before, after, { fold: false })
  const old = []
  const neu = []
  for (const r of rows) {
    if (r.type !== 'add') {
      assert.equal(r.oldNo, old.length + 1, `${label}: oldNo`)
      old.push(r.text)
    }
    if (r.type !== 'del') {
      assert.equal(r.newNo, neu.length + 1, `${label}: newNo`)
      neu.push(r.text)
    }
  }
  assert.deepEqual(old, a, `${label}: rows replay before`)
  assert.deepEqual(neu, b, `${label}: rows replay after`)
  const lcs = lcsLength(a, b)
  assert.equal(rows.filter((r) => r.type === 'ctx').length, lcs, `${label}: ctx rows`)
  assert.equal(added, b.length - lcs, `${label}: added`)
  assert.equal(removed, a.length - lcs, `${label}: removed`)
}

// A random edit of `base`: replace, insert and delete a few runs of lines.
function mutate(r, base, edits, alphabet) {
  const out = [...base]
  for (let e = 0; e < edits; e++) {
    const at = pick(r, out.length + 1)
    const del = pick(r, 4)
    out.splice(at, del, ...lines(r, pick(r, 4), alphabet))
  }
  return out
}

test('small random pairs: counts and ctx rows equal the LCS', () => {
  const r = rng(51)
  for (let c = 0; c < 500; c++) {
    const alphabet = 2 + pick(r, 4)
    const a = lines(r, pick(r, 41), alphabet)
    const b = lines(r, pick(r, 41), alphabet)
    assertExact(a.join('\n'), b.join('\n'), `case ${c}`)
  }
})

test('larger random edits (past the small-table size) stay exact', () => {
  const r = rng(5151)
  for (let c = 0; c < 40; c++) {
    const base = lines(r, 600 + pick(r, 600), 50)
    const edited = mutate(r, base, 1 + pick(r, 30), 50)
    assertExact(base.join('\n'), edited.join('\n'), `case ${c}`)
  }
})

test('Claude Edit / MultiEdit / Write parts: each part is exact and the badge adds them up', () => {
  const r = rng(7)
  for (let c = 0; c < 60; c++) {
    const base = lines(r, 5 + pick(r, 200), 8)
    const old1 = base.join('\n')
    const new1 = mutate(r, base, 1 + pick(r, 5), 8).join('\n')
    const old2 = lines(r, pick(r, 30), 4).join('\n')
    const new2 = lines(r, pick(r, 30), 4).join('\n')
    const calls = [
      ['Edit', { file_path: 'a.ts', old_string: old1, new_string: new1 }],
      ['MultiEdit', { file_path: 'a.ts', edits: [{ old_string: old1, new_string: new1 }, { old_string: old2, new_string: new2 }] }],
      ['Write', { file_path: 'a.ts', content: `${new1}\n` }],
    ]
    for (const [name, input] of calls) {
      let added = 0
      let removed = 0
      for (const p of editParts(name, input)) {
        assertExact(p.before, p.after, `${name} ${c}`)
        const d = computeDiff(p.before, p.after)
        added += d.added
        removed += d.removed
      }
      assert.deepEqual(editStats(name, input), { added, removed }, `${name} ${c}: badge`)
    }
  }
})

test('Codex fileChange hunks: each hunk is exact and the badge adds them up', () => {
  const r = rng(11)
  for (let c = 0; c < 60; c++) {
    const head = lines(r, pick(r, 4), 6)
    const tail = lines(r, pick(r, 4), 6)
    const oldMid = lines(r, pick(r, 25), 6)
    const newMid = mutate(r, oldMid, 1 + pick(r, 4), 6)
    // Codex sends one block of `-` lines then one of `+` lines; the diff has to
    // find the lines the two blocks share.
    const hunk = ['@@ -1 +1 @@', ...head.map((l) => ` ${l}`), ...oldMid.map((l) => `-${l}`), ...newMid.map((l) => `+${l}`), ...tail.map((l) => ` ${l}`)]
    const input = { changes: [{ path: 'b.rs', kind: 'update', diff: hunk.join('\n') }, { path: 'c.rs', kind: 'add', diff: newMid.join('\n') }] }
    const parts = editParts('fileChange', input)
    let added = 0
    let removed = 0
    for (const p of parts) {
      assertExact(p.before, p.after, `codex ${c}`)
      const d = computeDiff(p.before, p.after)
      added += d.added
      removed += d.removed
    }
    assert.deepEqual(editStats('fileChange', input), { added, removed }, `codex ${c}: badge`)
  }
})

// No wall-clock cap in these tests: the diff is bounded by its step budget and
// table size, which the exact counts below pin; time fails on a loaded machine.
test('a one-line Edit of a 20 000-line file is one del and one add (head and tail cut first)', (t) => {
  const a = Array.from({ length: 20_000 }, (_, i) => `line ${i}`)
  const b = [...a]
  b[12_345] = 'changed'
  const t0 = performance.now()
  const { rows, added, removed } = computeDiff(a.join('\n'), b.join('\n'), { fold: false })
  const ms = performance.now() - t0
  assert.deepEqual([added, removed], [1, 1])
  const changes = rows.filter((x) => x.type !== 'ctx')
  assert.deepEqual(changes, [
    { type: 'del', text: 'line 12345', oldNo: 12_346 },
    { type: 'add', text: 'changed', newNo: 12_346 },
  ])
  t.diagnostic(`took ${ms.toFixed(1)} ms`)
})

test('the shared head and tail are cut before the middle is diffed', () => {
  // The middle alone (120 × 2 000 lines) is small enough for the exact table
  // once Myers gives up; with the 1 500 shared lines on each side left in, it
  // would not be, and the counts would fall back to a block.
  const r = rng(3)
  const head = Array.from({ length: 1_500 }, (_, i) => `head ${i}`)
  const tail = Array.from({ length: 1_500 }, (_, i) => `tail ${i}`)
  const oldMid = lines(r, 120, 400)
  const newMid = lines(r, 2_000, 400)
  assertExact([...head, ...oldMid, ...tail].join('\n'), [...head, ...newMid, ...tail].join('\n'), 'trimmed')
})

test('a middle Myers cannot finish within budget falls back to the exact table when small', () => {
  const r = rng(4)
  assertExact(lines(r, 100, 300).join('\n'), lines(r, 2_000, 300).join('\n'), 'table')
})

test('two unrelated 5 000-line files: one removed block then one added block', (t) => {
  const a = Array.from({ length: 5_000 }, (_, i) => `old ${i}`)
  const b = Array.from({ length: 5_000 }, (_, i) => `new ${i}`)
  a.unshift('same top')
  b.unshift('same top')
  a.push('same end')
  b.push('same end')
  const t0 = performance.now()
  const { rows, added, removed } = computeDiff(a.join('\n'), b.join('\n'), { fold: false })
  const ms = performance.now() - t0
  assert.deepEqual([added, removed], [5_000, 5_000])
  const kinds = rows.map((x) => x.type)
  assert.equal(kinds[0], 'ctx')
  assert.equal(kinds.at(-1), 'ctx')
  assert.ok(kinds.slice(1, 5_001).every((k) => k === 'del'))
  assert.ok(kinds.slice(5_001, 10_001).every((k) => k === 'add'))
  assert.deepEqual(rows.at(-1), { type: 'ctx', text: 'same end', oldNo: 5_002, newNo: 5_002 })
  t.diagnostic(`took ${ms.toFixed(1)} ms`)
})

test('a large rewrite that still shares many lines stops at the budget and shows a block', (t) => {
  // Thousands of edits apart (past the budget) and too big for the exact
  // table, although an exact diff would keep many of the shared lines.
  const r = rng(9)
  const a = lines(r, 4_000, 20)
  const b = lines(r, 4_000, 20)
  assert.ok(lcsLength(a, b) > 1_000)
  const t0 = performance.now()
  const { added, removed } = computeDiff(a.join('\n'), b.join('\n'), { fold: false })
  const ms = performance.now() - t0
  assert.deepEqual([added, removed], [4_000, 4_000])
  t.diagnostic(`took ${ms.toFixed(1)} ms`)
})

test('empty sides and a trailing newline', () => {
  assert.deepEqual(computeDiff('', 'a\nb\n', { fold: false }), {
    rows: [{ type: 'add', text: 'a', newNo: 1 }, { type: 'add', text: 'b', newNo: 2 }],
    added: 2,
    removed: 0,
  })
  assert.deepEqual(computeDiff('a\n', '', { fold: false }), { rows: [{ type: 'del', text: 'a', oldNo: 1 }], added: 0, removed: 1 })
  assert.deepEqual(computeDiff('', ''), { rows: [], added: 0, removed: 0 })
  const d = computeDiff('a\nb\n', 'a\nc\n', { fold: false })
  assert.deepEqual(d.rows.map((x) => `${x.type}:${x.text}`), ['ctx:a', 'del:b', 'add:c'])
})

test('the badge of a large Write and of an over-budget Edit matches its diff frame', () => {
  const big = Array.from({ length: 8_000 }, (_, i) => `w ${i}`).join('\n')
  const write = { file_path: 'w.ts', content: big }
  const rewrite = {
    file_path: 'w.ts',
    old_string: Array.from({ length: 3_000 }, (_, i) => `o ${i}`).join('\n'),
    new_string: Array.from({ length: 3_000 }, (_, i) => `n ${i}`).join('\n'),
  }
  for (const [name, input] of [['Write', write], ['Edit', rewrite]]) {
    let added = 0
    let removed = 0
    for (const p of editParts(name, input)) {
      // Count what the folded frame actually shows.
      const { rows } = computeDiff(p.before, p.after)
      added += rows.filter((x) => x.type === 'add').length
      removed += rows.filter((x) => x.type === 'del').length
    }
    assert.deepEqual(editStats(name, input), { added, removed }, name)
  }
  assert.deepEqual(editStats('Write', write), { added: 8_000, removed: 0 })
  assert.deepEqual(editStats('Edit', rewrite), { added: 3_000, removed: 3_000 })
})
