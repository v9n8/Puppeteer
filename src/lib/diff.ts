// Line-level diff used to render Edit/MultiEdit/Write tool calls as a
// unified, GitHub-style diff and to count their +added / −removed lines.
// Kept dependency-free and on the main thread, so the work per call is
// bounded: the common head and tail are cut first (an Edit of a large file
// shares almost all of it), the middle goes through Myers' O(ND) walk under a
// step budget, then an exact table if the middle is small, else a plain block
// diff of the middle.

export type DiffRow =
  | { type: 'ctx' | 'add' | 'del'; text: string; oldNo?: number; newNo?: number }
  | { type: 'fold'; count: number }

export interface DiffResult {
  rows: DiffRow[]
  added: number
  removed: number
}

// Myers' steps before giving up on the middle. A million steps take a few ms
// and cap the saved V vectors at ~2 million ints (8 MB). The k-loop alone
// costs ~D²/2 steps, where D counts removed plus added lines, and matching
// lines spend steps too: D stays under ~1 400 (a rewrite of 800 lines has
// D ≈ 1 600 and already falls back).
const MYERS_BUDGET = 1_000_000
// Largest middle the exact O(n·m) table may take once Myers gives up: 250 000
// cells is 1 MB and well under a frame. Past it the middle shows as one
// removed block and one added block.
const TABLE_CELLS = 250_000

// One op per row of the edit script.
const CTX = 0
const DEL = 1
const ADD = 2

/**
 * Shortest edit script of `a[lo..hiA)` → `b[lo..hiB)` by Myers' greedy walk,
 * or null once it has spent `MYERS_BUDGET` steps. A shortest script keeps an
 * LCS, so the counts equal the table's. The V vector of every round is kept
 * (O(D²) ints) to walk the path back.
 */
function myersOps(a: string[], b: string[], lo: number, hiA: number, hiB: number): number[] | null {
  const n = hiA - lo
  const m = hiB - lo
  const off = n + m + 1
  const v = new Int32Array(2 * off + 1)
  const trace: Int32Array[] = []
  let work = 0
  for (let d = 0; d <= n + m; d++) {
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[off + k - 1] < v[off + k + 1]) ? v[off + k + 1] : v[off + k - 1] + 1
      let y = x - k
      while (x < n && y < m && a[lo + x] === b[lo + y]) {
        x++
        y++
        work++
      }
      v[off + k] = x
      if (x >= n && y >= m) return myersPath(trace, d, n, m)
    }
    // Round d's furthest x per diagonal k, stored at index k + d.
    trace.push(v.slice(off - d, off + d + 1))
    work += d + 1
    if (work > MYERS_BUDGET) return null
  }
  return null
}

// Walk from (n, m) back to (0, 0), replaying the choice each round made.
function myersPath(trace: Int32Array[], dEnd: number, n: number, m: number): number[] {
  const ops: number[] = []
  let x = n
  let y = m
  for (let d = dEnd; d > 0; d--) {
    const prev = trace[d - 1]
    const at = (k: number) => prev[k + d - 1]
    const k = x - y
    const down = k === -d || (k !== d && at(k - 1) < at(k + 1))
    const prevK = down ? k + 1 : k - 1
    const prevX = at(prevK)
    const startX = down ? prevX : prevX + 1
    while (x > startX) {
      ops.push(CTX)
      x--
      y--
    }
    ops.push(down ? ADD : DEL)
    x = prevX
    y = prevX - prevK
  }
  for (; x > 0; x--) ops.push(CTX)
  return ops.reverse()
}

// The exact LCS table for a small middle; a removal goes before an addition.
function tableOps(a: string[], b: string[], lo: number, hiA: number, hiB: number): number[] {
  const n = hiA - lo
  const m = hiB - lo
  const w = m + 1
  // dp[i·w + j] = LCS length of a[lo+i:hiA] and b[lo+j:hiB].
  const dp = new Uint32Array((n + 1) * w)
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      dp[i * w + j] = a[lo + i] === b[lo + j] ? dp[(i + 1) * w + j + 1] + 1 : Math.max(dp[(i + 1) * w + j], dp[i * w + j + 1])
    }
  }
  const ops: number[] = []
  let i = 0
  let j = 0
  while (i < n && j < m) {
    if (a[lo + i] === b[lo + j]) {
      ops.push(CTX)
      i++
      j++
    } else if (dp[(i + 1) * w + j] >= dp[i * w + j + 1]) {
      ops.push(DEL)
      i++
    } else {
      ops.push(ADD)
      j++
    }
  }
  for (; i < n; i++) ops.push(DEL)
  for (; j < m; j++) ops.push(ADD)
  return ops
}

