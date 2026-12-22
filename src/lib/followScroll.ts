/**
 * Whether the live output keeps following new output (auto-scroll to the bottom).
 *
 * The decision reads only scrollTop / scrollHeight / clientHeight, never wheel
 * deltas: WKWebView, WebView2 and WebKitGTK report a wheel notch in different
 * units, and a scrollbar drag, PageUp or a slow trackpad have no wheel event at
 * all. Any of those moves scrollTop up, which is the one signal they share.
 */
export type ScrollMetrics = { scrollTop: number; scrollHeight: number; clientHeight: number }

// Sub-pixel rounding and a browser clamping scrollTop leave the bottom a pixel
// or two away; anything within this still counts as "at the bottom".
const BOTTOM_SLACK = 2

export function distanceToBottom(m: ScrollMetrics): number {
  return m.scrollHeight - m.scrollTop - m.clientHeight
}

/**
 * The user scrolled up: scrollTop went down and the view is no longer at the
 * bottom. A composer shrinking after a send also lowers scrollTop (the browser
 * clamps it), but leaves the view at the bottom, so it does not count.
 */
export function isUserScrollUp(prev: ScrollMetrics | null, next: ScrollMetrics): boolean {
  return !!prev && next.scrollTop < prev.scrollTop && distanceToBottom(next) > BOTTOM_SLACK
}

/**
 * The follow flag after a scroll from `prev` to `next`: any upward scroll stops
 * following; it resumes at the very bottom, or on the way down within
 * `threshold` px of it. Content growing or the pane resizing changes nothing.
 */
export function nextStick(stick: boolean, prev: ScrollMetrics | null, next: ScrollMetrics, threshold: number): boolean {
  if (isUserScrollUp(prev, next)) return false
  if (stick) return true
  const dist = distanceToBottom(next)
  if (dist <= BOTTOM_SLACK) return true
  return !!prev && next.scrollTop > prev.scrollTop && dist <= threshold
}

function readMetrics(el: ScrollMetrics): ScrollMetrics {
  return { scrollTop: el.scrollTop, scrollHeight: el.scrollHeight, clientHeight: el.clientHeight }
}

/**
 * Remembers the last measured position so each check compares against it.
 * `scrollTo` is for the app's own scrolls (pinning to the bottom, restoring the
 * reading position after a resize): it records where it landed, so the next
 * check never takes it for the user.
 */
export function createScrollFollow(threshold: number) {
  let last: ScrollMetrics | null = null
  return {
    next(stick: boolean, el: ScrollMetrics): boolean {
      const m = readMetrics(el)
      const stuck = nextStick(stick, last, m, threshold)
      last = m
      return stuck
    },
    scrollTo(el: ScrollMetrics, top: number) {
      el.scrollTop = top
      last = readMetrics(el)
    },
  }
}
