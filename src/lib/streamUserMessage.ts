// The `user` branch of lib/streamEvents: a prompt the user typed (with its
// IDE context, images, slash-command wrappers), tool results, and messages
// the harness injected. Kept free of Vue / DOM / `@/` imports so it can be
// unit-tested with `node --test`.
import { attachNudge } from './workerResults'
import { subagentFlags } from './subagentGroups'
import { splitToolResult } from './toolResultImages'
import type { StreamEntry, StreamState } from './streamEvents'

/** A pasted/attached image carried on a user message. `data` is raw base64. */
export interface ImageAttachment {
  media_type: string
  data: string
}

/**
 * A piece of editor context the IDE integration auto-injects into a user turn
 * (e.g. the file currently open, or the user's selection). It arrives wrapped in
 * an `<ide_*>` tag inside the user message text — not something the user typed —
 * so we lift it out into its own compact entry instead of rendering raw XML.
 */
export interface IdeContextItem {
  kind: 'opened' | 'selection' | 'other'
  /** Absolute file path the context refers to, when present. */
  path?: string
  /** Extra detail, e.g. a line range for a selection. */
  detail?: string
}

// Matches a complete `<ide_xxx>…</ide_xxx>` block (the IDE integration's
// context wrapper). Used to lift these out of the visible user text.
const IDE_TAG_RE = /<(ide_[a-z_]+)>([\s\S]*?)<\/\1>/g

function interpretIdeTag(tag: string, inner: string): IdeContextItem {
  const body = inner.trim()
  if (tag === 'ide_opened_file') {
    const m = body.match(/opened the file (.+?) in the IDE/i)
    return { kind: 'opened', path: m?.[1]?.trim() }
  }
  if (tag === 'ide_selection') {
    const range = body.match(/lines?\s+(\d+)\s+to\s+(\d+)\s+from\s+(.+?)\s*[:.]/i)
    if (range) return { kind: 'selection', path: range[3].trim(), detail: `L${range[1]}–${range[2]}` }
    const from = body.match(/from\s+(.+?)\s*[:.]/i)
    return { kind: 'selection', path: from?.[1]?.trim() }
  }
  return { kind: 'other', detail: body.slice(0, 80) }
}

/** Split IDE context tags out of a user message: returns the lifted items plus
 * the remaining text the user actually typed. */
export function parseIdeContext(text: string): { items: IdeContextItem[]; rest: string } {
  if (!text.includes('<ide_')) return { items: [], rest: text }
  const items: IdeContextItem[] = []
  const rest = text
    .replace(IDE_TAG_RE, (_m, tag: string, inner: string) => {
      items.push(interpretIdeTag(tag, inner))
      return ''
    })
    .trim()
  return { items, rest }
}

/**
 * Push a user turn, lifting any IDE context tags out of the raw `<ide_*>` XML
 * so it never shows up verbatim. The editor sends opened-file/selection context
 * as its own synthetic user message right before the one the user types, so we
 * also absorb a standalone `ide-context` entry sitting immediately before this
 * turn — the chip then rides inside the user bubble for a seamless look. A
 * truly orphan context (no typed message follows) stays as its own entry.
 */
function finalizeUserEntry(
  state: Pick<StreamState, 'entries'>,
  text: string,
  images?: ImageAttachment[],
  turn?: number,
  quoteSet?: string,
  steer?: boolean,
  steerId?: string,
  at?: number,
): void {
  const { items, rest } = parseIdeContext(text)
  const merged = [...items]
  // Pull in any immediately-preceding standalone IDE context (chronological
  // order preserved: earlier synthetic context first, then this turn's own).
  while (state.entries.length) {
    const last = state.entries[state.entries.length - 1]
    if (last.kind !== 'ide-context') break
    merged.unshift(...last.items)
    state.entries.pop()
  }
  if (rest || images?.length) {
    state.entries.push({
      kind: 'user',
      text: rest,
      ...(images?.length ? { images } : {}),
      ...(merged.length ? { ideContext: merged } : {}),
      ...(turn !== undefined ? { turn } : {}),
      ...(quoteSet ? { quoteSet } : {}),
      ...(steer ? { steer } : {}),
      ...(steerId ? { steerId } : {}),
      ...(at !== undefined ? { at } : {}),
    })
  } else if (merged.length) {
    state.entries.push({ kind: 'ide-context', items: merged })
  }
}

