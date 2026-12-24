// Following the side chat's answer while it streams, as the session's own log
// does (lib/followScroll): only while the reader stays at the bottom. Scrolling
// up to read, or a quote's source flashed in the log (useSideChatQuoteJump),
// keeps the place; scrolling back down or sending pins it again, and another
// tab opens at its end.
import { nextTick, watch, type Ref } from 'vue'
import { createScrollFollow } from '@/lib/followScroll'

// Px from the bottom that scrolling down re-pins at, as in the session's log (useRunLog).
const PIN_THRESHOLD = 80

export function useSideChatFollow(
  logEl: Ref<HTMLElement | null>,
  tabKey: () => string | undefined,
  entries: () => readonly { kind: string }[],
  quoteReveal: Ref<unknown>,
) {
  const follow = createScrollFollow(PIN_THRESHOLD)
  let stick = true

  // Set a tick and a frame before the flash scrolls to the source (useSideChatQuoteJump): stop
  // now, so a new entry in between does not pull away, and again after that frame, as the
  // session's log does right before its flash, since a pin's scroll event due in it re-pins.
  watch(quoteReveal, () => {
    stick = false
    void nextTick(() => requestAnimationFrame(() => { stick = false }))
  })
  watch([tabKey, () => entries().length], ([key, count], [prevKey, prevCount]) => {
    // The reader's own prompt pins again, as a send does in the session's log.
    if (key !== prevKey || (count > prevCount && entries()[count - 1]?.kind === 'user')) stick = true
    void nextTick(() => {
      const el = logEl.value
      if (el && stick) follow.scrollTo(el, el.scrollHeight)
    })
  })

  function onLogScroll() {
    const el = logEl.value
    if (el) stick = follow.next(stick, el)
  }

  return { onLogScroll }
}
