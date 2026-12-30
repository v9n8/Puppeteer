// Whether two composer drafts show something different. A composer takes
// another window's draft of the session on screen only on a real difference:
// a storage event parses every stored draft again, and putting back the same
// content would move the caret under the user's hands. Called only when another
// window's change arrives (and at the end of an edit or a send), never per
// keystroke; images are compared by their strings, never encoded.
// Only `import type`: node --test loads this file as is.
import type { ChatDraft } from '@/stores/chatDrafts'

function sameList<T>(a: readonly T[], b: readonly T[], same: (x: T, y: T) => boolean): boolean {
  return a.length === b.length && a.every((x, i) => same(x, b[i]))
}

function sameValue(x: unknown, y: unknown): boolean {
  if (x === y) return true
  if (!x || !y || typeof x !== 'object' || typeof y !== 'object') return false
  // One level deep: a file quote's `lines`.
  const a = x as Record<string, unknown>
  const b = y as Record<string, unknown>
  return Object.keys({ ...a, ...b }).every((k) => a[k] === b[k])
}

// Storage keeps neither a card's `origin` nor an empty note (sanitizeDraftQuotes):
// a difference in those alone would only drop them from the composer.
function sameQuote(x: object, y: object): boolean {
  const a = x as Record<string, unknown>
  const b = y as Record<string, unknown>
  return Object.keys({ ...a, ...b }).every((k) => {
    if (k === 'origin') return true
    if (k === 'note') return (a.note || '') === (b.note || '')
    return sameValue(a[k], b[k])
  })
}

/** True when the two drafts show something different (text, images, files, quote cards, side chat chips). */
export function draftsDiffer(a: ChatDraft, b: ChatDraft): boolean {
  return !(
    a.text === b.text &&
    sameList(a.images, b.images, (x, y) => x.media_type === y.media_type && x.data === y.data) &&
    // The name is derived from the path.
    sameList(a.files, b.files, (x, y) => x.path === y.path) &&
    sameList(a.quotes ?? [], b.quotes ?? [], sameQuote) &&
    sameList(a.sideChats ?? [], b.sideChats ?? [], (x, y) => x === y)
  )
}