const CMD_NAME_RE = /<command-name>([\s\S]*?)<\/command-name>/
const CMD_ARGS_RE = /<command-args>([\s\S]*?)<\/command-args>/
const CMD_MSG_RE = /<command-message>([\s\S]*?)<\/command-message>/
const CMD_STDOUT_RE = /<local-command-stdout>([\s\S]*?)<\/local-command-stdout>/
const CMD_CAVEAT_RE = /<local-command-caveat>[\s\S]*?<\/local-command-caveat>/
// `/compact` prints "Compacted" and, on the same line, a report of each hook
// it ran (the hook's whole shell command): only the word is worth a line.
const COMPACTED_RE = /^Compacted\s+(\S[\s\S]*)$/
const COMPACT_NAME = '/compact'

/** A command's output fields: `/compact`'s hook report goes to `stdoutMore`, shown on a click. */
function commandOutput(stdout: string): { stdout: string; stdoutMore?: string } {
  const more = COMPACTED_RE.exec(stdout)?.[1]
  return more ? { stdout: 'Compacted', stdoutMore: more.trim() } : { stdout }
}

/** The `!` / `#` mark a lone shell output belongs to: the entry right before it, while it has no output. */
function commandForOutput(entries: StreamEntry[]): Extract<StreamEntry, { kind: 'command' }> | null {
  const last = entries[entries.length - 1]
  return last?.kind === 'command' && !last.stdout ? last : null
}

// The slash command a prompt starts with (`/notes` of "/notes x").
const PROMPT_COMMAND_RE = /^\/\S+/

/**
 * Slash commands typed in the `claude` CLI (`/g-ba #1327`, `/clear`, …) are
 * written as user messages wrapped in `<command-*>` tags, their output as
 * `<local-command-stdout>`, after a `<local-command-caveat>` preamble meant only
 * for the model. The wrapper becomes the prompt `name args` (`prompt`): the
 * same text a command sent from Puppeteer is logged as, so it shows and opens a
 * turn like one. The output becomes a mark after it, in the wrapper's message
 * or the next one, nameless except for `/compact`'s. The caveat is dropped.
 * Returns the text left for the caller (`null` when the message had none of
 * these tags; `''` when nothing is left).
 */
function handleCommandMessage(
  state: Pick<StreamState, 'entries'>,
  text: string,
  prompt: (text: string) => void,
): string | null {
  if (
    !text.includes('<command-name>') &&
    !text.includes('<local-command-stdout>') &&
    !text.includes('<local-command-caveat>')
  ) {
    return null
  }
  const name = CMD_NAME_RE.exec(text)?.[1]?.trim()
  const args = CMD_ARGS_RE.exec(text)?.[1]?.trim()
  const stdout = CMD_STDOUT_RE.exec(text)?.[1]?.trim()
  const rest = text
    .replace(CMD_CAVEAT_RE, '')
    .replace(CMD_NAME_RE, '')
    .replace(CMD_MSG_RE, '')
    .replace(CMD_ARGS_RE, '')
    .replace(CMD_STDOUT_RE, '')
    .trim()
  if (name) prompt([`${name} ${args ?? ''}`.trim(), rest].filter(Boolean).join('\n'))
  if (stdout) {
    // Its command is the prompt right before it. `/compact`'s output comes after
    // the compaction's boundary and summary instead, and "Compacted" names it.
    const last = state.entries[state.entries.length - 1]
    const typed = last?.kind === 'user' ? PROMPT_COMMAND_RE.exec(last.text)?.[0] : undefined
    const compacted = typed ? typed === COMPACT_NAME : stdout === 'Compacted' || COMPACTED_RE.test(stdout)
    // Only `/compact`'s output is split: another command printing "Compacted …" keeps it whole.
    const output = compacted ? commandOutput(stdout) : { stdout }
    state.entries.push({ kind: 'command', name: compacted ? COMPACT_NAME : '', ...output })
  }
  return name ? '' : rest
}

