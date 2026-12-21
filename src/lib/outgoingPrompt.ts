// The prompt a message goes out as: its quotes as blockquotes, the text, then
// the attached files as absolute paths. Shared by the composer and the queue's
// background send (UX-172), so both send the same words. Relative imports
// only: node --test loads this file as is.
import { composeWithQuotes, type DraftQuote } from './quote.ts'

// Literal backticked paths (not `@mentions`): the sidecar stream mode doesn't
// expand `@`, and both engines accept absolute paths. `fileLabel` is the
// translated `run.attachFileLabel`.
export function composePrompt(text: string, paths: readonly string[], fileLabel: string): string {
  if (!paths.length) return text
  const list = paths.map((p) => `- \`${p}\``).join('\n')
  const block = `${fileLabel}\n${list}`
  return text ? `${text}\n\n${block}` : block
}

export function outgoingPrompt(
  message: { text: string; filePaths: readonly string[]; quotes: readonly DraftQuote[] },
  fileLabel: string,
): string {
  return composePrompt(composeWithQuotes(message.quotes, message.text), message.filePaths, fileLabel)
}
