import { EMPTY_CLAUDE_WINDOW, foldClaudeWindow, mergeClaudeWindow, type ClaudeWindow } from './claudeContext'
import { formatTokensShort } from './contextLimits'
import { contextLevel, type ContextLevel } from './sessionInfoBar'

interface ContextSelection {
  engine?: string | null
  accountId?: string | null
  accountChoice?: string | null
  threadId?: string | null
  model?: string | null
}

/** Also carries the window a Claude run reported. */
export interface CodexContext {
  selection: ContextSelection
  engine: 'codex' | null
  accountId: string | null | undefined
  threadId: string | null
  model: string | null
  streamId: string | null
  turnId: string | null
  seq: number
  retired: readonly string[]
  tokens: number | null
  limit: number | null
  compacted: boolean
  /** A fork or pick changed the scope before a new attempt was established. */
  awaitingScope: boolean
  /** Legacy measurements can only follow a compatible init in this window. */
  legacyInit: boolean
  /** An init has no account tag. Its first scope confirms a retained reading. */
  accountPending: boolean
  claude: ClaudeWindow
}

export function createCodexContext(selection: ContextSelection = {}): CodexContext {
  return {
    selection, engine: null, accountId: undefined, threadId: null, model: null,
    streamId: null, turnId: null, seq: 0, retired: [],
    tokens: null, limit: null, compacted: false, awaitingScope: false, legacyInit: false, accountPending: false,
    claude: EMPTY_CLAUDE_WINDOW,
  }
}

const id = (value: unknown) => typeof value === 'string' && value.trim().length > 0 ? value : null
const count = (value: unknown) =>
  typeof value === 'number' && Number.isSafeInteger(value) && value > 0 ? value : null
const engineOf = (value: unknown) => value === 'codex' || value === 'claude' ? value : null

function clearReading(state: CodexContext): CodexContext {
  return { ...state, tokens: null, limit: null, compacted: false }
}

export function reconcileCodexContext(current: CodexContext, update: ContextSelection): CodexContext {
  const selection = { ...current.selection, ...update }
  const prev = current.selection
  if (selection.engine === prev.engine && selection.accountId === prev.accountId
    && selection.accountChoice === prev.accountChoice && selection.threadId === prev.threadId && selection.model === prev.model) return current
  const switched = prev.engine && selection.engine && prev.engine !== selection.engine
  // A Claude window never survives an engine switch.
  const state = switched && current.claude !== EMPTY_CLAUDE_WINDOW ? { ...current, claude: EMPTY_CLAUDE_WINDOW } : current
  const changed = switched
    || (selection.engine && selection.engine !== 'codex' && state.engine === 'codex')
    || (selection.accountId !== undefined && ((prev.accountId !== undefined && selection.accountId !== prev.accountId)
      || (state.accountId !== undefined && selection.accountId !== state.accountId)))
    || (prev.accountChoice !== undefined && selection.accountChoice !== undefined
      && selection.accountChoice !== prev.accountChoice && selection.accountChoice !== state.accountId)
    || (selection.threadId && state.threadId && selection.threadId !== state.threadId && selection.threadId !== prev.threadId)
    || (prev.model && selection.model && selection.model !== prev.model && selection.model !== state.model)
  // Late metadata before any measurement has nothing to invalidate.
  const measured = state.streamId !== null || state.threadId !== null || state.tokens !== null || state.limit !== null
  if (!changed || !measured) return { ...state, selection }
  return clearReading({
    ...state, selection, engine: selection.engine === 'claude' ? null : state.engine,
    accountId: undefined, threadId: selection.threadId ?? state.threadId, model: null,
    awaitingScope: true, legacyInit: false,
  })
}

function applySample(state: CodexContext, record: Record<string, unknown>): CodexContext {
  const tokens = count(record.totalTokens)
  const limit = count(record.maxTokens)
  if (tokens === null && limit === null) return state
  return { ...state, tokens: tokens ?? state.tokens, limit: limit ?? state.limit, compacted: tokens === null && state.compacted }
}

