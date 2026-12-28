import { mergeContextModel, resolveContextLimit } from './contextLimits'
import { extractContextTokens } from './contextMeter'
import { count, id } from './contextValues'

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
  /**
   * The model of the newest main-thread reply that measured usage. It names the
   * current model when no init is in view; a subagent runs its own model.
   */
  reply: string | null
  window: { model: string; limit: number } | null
  /**
   * From a `/compact` until a reply measures again: `ended` once the compacting
   * turn's result came, `tokens` from a record measured after it, on `model`.
   * A record before that result may be a late one from the turn before the compaction.
   */
  compacted: { ended: boolean; tokens: number | null; model: string | null } | null
}

export const EMPTY_CLAUDE_WINDOW: ClaudeWindow = Object.freeze({ model: null, reply: null, window: null, compacted: null })

export function foldClaudeWindow(state: ClaudeWindow, record: Record<string, unknown>): ClaudeWindow {
  // A fork's log copies the parent's prefix byte for byte; its own window starts at the marker.
  if (record.type === '_puppeteer_fork') return state === EMPTY_CLAUDE_WINDOW ? state : EMPTY_CLAUDE_WINDOW
  if (record.type === 'system' && record.subtype === 'init') {
    // A Codex phase ends the Claude window, in replay as on a live engine switch.
    if (record.contextStreamId !== undefined || record.engine === 'codex') return state === EMPTY_CLAUDE_WINDOW ? state : EMPTY_CLAUDE_WINDOW
    const model = id(record.model)
    if (!model || model === state.model) return state
    // The measurement is not shown as fresh on another model: the meter's figure applies again.
    const compacted = state.compacted?.model && state.compacted.model !== model ? null : state.compacted
    return { ...state, model, window: state.window?.model === model ? state.window : null, compacted }
  }
  // After /compact the meter's figure is stale until a reply; the turn's record measures sooner.
  if (record.type === 'system' && record.subtype === 'compact_boundary') return { ...state, compacted: { ended: false, tokens: null, model: null } }
  if (record.type === 'result') return state.compacted?.ended === false ? { ...state, compacted: { ended: true, tokens: null, model: null } } : state
  // A main-thread reply measures the window itself, on the run's current model.
  if (extractContextTokens(record) !== null) {
    const model = id((record.message as Record<string, unknown>).model)
    // A `<synthetic>` reply (an API error the CLI writes) names no real model:
    // it does not move the window or end a measurement.
    if (model?.startsWith('<')) return state
    const reply = model ?? state.reply
    return reply === state.reply && !state.compacted ? state : { ...state, reply, compacted: null }
  }
  if (record.type !== 'context_usage' || record.engine !== 'claude') return state
  // Older syncs appended a window probed in a CLI unlike the session's (FU-55): it measured nothing.
  if (record.source === 'cli-probe') return state
  const model = id(record.model)
  const limit = count(record.maxTokens)
  const scope = state.model ?? state.reply
  // A record for another model arrived late, after the run moved on: it is not this window.
  // The host streams no record without a usable window, so the log's copy measures nothing either.
  if (!model || limit === null || (scope !== null && scope !== model)) return state
  const window = state.window?.model === model && state.window.limit === limit ? state.window : { model, limit }
  const tokens = state.compacted?.ended ? count(record.totalTokens) : null
  const compacted = tokens === null || (tokens === state.compacted?.tokens && model === state.compacted.model)
    ? state.compacted : { ended: true, tokens, model }
  return window === state.window && compacted === state.compacted ? state : { ...state, window, compacted }
}

/**
 * Which model's window applies. Without an init in view, the model the live stream
 * reported, else the newest reply's model: a late record for the previous model is not it.
 */
function windowModel(state: ClaudeWindow, reported?: string | null): string | null {
  return state.model ?? reported ?? state.reply ?? state.window?.model ?? null
}

/**
 * What the engine measured after a /compact, before the next reply: it wins over the
 * meter's figure, but only on the model whose window applies, like the limit.
 */
export function measuredAfterCompact(state: ClaudeWindow, reported?: string | null): number | null {
  const compacted = state.compacted
  return compacted?.tokens && compacted.model === windowModel(state, reported) ? compacted.tokens : null
}

/**
 * Combine a reopened tail with the run's live state. Live evidence is newer, but a
 * live window counts only for the model an init named: a live state that joined
 * mid-turn may hold a late record for the model the log already moved away from.
 */
export function mergeClaudeWindow(history: ClaudeWindow, live: ClaudeWindow): ClaudeWindow {
  const model = live.model ?? history.model
  const reply = live.reply ?? history.reply
  const scope = model ?? reply
  const fits = (w: ClaudeWindow['window']) => !!w && (scope === null || w.model === scope)
  const window = fits(live.window) ? live.window : fits(history.window) ? history.window : null
  // A /compact or a reply seen live is newer than the tail's post-compaction state;
  // a measurement on another model than the current one is not shown as fresh.
  const kept = live.compacted || live.reply ? live.compacted : history.compacted
  const compacted = kept?.model && scope !== null && kept.model !== scope ? null : kept
  const same = (s: ClaudeWindow) => s.model === model && s.reply === reply && s.window === window && s.compacted === compacted
  if (same(live)) return live
  if (same(history)) return history
  return { model, reply, window, compacted }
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
  const model = windowModel(state, options.reported)
  if (state.window && state.window.model === model) return { limit: state.window.limit, source: 'session' }
  // A CLI transcript carries no init: the newest reply names the model, not the engine.
  const named = state.model ? options.model : mergeContextModel(model, options.model)
  return { limit: resolveContextLimit(named, null), source: 'estimate' }
}

/**
 * A limit the meter may divide by: set by hand or reported by the engine. A model-name
 * estimate is not shown (FU-55): the same model runs with 400k or 1M, and a session synced
 * from the CLI never reports one, so only the tokens used are known.
 */
export function isMeasuredLimit(limit: ClaudeLimit | null | undefined): limit is ClaudeLimit {
  return !!limit && limit.source !== 'estimate'
}

/** A measured window needs no note; an unmeasured or manual one says so. */
export function claudeSourceLabel(limit: ClaudeLimit, t: (key: string) => string): string {
  if (limit.source === 'override') return t('run.infoBar.context.override')
  return limit.source === 'estimate' ? t('run.infoBar.context.unmeasured') : ''
}
