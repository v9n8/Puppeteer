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
 * The Claude command Codex cannot run (`init`, `clear`) that `text` is, on a
 * Codex session; null otherwise. Codex has no app-server call for them, and
 * sent as a message the model would only read the words. Same word rule as the
 * Codex sidecar (sidecar-codex/slash.mjs): the exact lower-case command, with
 * or without text after it.
 */
export function codexUnsupportedSlash(engine: string | null | undefined, text: string): string | null {
  if (engine !== 'codex') return null
  const m = /^\/(init|clear)(?:\s|$)/.exec(text.trim())
  return m ? m[1] : null
}
