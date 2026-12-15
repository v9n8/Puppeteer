import { resolveContextLimit } from './contextLimits'

/**
 * The context window the Claude engine reported for a run. The SDK measures it
 * after each result (`context_usage` with `engine: "claude"`); the same model ID
 * can report different windows (400k or 1M), so no name rule is reliable.
 * The window is scoped to the run and to the model that reported it: `model` is
 * the run's actual model from the latest `system.init`, null when none was seen
 * (a log tail, or a live state joined mid-turn); a record never sets it, since
 * it may be a late one for the previous model.
 */
export interface ClaudeWindow {
  model: string | null
  window: { model: string; limit: number } | null
}

export const EMPTY_CLAUDE_WINDOW: ClaudeWindow = Object.freeze({ model: null, window: null })

const id = (value: unknown) => typeof value === 'string' && value.trim().length > 0 ? value : null
const count = (value: unknown) =>
  typeof value === 'number' && Number.isSafeInteger(value) && value > 0 ? value : null

export function foldClaudeWindow(state: ClaudeWindow, record: Record<string, unknown>): ClaudeWindow {
  // A fork's log copies the parent's prefix byte for byte; its own window starts at the marker.
  if (record.type === '_puppeteer_fork') return state === EMPTY_CLAUDE_WINDOW ? state : EMPTY_CLAUDE_WINDOW
  if (record.type === 'system' && record.subtype === 'init') {
    // A Codex phase ends the Claude window, in replay as on a live engine switch.
    if (record.contextStreamId !== undefined || record.engine === 'codex') return state === EMPTY_CLAUDE_WINDOW ? state : EMPTY_CLAUDE_WINDOW
    const model = id(record.model)
    if (!model || model === state.model) return state
    return { model, window: state.window?.model === model ? state.window : null }
  }
  if (record.type !== 'context_usage' || record.engine !== 'claude') return state
  const model = id(record.model)
  const limit = count(record.maxTokens)
  // A record for another model arrived late, after the run moved on: it is not this window.
  if (!model || limit === null || (state.model !== null && state.model !== model)) return state
  if (state.window?.model === model && state.window.limit === limit) return state
  return { model: state.model, window: { model, limit } }
}

/**
 * Combine a reopened tail with the run's live state. Live evidence is newer, but a
 * live window counts only for the model an init named: a live state that joined
 * mid-turn may hold a late record for the model the log already moved away from.
 */
export function mergeClaudeWindow(history: ClaudeWindow, live: ClaudeWindow): ClaudeWindow {
  const model = live.model ?? history.model
  const fits = (w: ClaudeWindow['window']) => !!w && (model === null || w.model === model)
  const window = fits(live.window) ? live.window : fits(history.window) ? history.window : null
  if (model === live.model && window === live.window) return live
  if (model === history.model && window === history.window) return history
  return { model, window }
}

export interface ClaudeLimit {
  limit: number
  source: 'override' | 'session' | 'estimate'
}

/** Override (desktop only) → the window the engine reported → the model-name estimate. */
export function resolveClaudeLimit(
  state: ClaudeWindow, options: { model: string | null; reported?: string | null; override?: unknown },
): ClaudeLimit {
  const override = count(Number(options.override))
  if (override !== null) return { limit: override, source: 'override' }
  // Without an init in view, the model the live stream reported scopes the window.
  const model = state.model ?? options.reported ?? state.window?.model
  if (state.window && state.window.model === model) return { limit: state.window.limit, source: 'session' }
  return { limit: resolveContextLimit(options.model, null), source: 'estimate' }
}

/** A measured window needs no note; a guessed or manual one says so. */
export function claudeSourceLabel(limit: ClaudeLimit, t: (key: string) => string): string {
  if (limit.source === 'override') return t('run.infoBar.context.override')
  return limit.source === 'estimate' ? t('run.infoBar.context.estimated') : ''
}
