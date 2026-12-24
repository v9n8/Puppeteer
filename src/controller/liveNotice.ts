/**
 * Puts `text` into an always-mounted live region (`box` is its ref). A different
 * text is set at once: a change inside a region that exists is announced. The same
 * text again changes nothing, so it is cleared first and set on the next frame, as
 * RunStatusAnnouncer.vue does, and is read again.
 */
export function announce(
  box: { value: string },
  text: string,
  frame: (cb: () => void) => unknown = (cb) => requestAnimationFrame(cb),
): void {
  if (box.value !== text) {
    box.value = text
    return
  }
  box.value = ''
  // Another notice may have been set meanwhile: do not overwrite it.
  frame(() => {
    if (!box.value) box.value = text
  })
}