function diffOps(a: string[], b: string[]): number[] {
  const n = a.length
  const m = b.length
  // The shared head and tail are always part of an LCS.
  let lo = 0
  while (lo < n && lo < m && a[lo] === b[lo]) lo++
  let hiA = n
  let hiB = m
  while (hiA > lo && hiB > lo && a[hiA - 1] === b[hiB - 1]) {
    hiA--
    hiB--
  }
  const ops: number[] = new Array(lo).fill(CTX)
  let mid: number[] | null = null
  if (hiA > lo && hiB > lo) {
    mid = myersOps(a, b, lo, hiA, hiB)
    if (!mid && (hiA - lo) * (hiB - lo) <= TABLE_CELLS) mid = tableOps(a, b, lo, hiA, hiB)
  }
  if (mid) for (const op of mid) ops.push(op)
  else {
    for (let i = lo; i < hiA; i++) ops.push(DEL)
    for (let j = lo; j < hiB; j++) ops.push(ADD)
  }
  for (let i = hiA; i < n; i++) ops.push(CTX)
  return ops
}

// Collapse long runs of unchanged lines, keeping `context` lines of padding
// around each change so the reader still sees where a hunk sits.
function foldRows(rows: DiffRow[], context: number): DiffRow[] {
  const keep = new Array(rows.length).fill(false)
  rows.forEach((r, idx) => {
    if (r.type !== 'ctx') {
      const from = Math.max(0, idx - context)
      const to = Math.min(rows.length - 1, idx + context)
      for (let k = from; k <= to; k++) keep[k] = true
    }
  })
  const out: DiffRow[] = []
  let i = 0
  while (i < rows.length) {
    if (keep[i]) {
      out.push(rows[i])
      i++
    } else {
      let j = i
      while (j < rows.length && !keep[j]) j++
      out.push({ type: 'fold', count: j - i })
      i = j
    }
  }
  return out
}

function splitLines(s: string): string[] {
  if (!s) return []
  // Drop a single trailing newline so a file ending in "\n" doesn't render a
  // spurious blank final row.
  const t = s.endsWith('\n') ? s.slice(0, -1) : s
  return t.split('\n')
}

/**
 * Just the +added / −removed counts `computeDiff` reports, from the same edit
 * script but without building rows, so a badge always matches its diff.
 */
export function diffStats(before: string, after: string): { added: number; removed: number } {
  let added = 0
  let removed = 0
  for (const op of diffOps(splitLines(before), splitLines(after))) {
    if (op === ADD) added++
    else if (op === DEL) removed++
  }
  return { added, removed }
}

export function computeDiff(
  before: string,
  after: string,
  opts: { context?: number; fold?: boolean } = {},
): DiffResult {
  const a = splitLines(before)
  const b = splitLines(after)
  const rows: DiffRow[] = []
  let i = 0
  let j = 0
  for (const op of diffOps(a, b)) {
    if (op === CTX) {
      rows.push({ type: 'ctx', text: a[i], oldNo: i + 1, newNo: j + 1 })
      i++
      j++
    } else if (op === DEL) {
      rows.push({ type: 'del', text: a[i], oldNo: i + 1 })
      i++
    } else {
      rows.push({ type: 'add', text: b[j], newNo: j + 1 })
      j++
    }
  }
  const added = rows.reduce((n, r) => (r.type === 'add' ? n + 1 : n), 0)
  const removed = rows.reduce((n, r) => (r.type === 'del' ? n + 1 : n), 0)
  const display = opts.fold === false ? rows : foldRows(rows, opts.context ?? 3)
  return { rows: display, added, removed }
}
