// The `result` branch of lib/streamEvents: one engine turn's end, its cost
// and tokens. Kept free of Vue / DOM / `@/` imports so it can be unit-tested
// with `node --test`.
import { estimateCost } from './pricing'
import { carriesOver, parseModelUsage, turnTotals } from './modelUsage'
import { settlePartials } from './streamPartials'
import { moveLateSteers } from './streamSteer'
import { autoModeUncheckedReasons } from './autoModeUnchecked'
import type { StreamEntry, StreamState } from './streamEvents'

/** Fold one `type: 'result'` event into the entries (the `result` branch of `applyStreamEvent`). */
export function applyResultEvent(state: Pick<StreamState, 'entries' | 'toolIndex'>, e: Record<string, unknown>): void {
  // A turn cut short (interrupt, error) never sends the complete block: keep
  // what was streamed, but as a settled entry.
  settlePartials(state.entries)
  // Claude's SDK echoes the final assistant message in `result`, which we
  // already rendered as a `text` entry — drop it here so the "Completed"
  // summary doesn't duplicate that content. (Codex sends no result text.)
  // A local command's output (`local_command`: `/usage`, `/model`) already
  // shows as its command mark.
  const resultText = String(e.result ?? '')
  const lastText = [...state.entries].reverse().find((x) => x.kind === 'text')
  const localCommand = typeof e.local_command === 'string' && e.local_command !== ''
  const isDuplicate = !!resultText && (localCommand || (lastText?.kind === 'text' && lastText.text.trim() === resultText.trim()))

  // Token totals + cost. Both engines carry `usage`; Claude also reports
  // `total_cost_usd` directly, while Codex's dollar figure must be estimated
  // from the token counts and the model id seen on `system.init`.
  const usage = (e.usage ?? {}) as Record<string, unknown>
  const tok = (k: string) => (typeof usage[k] === 'number' ? (usage[k] as number) : 0)
  const inputTokens = tok('input_tokens')
  const outputTokens = tok('output_tokens')
  const cacheCreate = tok('cache_creation_input_tokens')
  const cacheRead = tok('cache_read_input_tokens')
  const totalTokens = inputTokens + outputTokens + cacheCreate + cacheRead

  // Claude's `modelUsage` holds running totals of every call (subagents
  // included), so this turn is the difference from the previous result when
  // both share a total: same CLI process, or both CLIs carry totals across
  // resumes (see ./modelUsage). Otherwise the figures already are per-turn.
  let lastSystem: StreamEntry | undefined
  let prevResult: StreamEntry | undefined
  for (let i = state.entries.length - 1; i >= 0 && !prevResult; i--) {
    const x = state.entries[i]
    if (x.kind === 'system' && !lastSystem) lastSystem = x
    if (x.kind === 'result') prevResult = x
  }
  const cliVersion = lastSystem?.kind === 'system' ? lastSystem.cliVersion : undefined
  const sameProcess = !!prevResult && !lastSystem
  const prev = prevResult?.kind === 'result' ? prevResult : undefined
  const modelUsage = parseModelUsage(e)
  const reportedCost = typeof e.total_cost_usd === 'number' ? e.total_cost_usd : undefined
  let costUsd = reportedCost
  let turnTokens = totalTokens
  if (modelUsage) {
    const cumulative = sameProcess || (carriesOver(cliVersion) && carriesOver(prev?.cli_version))
    const t = turnTotals(modelUsage, cumulative ? prev?.model_usage : undefined)
    costUsd = t.cost
    turnTokens = t.tokens
  }
  let costEstimated = false
  if (costUsd === undefined && totalTokens > 0) {
    const model = [...state.entries].reverse().find((x) => x.kind === 'system')
    const modelId = model?.kind === 'system' ? model.model : undefined
    costUsd = estimateCost(modelId ?? '', inputTokens, outputTokens, cacheCreate, cacheRead)
    costEstimated = true
  }

  const code = codexErrorCode(e.codex_error_info)
  // FU-58: a completed turn the CLI flagged only for auto-mode skips is not a
  // failure; its texts go to a muted note, not to the entry text.
  const autoMode = autoModeUncheckedReasons(e)
  state.entries.push({
    kind: 'result',
    text: isDuplicate ? '' : resultText || (autoMode ? '' : failedResultReasons(e)),
    cost_usd: costUsd,
    cost_estimated: costEstimated,
    total_tokens: turnTokens > 0 ? turnTokens : undefined,
    model_usage: modelUsage ?? (prev?.model_usage && sameProcess ? prev.model_usage : undefined),
    cli_version: cliVersion ?? (sameProcess ? prev?.cli_version : undefined),
    duration_ms: typeof e.duration_ms === 'number' ? e.duration_ms : undefined,
    num_turns: typeof e.num_turns === 'number' ? e.num_turns : undefined,
    is_error: !!e.is_error && !autoMode,
    ...(code ? { error_code: code } : {}),
    ...(autoMode ? { auto_mode_unchecked: autoMode } : {}),
  })
  moveLateSteers(state)
}

// Copied from sidecar-codex/model-fallback.mjs (the frontend does not import
// sidecar code): `codexErrorInfo` is a bare code ("usageLimitExceeded") or a
// one-key object ({ httpConnectionFailed: { httpStatusCode } }).
function codexErrorCode(info: unknown): string | null {
  if (typeof info === 'string') return info
  if (info && typeof info === 'object') return Object.keys(info)[0] ?? null
  return null
}

/**
 * RT-11: why a failed `result` failed when its `result` text is empty — the
 * CLI lists the reasons in `errors` (e.g. "prompt_check: the turn was stopped
 * before its prompt was checked"). One per line; '' for a turn that did not fail.
 */
function failedResultReasons(e: Record<string, unknown>): string {
  const failed = !!e.is_error || (typeof e.subtype === 'string' && e.subtype.startsWith('error'))
  if (!failed || !Array.isArray(e.errors)) return ''
  return e.errors
    .map((x) => (typeof x === 'string' ? x : JSON.stringify(x)).trim())
    .filter(Boolean)
    .join('\n')
}
