/**
 * Puts `text` into an always-mounted live region (`box` is its ref; the controller
 * composer and the desktop RunStatusAnnouncer). A different text is set at once: a
 * change inside a region that exists is announced. The same text again changes
 * nothing, so the region is emptied and the text set again after
 * REANNOUNCE_DELAY_MS: screen readers skip a message set back-to-back, and a
 * one-frame gap may never reach the accessibility tree. One pending re-set per
 * region; clearAnnouncement cancels it, so a cleared notice never comes back.
 */
export const REANNOUNCE_DELAY_MS = 100

/** Runs `cb` after `ms`; returns a cancel. Injected by tests (no real timers). */
export type Schedule = (cb: () => void, ms: number) => () => void

const later: Schedule = (cb, ms) => {
  const id = setTimeout(cb, ms)
  return () => clearTimeout(id)
}

// Keyed by the region's ref, so callers keep the plain `announce(ref, text)` shape
// and an entry goes away with its component.
const pending = new WeakMap<{ value: string }, { text: string; cancel: () => void }>()

/** Cancels the region's pending re-set; returns the text it would have put back ('' if none). */
function cancelPending(box: { value: string }): string {
  const p = pending.get(box)
  if (!p) return ''
  p.cancel()
  pending.delete(box)
  return p.text
}

export function announce(box: { value: string }, text: string, schedule: Schedule = later): void {
  // While a re-set is pending the region is empty but about to show its text: compare with that.
  const comingBack = cancelPending(box)
  const shown = box.value || comingBack
  if (shown !== text) {
    box.value = text
    return
  }
  box.value = ''
  pending.set(box, {
    text,
    cancel: schedule(() => {
      pending.delete(box)
      // Another notice may have been written directly meanwhile: do not overwrite it.
      if (!box.value) box.value = text
    }, REANNOUNCE_DELAY_MS),
  })
}

/** Empties the region and cancels its pending re-set, so a cleared notice never comes back. Also the unmount path. */
export function clearAnnouncement(box: { value: string }): void {
  cancelPending(box)
  box.value = ''
}
