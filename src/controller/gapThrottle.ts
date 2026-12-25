// A Host gap notice makes the phone re-pull the run on screen. One replay covers
// every gap reported before it, so a burst of notices is throttled. A notice that
// arrives inside the window reports a newer hole (live frames shed while the
// last replay filled the link), so it defers one replay to the window's end
// instead of being dropped.

export interface GapThrottle {
  /** The Host reported a gap. */
  notice(): void
  /** Forget a deferred replay (the connection closed). */
  cancel(): void
}

export function gapThrottle(fire: () => void, windowMs: number): GapThrottle {
  let lastAt = -Infinity
  let deferred: ReturnType<typeof setTimeout> | null = null
  const replay = () => {
    deferred = null
    lastAt = Date.now()
    fire()
  }
  return {
    notice() {
      // A deferred replay is still to come and covers this gap too.
      if (deferred !== null) return
      const wait = lastAt + windowMs - Date.now()
      if (wait <= 0) replay()
      else deferred = setTimeout(replay, wait)
    },
    cancel() {
      if (deferred !== null) clearTimeout(deferred)
      deferred = null
    },
  }
}
