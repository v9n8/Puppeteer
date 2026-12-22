// A setInterval that sleeps while the window is hidden. Closing the main window
// only hides it, so background polls (Remote Control status, open windows,
// background processes, relative-time clocks…) would keep calling IPC and
// waking the CPU with no one to show the result to. When the window shows
// again the callback runs once at once (its data is stale) and the interval
// restarts.
//
// Only `document.hidden` is trusted: a WebView that never reports the window as
// hidden (WebView2 / WebKitGTK are unverified) keeps polling as before, which is
// today's behaviour, so there is nothing to regress.
//
// Free of Vue / Tauri / `@/` imports so `node --test` can load it; the
// visibility source is injectable for the same reason.

export interface VisibilitySource {
  isHidden(): boolean
  /** Subscribe to visibility changes; returns the unsubscribe function. */
  onChange(cb: () => void): () => void
}

/** The page's own visibility (`document.hidden`), or null outside a browser. */
export function documentVisibility(): VisibilitySource | null {
  if (typeof document === 'undefined') return null
  return {
    isHidden: () => document.hidden,
    onChange(cb) {
      document.addEventListener('visibilitychange', cb)
      return () => document.removeEventListener('visibilitychange', cb)
    },
  }
}

export interface VisibleIntervalOptions {
  /** Defaults to `documentVisibility()`; with no source the interval always runs. */
  source?: VisibilitySource | null
  /** Call `fn` right away when the window shows again. Default true. */
  refreshOnVisible?: boolean
}

/**
 * Call `fn` every `ms` while the window is visible. Does not call `fn` up
 * front: callers already load once themselves. Returns the stop function.
 */
export function visibleInterval(
  fn: () => void,
  ms: number,
  opts: VisibleIntervalOptions = {},
): () => void {
  const source = opts.source === undefined ? documentVisibility() : opts.source
  const refreshOnVisible = opts.refreshOnVisible ?? true
  let timer: ReturnType<typeof setInterval> | null = null
  let stopped = false

  const start = () => {
    if (timer === null) timer = setInterval(fn, ms)
  }
  const pause = () => {
    if (timer !== null) clearInterval(timer)
    timer = null
  }

  if (!source?.isHidden()) start()
  const unsubscribe = source?.onChange(() => {
    if (stopped) return
    if (source.isHidden()) {
      pause()
    } else if (timer === null) {
      // Restart first, so a catch-up call that throws cannot kill the poll.
      start()
      if (refreshOnVisible) fn()
    }
  })

  return () => {
    if (stopped) return
    stopped = true
    pause()
    unsubscribe?.()
  }
}
