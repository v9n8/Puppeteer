// Slash commands sent from the session UI (e.g. "Compact context" → /compact).
// They go out on their own: the user's draft (text, quotes, images, files) stays
// in the composer, and nothing of it is sent with the command (RT-02, #17).

export type SlashCommandAction = 'send' | 'queue' | 'blocked'

/**
 * What to do with a slash command for a session in `status`:
 * - `queue` while a turn runs (it waits for the turn to end, like a queued message);
 * - `blocked` while a message is being edited (sending rewinds first) or before
 *   the session ever started (`fetched`: the first message becomes its goal);
 * - `send` otherwise (resumes a finished session).
 */
export function slashCommandAction(status: string, editing: boolean): SlashCommandAction {
  if (editing || status === 'fetched') return 'blocked'
  return status === 'running' ? 'queue' : 'send'
}

/** The message for the command alone: no quotes, images or files. */
export function slashCommandMessage(cmd: string): { text: string; images: never[]; filePaths: never[]; quotes: never[] } {
  return { text: cmd, images: [], filePaths: [], quotes: [] }
}

/**
 * The style pick a resume sends with `prompt` (FX-18). A style changed on a
 * resumed session reaches the agent as a block before the next message, and
 * text before "/compact" makes the CLI send it to the model as chat instead of
 * running it. So a command's resume sends no pick: the run keeps its style, and
 * the pick, still on the chip, goes with the next message, which carries the block.
 */
export function resumeStyleFor(prompt: string, pick: string | undefined): string | undefined {
  return prompt.startsWith('/') ? undefined : pick
}

/**
 * The Claude command Codex cannot run (`init`, `clear`, `usage`) that `text` is,
 * on a Codex session; null otherwise. Codex has no app-server call for them, and
 * sent as a message the model would only read the words. Same word rule as the
 * Codex sidecar (sidecar-codex/slash.mjs): the exact lower-case command, with
 * or without text after it.
 */
export function codexUnsupportedSlash(engine: string | null | undefined, text: string): string | null {
  if (engine !== 'codex') return null
  const m = /^\/(init|clear|usage)(?:\s|$)/.exec(text.trim())
  return m ? m[1] : null
}

export type OwnedSlash = 'model' | 'effort'

/**
 * `/model` or `/effort` (with or without text after), on either engine; null
 * otherwise. Puppeteer keeps the session's model and effort and sends them with
 * every launch and resume, so a change the engine made alone would be undone by
 * the next resume: the command opens Run options instead. Same word rule as
 * codexUnsupportedSlash (and RUN_OPTIONS in sidecar-codex/slash.mjs).
 */
export function puppeteerOwnedSlash(text: string): OwnedSlash | null {
  const m = /^\/(model|effort)(?:\s|$)/.exec(text.trim())
  return m ? (m[1] as OwnedSlash) : null
}

/** Puppeteer's own `/btw`: a question for the side chat (kept in step with sidecar-codex/slash.mjs and slash-catalog.mjs). */
export const SIDE_CHAT_SLASH = 'btw'

/**
 * `/btw` with its question ('' when typed alone), on either engine; null
 * otherwise. The desktop composer hands it to the side chat, never to the
 * engine. Same word rule as puppeteerOwnedSlash.
 */
export function sideChatSlash(text: string): { question: string } | null {
  const m = /^\/btw(?:\s+([\s\S]*))?$/.exec(text.trim())
  return m ? { question: (m[1] ?? '').trim() } : null
}

/**
 * The palette's names with `btw` added once (the desktop composer's, never the
 * Controller's). Not in a session pop-out window: the side chat lives in the main one.
 */
export function withSideChatSlash(names: readonly string[], isSessionWindow = false): string[] {
  return isSessionWindow || names.includes(SIDE_CHAT_SLASH) ? [...names] : [...names, SIDE_CHAT_SLASH]
}

/**
 * True when the draft is `/model` or `/effort` and the palette's highlighted row
 * is another name. Codex lists neither, so a skill or prompt that fuzzy-matches
 * the word (`skill:effort`, `data-modeling`) is highlighted: Enter must send the
 * typed command, which opens Run options, not swap it for that row.
 */
export function typedOwnedSlashWins(draft: string, picked: string): boolean {
  const owned = puppeteerOwnedSlash(draft)
  return !!owned && picked !== owned
}

/**
 * The control `/model` or `/effort` lands on. Effort sits in Run options only
 * while the chips fold (otherwise it is a chip of its own); a model without
 * effort levels lands on the model select, the only thing that brings them back.
 */
export function ownedSlashTarget(
  cmd: OwnedSlash, compactChips: boolean, hasEffort: boolean,
): { control: OwnedSlash; inMenu: boolean } {
  if (cmd === 'effort' && hasEffort) return { control: 'effort', inMenu: compactChips }
  return { control: 'model', inMenu: true }
}
