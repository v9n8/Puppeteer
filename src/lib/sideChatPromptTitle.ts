// A side chat's title read from its first prompt (SE-59): the words the user
// wrote, not those the prompt carries for the agent. The prompt is the one sent
// (lib/outgoingPrompt): the quotes as `> ` blocks, each with its note below it,
// the typed text, the reference blocks, then the attached files. The tab, a
// held message and a reference to the side chat all read it here, and a live
// tab keeps the prompt as `side_chat_list` returns it after a restart
// (`sideChatKeptPrompt`), so both get one title. A name the user gave the side
// chat (SE-60) wins over it (`sideChatDisplayTitle`). Relative imports only: node
// --test loads this file as is.
import { PR_REF_HEAD } from './prMentions.ts'
import { splitSentRefs } from './sentPromptRefs.ts'
import { bubbleBlocks } from './userBubbleBlocks.ts'

// A file quote's first quoted line: its source in backticks as lib/quote
// `quoteSourceLabel` writes it (path, `:N` / `:N-M`, ` (before)`), so a text
// quote starting with inline code keeps that line.
const SOURCE_LINE = /^`[^`\s]+(?::\d+(?:-\d+)?)?(?: \(before\))?`$/

/**
 * The longest first prompt `side_chat_list` returns, in chars (Unicode scalar
 * values): `PROMPT_MAX_CHARS` in src-tauri/src/runs/side_chat.rs, which trims the
 * prompt and keeps its first 64 000 chars, enough for one maximum-size quote and
 * its note (that is where its size comes from).
 */
export const SIDE_CHAT_PROMPT_MAX_CHARS = 64_000

/**
 * The longest automatic title, in UTF-16 units: as long as a stored run title
 * (`TITLE_MAX_CHARS` in src-tauri/src/commands/sessions.rs). The prompt it is
 * read from keeps up to SIDE_CHAT_PROMPT_MAX_CHARS; the tab's tooltip and the
 * rename field's first text need a line of it, not a pasted log.
 */
export const SIDE_CHAT_TITLE_MAX = 200

const oneLine = (text: string) => text.replace(/\s+/g, ' ').trim()

/** `title` cut to SIDE_CHAT_TITLE_MAX units with an ellipsis, never on half of a surrogate pair. */
function clipTitle(title: string): string {
  if (title.length <= SIDE_CHAT_TITLE_MAX) return title
  let cut = title.slice(0, SIDE_CHAT_TITLE_MAX - 1)
  const last = cut.charCodeAt(cut.length - 1)
  if (last >= 0xd800 && last <= 0xdbff) cut = cut.slice(0, -1)
  return `${cut.trimEnd()}…`
}

/** `text` without the PR reference blocks that end it (lib/prMentions `prReferenceBlock`). */
function withoutPrBlocks(text: string): string {
  let rest = text
  for (;;) {
    const at = rest.lastIndexOf('\n\n')
    const [head, ...lines] = (at < 0 ? rest : rest.slice(at + 2)).split('\n')
    if (head !== PR_REF_HEAD || !lines.length || !lines.every((l) => l.startsWith('- PR '))) return rest
    rest = at < 0 ? '' : rest.slice(0, at)
  }
}

/** A quote block's excerpt: without the source line a file quote starts with. */
function excerptOf(quoted: string): string {
  const [head, ...rest] = quoted.split('\n')
  return SOURCE_LINE.test(head) && rest.some((l) => l.trim()) ? rest.join('\n') : quoted
}

// Rust `str::trim` strips Unicode White_Space: JS `\s` without U+FEFF, plus U+0085.
// Every White_Space code point is in the BMP, so one UTF-16 unit is one char here.
const RUST_WS_START = /^(?:[^\S\uFEFF]|\u0085)+/
const RUST_WS_UNIT = /^(?:[^\S\uFEFF]|\u0085)$/
const RUST_WS_RUN = /(?:[^\S\uFEFF]|\u0085)+/g

/** `text` trimmed as Rust trims. The end is walked back by hand: a `…+$` regex is quadratic on a long inner run. */
function rustTrim(text: string): string {
  const rest = text.replace(RUST_WS_START, '')
  let end = rest.length
  while (end > 0 && RUST_WS_UNIT.test(rest[end - 1])) end--
  return rest.slice(0, end)
}

/**
 * `prompt` as `side_chat_list` returns it after a restart: trimmed as Rust
 * trims, cut at SIDE_CHAT_PROMPT_MAX_CHARS. A live tab keeps it so, or a long
 * prompt (a long quote and its note) would read another title after a restart.
 * Rust counts chars, so this counts code points, not UTF-16 units.
 */
export function sideChatKeptPrompt(prompt: string): string {
  const trimmed = rustTrim(prompt)
  // A string of at most MAX UTF-16 units has at most MAX code points.
  if (trimmed.length <= SIDE_CHAT_PROMPT_MAX_CHARS) return trimmed
  return Array.from(trimmed).slice(0, SIDE_CHAT_PROMPT_MAX_CHARS).join('')
}

/**
 * The title of a side chat whose first prompt is `prompt`, on one line: the
 * quotes' notes and the typed text in prompt order; with neither, the first
 * quote's excerpt; null when nothing is left (no prompt yet, images or files only).
 * Cut to SIDE_CHAT_TITLE_MAX with `…`.
 * `fileLabels`: the attached files label in every language the prompt may have
 * been sent in (`run.attachFileLabel`, i18n/attachFileLabels), as the run log reads it.
 */
export function sideChatPromptTitle(prompt: string | null | undefined, fileLabels: readonly string[]): string | null {
  if (!prompt) return null
  const body = withoutPrBlocks(splitSentRefs(prompt, fileLabels).text)
  const blocks = bubbleBlocks(body)
  const written = oneLine(blocks.filter((b) => !b.quote).map((b) => b.text).join('\n'))
  if (written) return clipTitle(written)
  const first = blocks.find((b) => b.quote)
  return (first && clipTitle(oneLine(excerptOf(first.text)))) || null
}

/** The name `rename_run` stores for `draft`: trimmed as Rust trims; blank → null (no name). */
export function sideChatNameInput(draft: string): string | null {
  return rustTrim(draft) || null
}

/**
 * A side chat's shown title: the user's name for it (`title`, on one line),
 * else its first prompt's title; null = "New side chat". `fileLabels`: as
 * sideChatPromptTitle reads it.
 */
export function sideChatDisplayTitle(
  title: string | null | undefined, prompt: string | null | undefined, fileLabels: readonly string[],
): string | null {
  return sideChatNameInput(title ?? '')?.replace(RUST_WS_RUN, ' ') ?? sideChatPromptTitle(prompt, fileLabels)
}
