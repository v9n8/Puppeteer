/**
 * Per-model context-window limits (max tokens a single conversation can hold)
 * and helpers to compute how full the current run's context is.
 *
 * These are the *context window* sizes — unrelated to the global monthly/weekly
 * token *budget* (that lives in the budget store / stats ledger).
 */

const DEFAULT_LIMIT = 200_000

/**
 * Resolve the context-window limit for a model id.
 *
 * @param model   The model id as seen on the `system.init` event (e.g.
 *                `claude-opus-4-8`, `claude-opus-4-8[1m]`, `gpt-5-codex`), or
 *                before the first init the composer pick, which may be a CLI
 *                alias (`opus`, `default`).
 * @param override Optional user override from settings (0/undefined = ignore).
 */
export function resolveContextLimit(
  model: string | null | undefined,
  override?: number | null,
): number {
  if (override && override > 0) return override
  // A pick typed into settings is not trimmed.
  const m = (model ?? '').trim().toLowerCase()
  if (!m) return DEFAULT_LIMIT
  // 1M-context variants are tagged `[1m]` in the model id.
  if (m.includes('[1m]') || m.includes('1m]')) return 1_000_000
  // Fable / Mythos ship a 1M context window by default (max == default).
  if (m.includes('fable') || m.includes('mythos')) return 1_000_000
  // Opus / Sonnet 5+ report a 400k window when not on 1M (a CLI log carries no report).
  // Capped at two digits so a date suffix (`claude-3-7-sonnet-20250219`) is not read as a major.
  const claude = /(?:opus|sonnet)-(\d{1,2})(?!\d)/.exec(m)
  if (claude && Number(claude[1]) >= 5) return 400_000
  // A CLI alias picked before the first init: each names an Opus / Sonnet 5 today
  // (`default` and `best` the account's default model, `opusplan` Opus or Sonnet).
  if (/^(?:opus|sonnet|opusplan|default|best)$/.test(m)) return 400_000
  // Claude family.
  if (m.includes('opus') || m.includes('sonnet') || m.includes('haiku') || m.includes('claude')) {
    return 200_000
  }
  // OpenAI / Codex family (gpt-5 / gpt-5-codex carry a 272k context window).
  if (m.includes('gpt-5') || m.includes('gpt5') || m.includes('codex')) return 272_000
  if (m.includes('o3') || m.includes('o4')) return 200_000
  return DEFAULT_LIMIT
}

/**
 * Reconcile the model id reported on `system.init` with the composer's model
 * selection to resolve the *effective* context model.
 *
 * The Claude CLI/SDK reports the canonical model id (e.g. `claude-opus-4-8`) on
 * `system.init` and drops the `[1m]` context-beta suffix — so a run launched with
 * `opus[1m]` looks identical to a 400K `opus` run in the stream. The composer
 * selection is the only place that still carries `[1m]`, so re-attach it here.
 *
 * @param reported Model id from `system.init` (what actually ran).
 * @param selected Model id from the composer selection (may carry `[1m]`).
 */
export function mergeContextModel(
  reported: string | null | undefined,
  selected: string | null | undefined,
): string | null {
  const has1m = (s: string | null | undefined) => !!s && /1m\]/i.test(s)
  if (has1m(selected) && reported && !has1m(reported)) return `${reported}[1m]`
  return reported || selected || null
}

/** Format a token count compactly, e.g. 45200 -> "45.2k", 82000 -> "82k". */
export function formatTokensShort(n: number): string {
  const trim = (v: number) => v.toFixed(1).replace(/\.0$/, '')
  if (n >= 1_000_000) return `${trim(n / 1_000_000)}M`
  if (n >= 1_000) return `${trim(n / 1_000)}k`
  return String(n)
}

/** What the context meter shows: a figure, and whether it predates a `/compact`. */
export interface MeterReading {
  tokens: number
  /** Not measured since the last `/compact`: shown dimmed, "re-measuring". */
  stale: boolean
}

/**
 * The context meter's reading (RT-09): the live session's figure, unless it is
 * 0 — not measured yet (a resumed copy before its first reply) — when the one
 * known from the log is kept. A live `/compact` with no figure of its own marks
 * the known one stale too, since that one predates the compaction.
 */
export function meterReading(
  live: { contextTokens: number; contextStale: boolean } | undefined,
  known: MeterReading,
): MeterReading {
  if (live && live.contextTokens > 0) return { tokens: live.contextTokens, stale: live.contextStale }
  return { tokens: known.tokens, stale: known.stale || !!live?.contextStale }
}
