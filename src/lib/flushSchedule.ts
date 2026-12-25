// Schedules one drain of the buffered run events. Pure (timers injected) so
// node --test can drive it without a DOM.

/** Timers the scheduler uses; injectable for tests. */
export interface FlushTimers {
  raf: (cb: () => void) => void
  timeout: (cb: () => void, ms: number) => void
  hidden: () => boolean
}

/** rAF can be paused by the WebView at any moment (window hidden after queueing), so a timer always backs it up. */
export const FLUSH_BACKUP_MS = 100
/** Hidden window: no rAF at all; the old 48 ms cadence is kept. */
export const FLUSH_HIDDEN_MS = 48

function browserTimers(): FlushTimers {
  return {
    raf: (cb) => { requestAnimationFrame(cb) },
    timeout: (cb, ms) => { setTimeout(cb, ms) },
    hidden: () => typeof document !== 'undefined' && document.hidden,
  }
}

/** Runs `flush` once: on the next frame, or after the backup timer if that frame never comes. */
export function queueFlush(flush: () => void, timers: FlushTimers = browserTimers()): void {
  let done = false
  const once = () => {
    if (done) return
    done = true
    flush()
  }
  if (timers.hidden()) {
    timers.timeout(once, FLUSH_HIDDEN_MS)
    return
  }
  timers.raf(once)
  timers.timeout(once, FLUSH_BACKUP_MS)
}
