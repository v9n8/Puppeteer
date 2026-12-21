// The composer's picks a queued message goes out with (UX-172): taken when the
// user pressed Queue, so the message is sent the same way whether its session
// is on screen at the turn end or not (the main window then sends it alone).
// Relative imports only: node --test loads this file as is.
import { isPermissionMode } from './engineOptions.ts'
import { resumeStyleFor } from './slashCommand.ts'

export interface QueuedPicks {
  engine: string
  /**
   * The mode the chip showed (the pick, else the session default), never
   * empty: a resume without one falls back to the project/global default,
   * which may be looser than what the user saw.
   */
  permissionMode: string
  model?: string
  effort?: string
  style?: string
}

const OPTIONAL = ['model', 'effort', 'style'] as const

/** Picks read back from storage; null (a legacy item) without an engine or a valid mode — a mode is never guessed. */
export function sanitizePicks(raw: unknown): QueuedPicks | null {
  if (!raw || typeof raw !== 'object') return null
  const obj = raw as Record<string, unknown>
  if (typeof obj.engine !== 'string' || !obj.engine || !isPermissionMode(obj.permissionMode)) return null
  const picks: QueuedPicks = { engine: obj.engine, permissionMode: obj.permissionMode }
  for (const key of OPTIONAL) {
    const value = obj[key]
    if (typeof value === 'string' && value) picks[key] = value
  }
  return picks
}

/** What `resume_run` gets for a queued message: its stored picks (a slash command takes no style). */
export function resumeArgsOf(picks: QueuedPicks, prompt: string) {
  return {
    permissionMode: picks.permissionMode,
    model: picks.model,
    effort: picks.effort,
    style: resumeStyleFor(prompt, picks.style),
  }
}