function foldInit(state: CodexContext, record: Record<string, unknown>): CodexContext {
  const threadId = id(record.session_id)
  const model = id(record.model)
  const streamId = id(record.contextStreamId)
  if (!threadId || (streamId && (streamId === state.streamId || state.retired.includes(streamId)))) return state
  if (!streamId && state.streamId && !state.awaitingScope) return state
  const changed = state.awaitingScope || state.threadId !== threadId || state.model !== model
  return {
    ...(changed ? clearReading(state) : state),
    engine: streamId || record.engine === 'codex' ? 'codex' : state.engine,
    threadId, model, streamId, turnId: null, seq: 0,
    retired: state.streamId ? [...state.retired, state.streamId] : state.retired,
    awaitingScope: false, legacyInit: !streamId, accountPending: !!streamId,
  }
}

function foldUsage(state: CodexContext, record: Record<string, unknown>): CodexContext {
  if (record.engine !== 'codex') return state
  const model = id(record.model)
  const modern = ['phase', 'streamId', 'seq', 'threadId', 'turnId', 'accountId'].some(key => key in record)
  if (!modern) {
    if (!state.legacyInit || state.awaitingScope || !model || model !== state.model) return state
    return applySample({ ...state, engine: 'codex', accountId: state.selection.accountId }, record)
  }

  const streamId = id(record.streamId)
  const threadId = id(record.threadId)
  const turnId = id(record.turnId)
  const accountId = record.accountId === null ? null : id(record.accountId) ?? undefined
  const seq = count(record.seq)
  const scope = record.phase === 'scope'
  if ((!scope && record.phase !== 'sample') || !streamId || !seq || !threadId
    || (record.turnId !== null && !turnId) || accountId === undefined
    || (record.model !== null && !model)) return state

  const selectedAccount = state.selection.accountId
  if ((selectedAccount !== undefined && accountId !== selectedAccount)
    || (state.accountId !== undefined && accountId !== state.accountId && !(scope && state.accountPending))
    || (state.threadId && threadId !== state.threadId)
    || (!state.threadId && state.selection.threadId && threadId !== state.selection.threadId)
    || state.retired.includes(streamId)
    || (state.streamId && (streamId !== state.streamId || seq <= state.seq))) return state
  if (!scope && (state.awaitingScope || ((state.model !== null || (state.seq > 0 && state.accountId !== undefined)) && model !== state.model)
    || (state.seq > 0 && turnId !== state.turnId))) return state

  const changed = state.awaitingScope || model !== state.model
    || (state.accountId !== undefined && state.accountId !== accountId)
  const next = {
    ...(changed ? clearReading(state) : state),
    engine: 'codex' as const, accountId, threadId, model, streamId, turnId, seq,
    awaitingScope: false, legacyInit: false, accountPending: false,
  }
  return scope ? next : applySample(next, record)
}

function foldCompact(state: CodexContext, record: Record<string, unknown>): CodexContext {
  if (state.awaitingScope) return state
  const modern = ['contextStreamId', 'seq', 'threadId', 'turnId'].some(key => key in record)
  if (!modern) {
    return !state.streamId && state.legacyInit ? { ...state, compacted: true } : state
  }
  const streamId = id(record.contextStreamId)
  const threadId = id(record.threadId)
  const turnId = id(record.turnId)
  const seq = count(record.seq)
  if (!streamId || !threadId || !seq || (record.turnId !== null && !turnId)
    || state.retired.includes(streamId) || (state.streamId && state.streamId !== streamId)
    || (state.threadId && state.threadId !== threadId)
    || (!state.threadId && state.selection.threadId && state.selection.threadId !== threadId)
    || seq <= state.seq || (state.seq > 0 && state.turnId !== turnId)) return state
  return { ...state, engine: 'codex', streamId, threadId, turnId, seq, compacted: true }
}

export function foldCodexContext(current: CodexContext, event: unknown): CodexContext {
  if (!event || typeof event !== 'object' || Array.isArray(event)) return current
  const record = event as Record<string, unknown>
  const taggedEngine = engineOf(record.engine)
  const foldsClaude = current.selection.engine === 'claude' || (!current.selection.engine && !isCodexContext(current))
  const claude = foldsClaude ? foldClaudeWindow(current.claude, record) : current.claude
  const state = claude === current.claude ? current : { ...current, claude }
  if (state.selection.engine === 'claude' || taggedEngine === 'claude') return state
  if (record.type === '_puppeteer_fork') {
    return {
      ...createCodexContext(state.selection), engine: state.engine, awaitingScope: true,
      retired: state.streamId ? [...state.retired, state.streamId] : state.retired,
    }
  }
  if (record.type === 'system' && record.subtype === 'init') return foldInit(state, record)
  if (record.type === 'context_usage') return foldUsage(state, record)
  if (record.type === 'system' && record.subtype === 'compact_boundary') return foldCompact(state, record)
  if (record.type === 'result' && isCodexContext(state) && state.legacyInit) {
    const model = id(record.model)
    if (model && state.model !== model) return clearReading({ ...state, model, legacyInit: false })
  }
  return state
}

