// When the chat drafts store writes a changed draft to localStorage. Every
// composer edit used to rewrite the whole drafts map (with the base64 images of
// every session) on each key press, and every other window re-parsed it. Writes
// now wait for a pause in typing, per key, so a changed key is written once
// instead of once per keystroke; `maxWaitMs` bounds what other windows (or a
// crash) miss while typing never pauses. The timers are the global
// setTimeout/clearTimeout so node:test mock.timers can drive them.

export interface PersistQueue {
  /** Write `key` after a pause (or at the latest `maxWaitMs` after the batch began). */
  schedule(key: string): void
  /** Write every pending key now. */
  flush(): void
  /** Write `key` now if it is pending; the others keep waiting. */
  flushKey(key: string): void
  /** Whether `key` changed here and is not written yet. */
  isPending(key: string): boolean
}

export function createPersistQueue(write: (key: string) => void, delayMs = 400, maxWaitMs = 1000): PersistQueue {
  const pending = new Set<string>()
  let idle: ReturnType<typeof setTimeout> | null = null
  let cap: ReturnType<typeof setTimeout> | null = null

  function stop() {
    if (idle) clearTimeout(idle)
    if (cap) clearTimeout(cap)
    idle = null
    cap = null
  }

  function flush() {
    stop()
    const keys = [...pending]
    // Before writing: a written key is never left pending.
    pending.clear()
    for (const key of keys) write(key)
  }

  return {
    schedule(key) {
      pending.add(key)
      if (idle) clearTimeout(idle)
      idle = setTimeout(flush, delayMs)
      cap ??= setTimeout(flush, maxWaitMs)
    },
    flush,
    flushKey(key) {
      if (!pending.delete(key)) return
      if (!pending.size) stop()
      write(key)
    },
    isPending: (key) => pending.has(key),
  }
}

/**
 * Another window's drafts into this window's copy, except the keys still
 * waiting for their write here: those are newer here (changed or deleted).
 * A draft `same` as the one here keeps the object here. Returns the keys whose
 * value here changed: added, replaced or deleted.
 */
export function applyIncomingDrafts<T>(
  memory: Record<string, T>,
  next: Record<string, T>,
  isPending: (key: string) => boolean,
  same: (a: T, b: T) => boolean = Object.is,
): string[] {
  const changed: string[] = []
  for (const key of Object.keys(memory)) {
    if (key in next || isPending(key)) continue
    delete memory[key]
    changed.push(key)
  }
  for (const [key, draft] of Object.entries(next)) {
    if (isPending(key) || (key in memory && same(memory[key], draft))) continue
    memory[key] = draft
    changed.push(key)
  }
  return changed
}
