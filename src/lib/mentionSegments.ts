// Split the composer text into plain runs and mentions (`@path`, a cached PR's
// `owner/repo#N`), so the overlay behind the textarea (VF-13) can draw a chip
// under each mention that names something real. The pieces join back to
// exactly the input: the overlay must lay out character for character like
// the textarea it sits under.
import { TRAILING_PUNCT } from './fileLinks.ts'

export interface MentionSegment {
  text: string
  mention: boolean
}

// Past this the overlay would double a very long paste in the DOM for little use.
export const MENTION_OVERLAY_MAX_CHARS = 20000

// Same rule as the `@` popup (useRunComposer detectMention): the `@` starts the
// text or follows whitespace, and the token runs to the next whitespace. A token
// without the `@` is a chip only when `isPrRef` knows it (`owner/repo#N`).
const TOKEN_RE = /(?<=^|\s)(@?)(\S+)/g

export function splitMentions(
  text: string,
  resolve: (raw: string) => string | null,
  isPrRef?: (token: string) => boolean,
): MentionSegment[] {
  if (!text) return []
  const mayHaveChip = text.includes('@') || (!!isPrRef && text.includes('#'))
  if (text.length > MENTION_OVERLAY_MAX_CHARS || !mayHaveChip) return [{ text, mention: false }]
  const out: MentionSegment[] = []
  let last = 0
  for (const m of text.matchAll(TOKEN_RE)) {
    const at = m[1]
    // Punctuation closing the sentence stays outside the chip.
    const token = m[2].replace(TRAILING_PUNCT, '')
    if (!token) continue
    if (at ? resolve(token) === null : !isPrRef?.(token)) continue
    const start = m.index
    const end = start + at.length + token.length
    if (start > last) out.push({ text: text.slice(last, start), mention: false })
    out.push({ text: text.slice(start, end), mention: true })
    last = end
  }
  if (last < text.length) out.push({ text: text.slice(last), mention: false })
  return out
}