/** Combine a tail with the run's live state even when chat entries did not overlap. */
export function mergeCodexHistory(history: CodexContext, live: CodexContext): CodexContext {
  const past = reconcileCodexContext(history, live.selection)
  const merged = mergeReading(past, live)
  const claude = mergeClaudeWindow(past.claude, live.claude)
  return merged.claude === claude ? merged : { ...merged, claude }
}

function mergeReading(past: CodexContext, live: CodexContext): CodexContext {
  if (live.awaitingScope || live.selection.engine === 'claude') return live
  if (!live.threadId && live.engine === null) return past
  if (live.streamId && past.retired.includes(live.streamId)) return past
  if (!past.threadId || past.threadId !== live.threadId || past.awaitingScope
    || (live.accountId !== undefined && past.accountId !== undefined && live.accountId !== past.accountId)
    || (live.model && past.model && live.model !== past.model)) return live

  const sameStream = past.streamId === live.streamId
  if (sameStream && past.seq > live.seq) return past
  // Across producers only their shared identity matters, never the numeric cursor.
  return {
    ...live, engine: live.engine ?? past.engine,
    accountId: live.accountId === undefined ? past.accountId : live.accountId,
    model: live.model ?? past.model, tokens: live.tokens ?? past.tokens, limit: live.limit ?? past.limit,
    compacted: live.compacted || (live.tokens === null && past.compacted),
    retired: [...new Set([...past.retired, ...live.retired])].filter(stream => stream !== live.streamId),
  }
}

/** The selection a run's stored log is read with. */
export function runContextSelection(run?: { engine: string, codex_account_id: string | null }): ContextSelection {
  return { engine: run?.engine, accountId: run?.codex_account_id || undefined }
}

/**
 * State for a history page read from disk. The page may predate what this
 * window already knows: the run's live state, or a fork or pick still waiting
 * for its first reading. Both are kept over the page.
 */
export function reloadCodexHistory(page: CodexContext, prior: CodexContext, live?: CodexContext): CodexContext {
  return live || prior.awaitingScope ? mergeCodexHistory(page, live ?? prior) : page
}

export function isCodexContext(state: CodexContext): boolean {
  return state.selection.engine === 'codex' || state.engine === 'codex'
}

export interface CodexReading {
  tokens: number | null
  limit: number | null
  source: 'override' | 'session' | 'catalog' | 'unknown'
  stale: boolean
  rawPercent: number | null
  percent: number | null
  level: ContextLevel | null
}

export function resolveCodexReading(
  state: CodexContext, options: { override?: string | number | null; catalog?: number | null; warnPercent?: number } = {},
): CodexReading {
  const override = count(Number(options.override))
  const catalog = count(options.catalog)
  const limit = override ?? state.limit ?? catalog
  const source = override !== null ? 'override' : state.limit !== null ? 'session' : catalog !== null ? 'catalog' : 'unknown'
  const rawPercent = state.tokens !== null && limit !== null ? (state.tokens / limit) * 100 : null
  const warn = options.warnPercent
  return {
    tokens: state.tokens, limit, source, stale: state.tokens !== null && state.compacted, rawPercent,
    percent: rawPercent === null ? null : Math.min(100, Math.round(rawPercent)),
    level: rawPercent === null ? null : contextLevel(rawPercent, warn && Number.isFinite(warn) && warn > 0 ? warn : 80),
  }
}

export function codexReadingLabels(reading: CodexReading, t: (key: string) => string) {
  return {
    used: reading.tokens === null ? t('run.infoBar.context.unknownTokens') : formatTokensShort(reading.tokens),
    limit: reading.limit === null ? t('run.infoBar.context.unknownLimit') : formatTokensShort(reading.limit),
    source: reading.source === 'override' || reading.source === 'catalog'
      ? t(`run.infoBar.context.${reading.source}`)
      : '',
    pct: reading.percent,
  }
}