const BASH_INPUT_RE = /<bash-input>([\s\S]*?)<\/bash-input>/
const BASH_STDOUT_RE = /<bash-stdout>([\s\S]*?)<\/bash-stdout>/
const BASH_STDERR_RE = /<bash-stderr>([\s\S]*?)<\/bash-stderr>/
const MEMORY_INPUT_RE = /<user-memory-input>([\s\S]*?)<\/user-memory-input>/
// The CLI writes these tags first in their message; a prompt quoting one mid-text is a prompt.
const SHELL_START_RE = /^\s*<(?:bash-input|bash-stdout|bash-stderr|user-memory-input)>/

/**
 * The CLI's bash mode (`! ls`) and memory input (`# note`), typed in the `claude`
 * CLI and mirrored from its transcript: the command is one user message and its
 * stdout / stderr the next one, so the output folds into the command's mark.
 * Shown as `!` / `#` marks, the way the CLI prints them. Returns
 * the text left over, or `null` when the message had none of these tags. Callers
 * pass only messages that start with one (`SHELL_START_RE`).
 */
function handleShellMessage(state: Pick<StreamState, 'entries'>, text: string): string | null {
  const input = BASH_INPUT_RE.exec(text)
  const memory = MEMORY_INPUT_RE.exec(text)
  const stdout = BASH_STDOUT_RE.exec(text)
  const stderr = BASH_STDERR_RE.exec(text)
  if (!input && !memory && !stdout && !stderr) return null
  if (input) state.entries.push({ kind: 'command', name: '!', args: input[1].trim() })
  if (memory) state.entries.push({ kind: 'command', name: '#', args: memory[1].trim() })
  const output = [stdout?.[1], stderr?.[1]]
    .map((s) => s?.trim())
    .filter(Boolean)
    .join('\n')
  if (output) {
    const cmd = commandForOutput(state.entries)
    if (cmd) cmd.stdout = output
    else state.entries.push({ kind: 'command', name: '', stdout: output })
  }
  return text
    .replace(BASH_INPUT_RE, '')
    .replace(MEMORY_INPUT_RE, '')
    .replace(BASH_STDOUT_RE, '')
    .replace(BASH_STDERR_RE, '')
    .trim()
}

