// Unsaved text of a regular note whose clipboard copy was refused. The webview denies
// the clipboard to a window without focus (the note was deleted from another window), so
// the text goes to one localStorage slot instead; the New note form offers it back.
// One slot, the newest wins. Regular notes only: a vault note's text never reaches here.
// Storage is touched only inside try, so a missing / full / blocked localStorage
// degrades to "not kept" instead of throwing. Pure (no Vue / Tauri imports) so
// `node --test` can load it.

export type RescueReason = 'deleted' | 'locked'

export interface RescuedDraft {
  text: string
  why: RescueReason
  /** ms since epoch. */
  at: number
}

const KEY = 'puppeteer.notes.rescuedDraft.v1'

/** True when the text was kept. */
export function saveRescuedDraft(text: string, why: RescueReason): boolean {
  try {
    globalThis.localStorage.setItem(KEY, JSON.stringify({ text, why, at: Date.now() }))
    return true
  } catch {
    return false
  }
}

export function readRescuedDraft(): RescuedDraft | null {
  try {
    const raw = globalThis.localStorage.getItem(KEY)
    if (!raw) return null
    const v: unknown = JSON.parse(raw)
    if (typeof v !== 'object' || v === null) return null
    const { text, why, at } = v as Record<string, unknown>
    if (typeof text !== 'string' || !text) return null
    if (why !== 'deleted' && why !== 'locked') return null
    if (typeof at !== 'number' || !Number.isFinite(at)) return null
    return { text, why, at }
  } catch {
    return null
  }
}

export function clearRescuedDraft(): void {
  try {
    globalThis.localStorage.removeItem(KEY)
  } catch {
    // Storage is blocked: the slot cannot be read either, so nothing is offered again.
  }
}

/** Inverse of the editors' draft text: `# title\n\nbody`, or the body alone. */
export function splitDraftText(text: string): { title: string; content: string } {
  const m = /^# ([^\n]*)\n\n/.exec(text)
  return m ? { title: m[1], content: text.slice(m[0].length) } : { title: '', content: text }
}
