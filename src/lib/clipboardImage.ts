// A pasted image on Linux (AU-33). WebKitGTK puts no image in the `paste` event, for
// Ctrl+V or Ctrl+Shift+V, under X11 or Wayland (QA, WebKitGTK 2.52): the event comes
// with no data, or an empty text/plain. The composer then asks the native clipboard
// (`read_clipboard_image`, local-only) for an `image/png`.
//
// Platform limits, as observed: Ctrl+Shift+V pastes text only on Windows (WebView2
// gives an empty `paste` for an image or a copied file; plain Ctrl+V attaches them).
// A copied file (`text/uri-list`) is not attached on Linux, as on macOS. The Linux read
// asks for `image/png` only: an app offering just `image/jpeg` or `image/bmp` gives nothing.

/** The backend's error when the clipboard's image is over the composer's cap. */
export const CLIPBOARD_IMAGE_TOO_LARGE = 'image_too_large'

/** Which sentence a failed `read_clipboard_image` shows: the backend's codes
 *  (`image_too_large`, `clipboard_timeout`) are never shown raw. */
export function clipboardImageError(err: unknown): 'tooLarge' | 'timeout' | 'readFailed' {
  const text = String(err)
  if (text.includes(CLIPBOARD_IMAGE_TOO_LARGE)) return 'tooLarge'
  if (text.includes('clipboard_timeout')) return 'timeout'
  return 'readFailed'
}

/** Whether the user agent is a Linux desktop one (WebKitGTK), not Android. */
export function isLinuxAgent(userAgent: string): boolean {
  return /linux/i.test(userAgent) && !/android/i.test(userAgent)
}

/**
 * Whether a paste that the composer did not take should ask the native clipboard for
 * an image: only on Linux, and only when the event carried nothing usable (no file, no
 * text, no copied-file list).
 */
export function wantsNativeImage(
  paste: { types: readonly string[]; text: string; files: number },
  linux: boolean,
): boolean {
  return linux && paste.files === 0 && !paste.text && !paste.types.includes('text/uri-list')
}
