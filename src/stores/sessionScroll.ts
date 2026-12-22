import { defineStore } from 'pinia'

/**
 * Where the reader was parked in a session, so reopening it (switching back to
 * its project tab, picking it from History, a reload) lands on the same spot
 * instead of the end of the log.
 *
 * A pixel `scrollTop` cannot be replayed: the history pane only loads a window
 * of the log, and entry heights change with re-wrapping and async rendering. So
 * the position is anchored on the prompt (user turn) at the top of the viewport
 * — identified by its index in the whole session and the byte offset of its
 * record in the log — plus how far the viewport had scrolled past it.
 *
 * Only sessions the reader left mid-way get a memo; leaving at the bottom
 * forgets it, which restores the default "open at the latest output". The
 * memo also notes when the reader left and how the conversation ended then,
 * so a stale or outdated spot gives way to the latest output (lib/sessionLanding).
 */
export interface SessionScrollMemo {
  projectId: string
  /** Index of the anchor prompt in the whole session; -1 = pixel fallback. */
  turnSeq: number
  /** Byte offset of the anchor prompt's record in the log, when known. */
  turnOffset?: number
  /** One-line label of the anchor prompt, to verify it is still the same turn. */
  turnLabel: string
  /** px between the anchor prompt's top and the viewport top. */
  delta: number
  /** Raw scrollTop — only used when there is no prompt to anchor on. */
  scrollTop: number
  updatedAt: number
  /** Epoch ms the reader left the session; absent until they leave it mid-way. */
  leftAt?: number
  /** `tailMark` of the session when the reader left (lib/sessionLanding). */
  leftTail?: string
}

const STORAGE_KEY = 'puppeteer.sessionScroll'
/** Most recent sessions remembered per project. */
const MAX_PER_PROJECT = 10
const MAX_TOTAL = 300
/** A tail mark is 5 short marks; anything longer was not written by this app. */
const MAX_TAIL_LENGTH = 512

function sanitize(raw: unknown): SessionScrollMemo | null {
  if (!raw || typeof raw !== 'object') return null
  const o = raw as Record<string, unknown>
  if (typeof o.projectId !== 'string' || typeof o.turnSeq !== 'number') return null
  return {
    projectId: o.projectId,
    turnSeq: o.turnSeq,
    turnOffset: typeof o.turnOffset === 'number' ? o.turnOffset : undefined,
    turnLabel: typeof o.turnLabel === 'string' ? o.turnLabel : '',
    delta: typeof o.delta === 'number' ? o.delta : 0,
    scrollTop: typeof o.scrollTop === 'number' ? o.scrollTop : 0,
    updatedAt: typeof o.updatedAt === 'number' ? o.updatedAt : 0,
    leftAt: typeof o.leftAt === 'number' && Number.isFinite(o.leftAt) ? o.leftAt : undefined,
    leftTail: typeof o.leftTail === 'string' && o.leftTail.length <= MAX_TAIL_LENGTH ? o.leftTail : undefined,
  }
}

// Read straight from storage on every call rather than caching in memory:
// detached session windows run their own RunView (and their own Pinia), so an
// in-memory copy would overwrite memos another window saved meanwhile.
function load(): Record<string, SessionScrollMemo> {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    const obj = raw ? JSON.parse(raw) : {}
    if (!obj || typeof obj !== 'object' || Array.isArray(obj)) return {}
    const out: Record<string, SessionScrollMemo> = {}
    for (const [k, v] of Object.entries(obj)) {
      const m = sanitize(v)
      if (m) out[k] = m
    }
    return out
  } catch {
    return {}
  }
}

function persist(memos: Record<string, SessionScrollMemo>) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(memos))
  } catch {
    /* storage unavailable or quota exceeded — the position just isn't kept */
  }
}

// Keep the newest MAX_PER_PROJECT memos of each project, and MAX_TOTAL overall.
function prune(memos: Record<string, SessionScrollMemo>) {
  const byNewest = Object.entries(memos).sort((a, b) => b[1].updatedAt - a[1].updatedAt)
  const perProject = new Map<string, number>()
  byNewest.forEach(([runId, m], i) => {
    const n = (perProject.get(m.projectId) ?? 0) + 1
    perProject.set(m.projectId, n)
    if (n > MAX_PER_PROJECT || i >= MAX_TOTAL) delete memos[runId]
  })
}

export const useSessionScrollStore = defineStore('sessionScroll', () => {
  function get(runId: string): SessionScrollMemo | null {
    return (runId && load()[runId]) || null
  }

  // A new capture is a new position: the leave stamp of the old one no longer applies.
  function save(runId: string, memo: Omit<SessionScrollMemo, 'updatedAt' | 'leftAt' | 'leftTail'>) {
    if (!runId) return
    const memos = load()
    memos[runId] = { ...memo, updatedAt: Date.now() }
    prune(memos)
    persist(memos)
  }

  /** Stamp when the reader left `runId` and its tail then; no memo (left at the bottom) → nothing to stamp. */
  function markLeft(runId: string, leftAt: number, leftTail: string | null) {
    const memos = load()
    const memo = memos[runId]
    if (!memo) return
    memo.leftAt = leftAt
    if (leftTail) memo.leftTail = leftTail
    else delete memo.leftTail
    persist(memos)
  }

  function forget(runId: string) {
    const memos = load()
    if (!(runId in memos)) return
    delete memos[runId]
    persist(memos)
  }

  return { get, save, markLeft, forget }
})
