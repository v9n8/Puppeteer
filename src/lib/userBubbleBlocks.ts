// A sent prompt's text split into plain and `> ` quoted blocks, so its bubble
// can draw the quotes as quotes. The bubble shows the prompt as plain text, not
// markdown; a quote only becomes a card when it was saved with the prompt
// (UX-29), and a steer (a message sent while the session runs) saves none, so
// its quotes, and any `>` the user typed, would show as raw `> ` lines.
// Lines inside a ``` fence are never a quote. No Vue / Tauri / `@/` imports.

export interface BubbleBlock {
  quote: boolean
  /** The block's lines, `>` prefix removed from a quote's. */
  text: string
}

const QUOTE_LINE = /^ {0,3}>/
const FENCE_LINE = /^ {0,3}```/

/** Blank lines around a plain block go: the quote's own margin spaces it. */
function trimBlankLines(lines: string[]): string[] {
  let a = 0
  let b = lines.length
  while (a < b && !lines[a].trim()) a++
  while (b > a && !lines[b - 1].trim()) b--
  return lines.slice(a, b)
}

export function bubbleBlocks(text: string): BubbleBlock[] {
  const blocks: BubbleBlock[] = []
  let lines: string[] = []
  let quote = false
  let inFence = false
  const flush = () => {
    const kept = quote ? lines : trimBlankLines(lines)
    if (kept.length) blocks.push({ quote, text: kept.join('\n') })
    lines = []
  }
  for (const line of text.split('\n')) {
    if (FENCE_LINE.test(line)) inFence = !inFence
    const isQuote = !inFence && QUOTE_LINE.test(line)
    if (isQuote !== quote) {
      flush()
      quote = isQuote
    }
    lines.push(isQuote ? line.replace(/^ {0,3}> ?/, '') : line)
  }
  flush()
  return blocks
}