const SKILL_BODY_RE = /^Base directory for this skill:\s*(\S+)/
const SESSION_NUDGE_PREFIX = '[session] '
// The CLI writes these as plain user messages, without `isMeta`, so the flag
// check below never sees them: a background task waking the agent, and the
// marker left when the user stops a turn.
const TASK_NOTIFICATION_PREFIX = '<task-notification>'
const TASK_SUMMARY_RE = /<summary>([\s\S]*?)<\/summary>/
const TASK_LABEL_MAX = 120
const INTERRUPT_RE = /^\[Request interrupted/

/**
 * Classify a `type: 'user'` message that the harness injected rather than the
 * user typing it: a loaded skill body (`isSynthetic` on the live stream,
 * `isMeta` in transcripts), the conductor's worker-finished nudge, a background
 * task's wake-up, an interrupt marker, or any other meta message. Returns null
 * for a real user turn. Command wrappers are left to `handleCommandMessage`,
 * which renders them as the prompt the user typed.
 */
function classifyInjected(
  e: Record<string, unknown>,
  text: string,
): Extract<StreamEntry, { kind: 'injected' }> | null {
  if (text.startsWith(SESSION_NUDGE_PREFIX)) {
    return { kind: 'injected', source: 'session', text: text.slice(SESSION_NUDGE_PREFIX.length).trim() }
  }
  if (text.startsWith(TASK_NOTIFICATION_PREFIX)) {
    const summary = TASK_SUMMARY_RE.exec(text)?.[1].replace(/\s+/g, ' ').trim()
    const label = summary && summary.length > TASK_LABEL_MAX ? `${summary.slice(0, TASK_LABEL_MAX - 1)}…` : summary
    return label ? { kind: 'injected', source: 'task', label, text } : { kind: 'injected', source: 'task', text }
  }
  if (INTERRUPT_RE.test(text)) return { kind: 'injected', source: 'interrupt', text }
  if (e.isSynthetic !== true && e.isMeta !== true) return null
  if (text.includes('<command-name>') || text.includes('<local-command-')) return null
  const skill = SKILL_BODY_RE.exec(text)
  if (skill) {
    const name = skill[1].replace(/\/+$/, '').split('/').pop() || skill[1]
    return { kind: 'injected', source: 'skill', label: name, text }
  }
  return { kind: 'injected', source: 'system', text }
}

function blockText(content: unknown): string {
  if (typeof content === 'string') return content
  if (Array.isArray(content)) {
    return content
      .map((c) => {
        if (c && typeof c === 'object' && 'text' in c) return String((c as { text: unknown }).text ?? '')
        return JSON.stringify(c)
      })
      .join('\n')
  }
  if (content == null) return ''
  return JSON.stringify(content)
}

/** Extract a base64 image from a Claude-shaped image block (as persisted in the
 * log) or a Codex-shaped `image_url` data URL. Returns null if unrecognized. */
function parseImageBlock(b: Record<string, unknown>): ImageAttachment | null {
  const source = b.source
  if (source && typeof source === 'object') {
    const s = source as Record<string, unknown>
    if (typeof s.data === 'string' && typeof s.media_type === 'string') {
      return { media_type: s.media_type, data: s.data }
    }
  }
  if (typeof b.image_url === 'string') {
    const m = /^data:([^;]+);base64,(.*)$/s.exec(b.image_url)
    if (m) return { media_type: m[1], data: m[2] }
  }
  return null
}

/** Fixed prelude Claude prepends to the post-compaction summary message. */
const COMPACT_PRELUDE = 'This session is being continued from a previous conversation'

/**
 * True when a `type: 'user'` event is actually the post-compaction summary that
 * Claude injects (not something the user typed). Primary signal is the
 * top-level `isCompactSummary` flag the SDK/transcript carries; the fixed text
 * prelude is a fallback for paths that drop the flag.
 */
function isCompactSummaryEvent(e: Record<string, unknown>, rawContent: unknown): boolean {
  if (e.isCompactSummary === true) return true
  const text = typeof rawContent === 'string' ? rawContent : blockText(rawContent)
  return text.trimStart().startsWith(COMPACT_PRELUDE)
}

/** Fold one `type: 'user'` event into the entries (the `user` branch of `applyStreamEvent`). */
export function applyUserEvent(state: Pick<StreamState, 'entries' | 'toolIndex'>, e: Record<string, unknown>): void {
  const message = e.message as Record<string, unknown> | undefined
  const rawContent = message?.content
  const turn = typeof e.turn === 'number' ? e.turn : undefined
  const quoteSet = typeof e.quote_set === 'string' && e.quote_set ? e.quote_set : undefined
  const steer = e.steer === true
  const steerId = typeof e.steer_id === 'string' && e.steer_id ? e.steer_id : undefined
  const at = typeof e.at === 'number' && Number.isFinite(e.at) ? e.at : undefined
  // A message to a subagent: its prompt is the Agent tool's input, not a turn
  // the user typed, so only its tool results and injections are kept.
  const subUser = e.parent_tool_use_id != null
  // Compaction summary — when context is compacted, Claude injects the
  // prior-conversation summary as a synthetic user message. Render it as a
  // divider, not a user bubble (it isn't something the user actually typed).
  if (isCompactSummaryEvent(e, rawContent)) {
    const summary = (typeof rawContent === 'string' ? rawContent : blockText(rawContent)).trim()
    if (!summary) return
    // The boundary comes first and already opened this compaction's divider.
    const last = state.entries[state.entries.length - 1]
    if (last?.kind === 'compact' && !last.summary) state.entries[state.entries.length - 1] = { ...last, summary }
    else state.entries.push({ kind: 'compact', summary })
    return
  }
  // Plain-string content represents a user message we wrote via stdin
  // (the original prompt or a follow-up). Surface it as a 'user' entry.
  if (typeof rawContent === 'string') {
    const text = rawContent.trim()
    if (!text) return
    const injected = classifyInjected(e, text)
    if (injected) {
      if (subUser) Object.assign(injected, subagentFlags(e.parent_tool_use_id))
      if (!attachNudge(state.entries, injected)) state.entries.push(injected)
      return
    }
    if (subUser) return
    const prompt = (t: string) => finalizeUserEntry(state, t, undefined, turn, quoteSet, steer, steerId, at)
    const rest =
      handleCommandMessage(state, text, prompt) ?? (SHELL_START_RE.test(text) ? handleShellMessage(state, text) : null)
    if (rest !== null) {
      if (rest) finalizeUserEntry(state, rest, undefined, turn, quoteSet, steer, steerId, at)
      return
    }
    finalizeUserEntry(state, text, undefined, turn, quoteSet, steer, steerId, at)
    return
  }
  const content = (rawContent ?? []) as unknown[]
  // A real user turn we sent may bundle text + image blocks; merge them into a
  // single 'user' bubble. tool_result blocks (the SDK's echo of tool outputs)
  // are folded back into their originating tool entry instead.
  let userText = ''
  // Checked per block: pasted text may come before the block holding the command.
  let shellBlock = false
  const userImages: ImageAttachment[] = []
  for (const block of content) {
    if (!block || typeof block !== 'object') continue
    const b = block as Record<string, unknown>
    if (b.type === 'tool_result') {
      const useId = String(b.tool_use_id ?? '')
      const { text, images } = splitToolResult(b.content)
      const isError = !!b.is_error
      const idx = state.toolIndex.get(useId)
      if (idx !== undefined) {
        const entry = state.entries[idx]
        if (entry && entry.kind === 'tool') {
          entry.result = images.length ? { content: text, is_error: isError, images } : { content: text, is_error: isError }
        }
      }
    } else if (b.type === 'text') {
      const text = String(b.text ?? '').trim()
      if (text) userText = userText ? `${userText}\n${text}` : text
      shellBlock ||= SHELL_START_RE.test(text)
    } else if (b.type === 'image') {
      const img = parseImageBlock(b)
      if (img) userImages.push(img)
    }
  }
  if (userText) {
    const injected = classifyInjected(e, userText)
    if (injected) {
      if (subUser) Object.assign(injected, subagentFlags(e.parent_tool_use_id))
      if (!attachNudge(state.entries, injected)) state.entries.push(injected)
      return
    }
  }
  if (subUser) return
  if (userText) {
    // The images go with the command's prompt (`splice` empties the list), not into a bubble of their own.
    const prompt = (t: string) => finalizeUserEntry(state, t, userImages.splice(0), turn, quoteSet, steer, steerId, at)
    const rest =
      handleCommandMessage(state, userText, prompt) ?? (shellBlock ? handleShellMessage(state, userText) : null)
    if (rest !== null) userText = rest
  }
  if (userText || userImages.length) {
    finalizeUserEntry(state, userText, userImages, turn, quoteSet, steer, steerId, at)
  }
}
