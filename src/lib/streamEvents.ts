import { estimateCost } from './pricing'
import { STEP_MARK_TYPE, applyStepMark } from './stepMarks'
import { TURN_CUT_TYPE, parseTurnCut, type TurnCut } from './turnCut'
import { WORKER_RESULTS_TYPE, parseWorkerResults, attachCards, attachNudge, type WorkerResult } from './workerResults'
import { carriesOver, parseModelUsage, turnTotals, type ModelUsageMap } from './modelUsage'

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

/**
 * Local slash commands (`/compact`, `/login`, …) arrive as synthetic user
 * messages wrapped in `<command-*>` / `<local-command-stdout>` tags rather than
 * anything the user typed — preceded by a standalone `<local-command-caveat>`
 * preamble meant only for the model. Detect those, lift the structured bits
 * out, drop the caveat, and return whatever real text is left over (`null` when
 * the message had none of these tags; `''` when it was pure boilerplate). The
 * invocation and its stdout come as two adjacent messages, so a stdout-only
 * message is folded back into the preceding `command` entry.
 */
function handleCommandMessage(state: Pick<StreamState, 'entries'>, text: string): string | null {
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
  if (name) {
    state.entries.push({ kind: 'command', name, ...(args ? { args } : {}), ...(stdout ? { stdout } : {}) })
  } else if (stdout) {
    const last = state.entries[state.entries.length - 1]
    if (last && last.kind === 'command' && !last.stdout) last.stdout = stdout
    else state.entries.push({ kind: 'command', name: '', stdout })
  }
  return text
    .replace(CMD_CAVEAT_RE, '')
    .replace(CMD_NAME_RE, '')
    .replace(CMD_MSG_RE, '')
    .replace(CMD_ARGS_RE, '')
    .replace(CMD_STDOUT_RE, '')
    .trim()
}

const SKILL_BODY_RE = /^Base directory for this skill:\s*(\S+)/
const SESSION_NUDGE_PREFIX = '[session] '

/**
 * Classify a `type: 'user'` message that the harness injected rather than the
 * user typing it: a loaded skill body (`isSynthetic` on the live stream,
 * `isMeta` in transcripts), the conductor's worker-finished nudge, or any other
 * meta message. Returns null for a real user turn. Command wrappers are left to
 * `handleCommandMessage`, which already renders them as slim markers.
 */
function classifyInjected(
  e: Record<string, unknown>,
  text: string,
): Extract<StreamEntry, { kind: 'injected' }> | null {
  if (text.startsWith(SESSION_NUDGE_PREFIX)) {
    return { kind: 'injected', source: 'session', text: text.slice(SESSION_NUDGE_PREFIX.length).trim() }
  }
  if (e.isSynthetic !== true && e.isMeta !== true) return null
  if (text.includes('<command-name>') || text.includes('<local-command-')) return null
  const skill = SKILL_BODY_RE.exec(text)
  if (skill) {
    const name = skill[1].replace(/\/+$/, '').split('/').pop() || skill[1]
    return { kind: 'injected', source: 'skill', label: name, text }
  }
  return { kind: 'injected', source: 'system', text }
}

export type StreamEntry =
  | {
      kind: 'system'
      model?: string
      tools?: string[]
      cwd?: string
      sessionId?: string
      slashCommands?: string[]
      /** `claude_code_version` — decides whether usage totals carry over resumes. */
      cliVersion?: string
    }
  /**
   * `streaming`: still being assembled from partial deltas (live only).
   * `mid` / `block`: the engine's id of the message it came from and which of
   * that message's text blocks it is — what a structured quote is anchored by
   * (UX-29). Claude's `message.id` survives in transcripts; Codex gets one from
   * its sidecar. Absent while streaming and in logs written without one.
   * `sub`: written by a subagent (`parent_tool_use_id`), not the main thread;
   * absent on main-thread entries. Same on `thinking`, `tool` and `injected`.
   */
  | { kind: 'text'; text: string; streaming?: boolean; mid?: string; block?: number; sub?: boolean }
  | { kind: 'thinking'; text: string; streaming?: boolean; sub?: boolean }
  /**
   * `turn`: the Rewind snapshot taken before this prompt (Puppeteer's log only).
   * `quoteSet`: names the structured quotes the prompt carried (`runs::quotes`).
   */
  | {
      kind: 'user'
      text: string
      images?: ImageAttachment[]
      ideContext?: IdeContextItem[]
      turn?: number
      quoteSet?: string
      /** Pushed by this window when it sent the prompt; its echo (`lib/promptEcho`) is still due. */
      echoPending?: boolean
    }
  | { kind: 'ide-context'; items: IdeContextItem[] }
  /**
   * One compaction: the summary Claude injects and/or its `compact_boundary`,
   * which carries the window size before (and, on newer CLIs, after) it.
   * `summary` is '' while only the boundary has arrived.
   */
  | { kind: 'compact'; summary: string; preTokens?: number; postTokens?: number }
  | { kind: 'command'; name: string; args?: string; stdout?: string }
  /** Harness-injected user message (skill body, conductor nudge, meta) — collapsed by default. */
  | { kind: 'injected'; source: 'skill' | 'session' | 'system'; label?: string; text: string; sub?: boolean }
  /** The workers that finished a turn, one result card each (V3-30), with the nudge the conductor got after them. */
  | { kind: 'worker_results'; workers: WorkerResult[]; nudge?: string }
  /** The turn above was cut short (V3-29): a one-line mark, not a message. */
  | ({ kind: 'turn_cut' } & TurnCut)
  | {
      kind: 'tool'
      id: string
      name: string
      input: unknown
      displayName?: string
      serverDisplayName?: string
      sub?: boolean
      result?: { content: string; is_error: boolean }
      /** How long the call has run, from the engine's `tool_progress` (Claude). */
      elapsedSecs?: number
      /** Epoch ms the call started / its result came back, from `_puppeteer_step_at` log records. */
      startedAt?: number
      endedAt?: number
      /** The subagent / background task this call started (`task_progress`). */
      task?: TaskProgress
    }
  | {
      kind: 'result'
      text: string
      /** This turn's cost (for Claude: differenced from the SDK running totals). */
      cost_usd?: number
      cost_estimated?: boolean
      /** This turn's tokens, subagents included when `modelUsage` is present. */
      total_tokens?: number
      /** Raw SDK `modelUsage` running totals + the CLI that produced them. */
      model_usage?: ModelUsageMap
      cli_version?: string
      duration_ms?: number
      num_turns?: number
      is_error: boolean
    }
  | { kind: 'error'; text: string }
  | { kind: 'log'; level: string; text: string }
  /**
   * Claude switched this turn to its fallback model (AC-17): `model` was
   * overloaded or unavailable. The next turn tries `model` again.
   */
  | { kind: 'model-fallback'; model: string; fallback: string }

/** Progress of a task (subagent, background shell…) as of its latest `task_*` event. */
export interface TaskProgress {
  toolUses?: number
  tokens?: number
  durationMs?: number
  lastTool?: string
  /** One-line status, when the engine sends one. */
  summary?: string
  /** A `task_notification` arrived: the task ended (completed, failed or stopped). */
  done?: boolean
}

/**
 * What the engine is busy with that the log itself does not show (AC-14):
 * waiting out an API retry, or compacting the conversation. Live only — it is
 * derived from the stream by `nextLiveStatus`, never stored as an entry.
 */
export type LiveStatus =
  | { kind: 'retry'; attempt: number; maxRetries: number; delayMs: number; errorStatus: number | null }
  | { kind: 'compacting' }

export interface StreamState {
  entries: StreamEntry[]
  toolIndex: Map<string, number>
  /** Context-window occupancy after the last turn (parsed from a saved log). */
  contextTokens: number
  /** `contextTokens` predates the last `/compact` (see `ContextMeter`). */
  contextStale: boolean
  /** Model id seen on the latest `system.init` (for the context-window limit). */
  model: string | null
}

export function createStreamState(): StreamState {
  return { entries: [], toolIndex: new Map(), contextTokens: 0, contextStale: false, model: null }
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

// ── Partial messages (`includePartialMessages`) ──────────────────────────────
// Live runs receive `stream_event`s wrapping the Anthropic streaming events.
// A text/thinking `content_block_start` opens a `streaming` entry, its deltas
// grow it, and the complete `assistant` message that follows replaces it in
// place (see `partialSlot`). Deltas are never persisted, so a saved log parses
// exactly as before. Only the main thread streams: subagent blocks interleave
// with it and keep arriving whole.

type PartialKind = 'text' | 'thinking'

function applyPartialEvent(entries: StreamEntry[], e: Record<string, unknown>): void {
  if (e.parent_tool_use_id != null) return
  const ev = e.event as Record<string, unknown> | undefined
  if (!ev) return
  if (ev.type === 'content_block_start') {
    const cb = ev.content_block as Record<string, unknown> | undefined
    if (cb?.type === 'text') entries.push({ kind: 'text', text: String(cb.text ?? ''), streaming: true })
    else if (cb?.type === 'thinking') entries.push({ kind: 'thinking', text: String(cb.thinking ?? ''), streaming: true })
    return
  }
  if (ev.type !== 'content_block_delta') return
  const d = ev.delta as Record<string, unknown> | undefined
  const [kind, chunk]: [PartialKind, unknown] | [null, null] =
    d?.type === 'text_delta' ? ['text', d.text]
      : d?.type === 'thinking_delta' ? ['thinking', d.thinking]
        : [null, null]
  if (!kind || typeof chunk !== 'string' || !chunk) return
  // Deltas belong to the block opened last. If there is none (the view
  // attached mid-block), drop them: the complete message still arrives.
  const open = streamingIndices(entries)
  const i = open[open.length - 1]
  const target = i === undefined ? undefined : entries[i]
  if (target?.kind !== kind) return
  // New object, not a mutation: StreamLog's v-memo keys on entry identity.
  entries[i] = { ...target, text: target.text + chunk }
}

/** How far back streaming entries are looked for: a turn's open blocks sit at
 *  the tail, give or take a few entries pushed meanwhile (a follow-up, logs). */
const PARTIAL_LOOKBACK = 50

/** Indices (ascending) of the entries still being streamed. */
function streamingIndices(entries: StreamEntry[]): number[] {
  const out: number[] = []
  for (let i = entries.length - 1; i >= Math.max(0, entries.length - PARTIAL_LOOKBACK); i--) {
    const en = entries[i]
    if ((en.kind === 'text' || en.kind === 'thinking') && en.streaming) out.unshift(i)
  }
  return out
}

/**
 * Index of the streaming entry a complete `kind` block should replace: the
 * earliest open one of that kind (a message's blocks stream in order, then
 * arrive whole in the same order). -1 when the block wasn't streamed.
 */
function partialSlot(entries: StreamEntry[], kind: PartialKind): number {
  return streamingIndices(entries).find(i => entries[i].kind === kind) ?? -1
}

/** How many text blocks of message `mid` are already in (a message's blocks sit together). */
function priorTextBlocks(entries: StreamEntry[], mid: string): number {
  let n = 0
  for (let i = entries.length - 1; i >= Math.max(0, entries.length - PARTIAL_LOOKBACK); i--) {
    const en = entries[i]
    if (en.kind === 'text' && en.mid === mid) n++
  }
  return n
}

/** Settle entries left open by a turn that ended without its complete block. */
export function settlePartials(entries: StreamEntry[]): void {
  for (const i of streamingIndices(entries)) {
    const en = entries[i] as { kind: PartialKind; text: string }
    entries[i] = { kind: en.kind, text: en.text }
  }
}

/**
 * A `compact_boundary` opens the compaction's divider with its token counts;
 * the summary message that follows fills it in. The SDK stream says
 * `compact_metadata.pre_tokens`, a CLI transcript `compactMetadata.preTokens`.
 */
function applyCompactBoundary(entries: StreamEntry[], e: Record<string, unknown>): void {
  const meta = (e.compact_metadata ?? e.compactMetadata ?? {}) as Record<string, unknown>
  const count = (v: unknown) => (typeof v === 'number' && v > 0 ? v : undefined)
  const preTokens = count(meta.pre_tokens ?? meta.preTokens)
  const postTokens = count(meta.post_tokens ?? meta.postTokens)
  const tokens = {
    ...(preTokens !== undefined ? { preTokens } : {}),
    ...(postTokens !== undefined ? { postTokens } : {}),
  }
  const last = entries[entries.length - 1]
  // A summary that came first (an older order) takes the counts instead.
  if (last?.kind === 'compact' && last.summary && last.preTokens === undefined) {
    entries[entries.length - 1] = { ...last, ...tokens }
  } else {
    entries.push({ kind: 'compact', summary: '', ...tokens })
  }
}

/**
 * The tool call a `tool_progress` frame is about. A main-thread heartbeat has
 * its own id `<id>-heartbeat-<n>` and the call's id in `parent_tool_use_id`
 * (see src-tauri/src/runs/liveness.rs); a subagent's frame names its tool
 * directly and its parent is the subagent's own call, so that is never used.
 */
function progressToolId(toolIndex: Map<string, number>, e: Record<string, unknown>): string | null {
  const own = typeof e.tool_use_id === 'string' ? e.tool_use_id.replace(/-heartbeat-\d+$/, '') : ''
  if (own && toolIndex.has(own)) return own
  const parent = e.parent_tool_use_id
  if (e.heartbeat === true && typeof parent === 'string' && toolIndex.has(parent)) return parent
  return null
}

/**
 * Fold one stream event into the run's live status (AC-14). An `api_retry`
 * shows until the engine produces output again; `status: compacting` until the
 * status changes or the compaction's boundary lands. Returns `prev` itself
 * when nothing changed.
 */
export function nextLiveStatus(prev: LiveStatus | null, evt: unknown): LiveStatus | null {
  if (!evt || typeof evt !== 'object') return prev
  const e = evt as Record<string, unknown>
  const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : 0)
  if (e.type === 'system') {
    switch (e.subtype) {
      case 'api_retry':
        return {
          kind: 'retry',
          attempt: num(e.attempt),
          maxRetries: num(e.max_retries),
          delayMs: num(e.retry_delay_ms),
          errorStatus: typeof e.error_status === 'number' ? e.error_status : null,
        }
      case 'status':
        if (e.status === 'compacting') return prev?.kind === 'compacting' ? prev : { kind: 'compacting' }
        return prev?.kind === 'compacting' ? null : prev
      case 'compact_boundary':
      case 'init':
        return null
      default:
        return prev
    }
  }
  if (e.type === 'result') return null
  // Main-thread output: the request went through. A subagent streaming
  // meanwhile says nothing about the main thread's retry.
  if ((e.type === 'stream_event' || e.type === 'assistant') && e.parent_tool_use_id == null) return null
  return prev
}

export function applyStreamEvent(
  state: Pick<StreamState, 'entries' | 'toolIndex'>,
  evt: unknown,
): void {
  if (!evt || typeof evt !== 'object') return
  const e = evt as Record<string, unknown>
  const type = e.type

  if (type === 'system' && e.subtype === 'init') {
    state.entries.push({
      kind: 'system',
      model: typeof e.model === 'string' ? e.model : undefined,
      tools: Array.isArray(e.tools) ? (e.tools as string[]) : undefined,
      cwd: typeof e.cwd === 'string' ? e.cwd : undefined,
      sessionId: typeof e.session_id === 'string' ? e.session_id : undefined,
      slashCommands: Array.isArray(e.slash_commands) ? (e.slash_commands as unknown[]).map(String) : undefined,
      cliVersion: typeof e.claude_code_version === 'string' ? e.claude_code_version : undefined,
    })
    return
  }

  if (type === 'stream_event') {
    applyPartialEvent(state.entries, e)
    return
  }

  if (type === 'system' && e.subtype === 'compact_boundary') {
    applyCompactBoundary(state.entries, e)
    return
  }

  // The stream spells the models in snake_case, a saved transcript in camelCase.
  if (type === 'system' && e.subtype === 'model_fallback') {
    const str = (v: unknown) => (typeof v === 'string' ? v : '')
    const fallback = str(e.fallback_model) || str(e.fallbackModel)
    if (fallback) state.entries.push({ kind: 'model-fallback', model: str(e.original_model) || str(e.originalModel), fallback })
    return
  }

  if (type === STEP_MARK_TYPE) {
    applyStepMark(state, e)
    return
  }

  if (type === TURN_CUT_TYPE) {
    state.entries.push({ kind: 'turn_cut', ...parseTurnCut(e) })
    return
  }

  if (type === WORKER_RESULTS_TYPE) {
    const workers = parseWorkerResults(e)
    if (workers.length && !attachCards(state.entries, workers)) state.entries.push({ kind: 'worker_results', workers })
    return
  }

  if (type === 'tool_progress') {
    const id = progressToolId(state.toolIndex, e)
    const idx = id ? state.toolIndex.get(id) : undefined
    const entry = idx === undefined ? undefined : state.entries[idx]
    const secs = typeof e.elapsed_time_seconds === 'number' ? Math.floor(e.elapsed_time_seconds) : null
    // New object, not a mutation: StreamLog's v-memo keys on entry identity.
    if (idx !== undefined && entry?.kind === 'tool' && !entry.result && secs !== null && secs !== entry.elapsedSecs) {
      state.entries[idx] = { ...entry, elapsedSecs: secs }
    }
    return
  }

  if (type === 'system' && (e.subtype === 'task_progress' || e.subtype === 'task_notification')) {
    const idx = typeof e.tool_use_id === 'string' ? state.toolIndex.get(e.tool_use_id) : undefined
    const entry = idx === undefined ? undefined : state.entries[idx]
    if (idx === undefined || entry?.kind !== 'tool') return
    const usage = (e.usage ?? {}) as Record<string, unknown>
    const num = (v: unknown) => (typeof v === 'number' ? v : undefined)
    const str = (v: unknown) => (typeof v === 'string' && v ? v : undefined)
    const prev = entry.task ?? {}
    state.entries[idx] = {
      ...entry,
      task: {
        toolUses: num(usage.tool_uses) ?? prev.toolUses,
        tokens: num(usage.total_tokens) ?? prev.tokens,
        durationMs: num(usage.duration_ms) ?? prev.durationMs,
        lastTool: str(e.last_tool_name) ?? prev.lastTool,
        summary: str(e.summary) ?? prev.summary,
        done: e.subtype === 'task_notification',
      },
    }
    return
  }

  if (type === 'assistant') {
    const message = e.message as Record<string, unknown> | undefined
    const content = (message?.content ?? []) as unknown[]
    const metaById = new Map<string, { displayName?: string; serverDisplayName?: string }>()
    const meta = e.tool_use_meta
    if (Array.isArray(meta)) {
      for (const raw of meta) {
        if (!raw || typeof raw !== 'object') continue
        const m = raw as Record<string, unknown>
        const id = typeof m.id === 'string' ? m.id : ''
        if (!id) continue
        metaById.set(id, {
          displayName: typeof m.display_name === 'string' ? m.display_name : undefined,
          serverDisplayName: typeof m.server_display_name === 'string' ? m.server_display_name : undefined,
        })
      }
    }
    const mainThread = e.parent_tool_use_id == null
    const subFlag = mainThread ? {} : { sub: true as const }
    // The SDK sends a message one content block per event, all with the same
    // id: number its text blocks across those events.
    const mid = typeof message?.id === 'string' && message.id ? message.id : undefined
    let textBlock = mid ? priorTextBlocks(state.entries, mid) : 0
    for (const block of content) {
      if (!block || typeof block !== 'object') continue
      const b = block as Record<string, unknown>
      if (b.type === 'text' || b.type === 'thinking') {
        const entry: StreamEntry = b.type === 'text'
          ? { kind: 'text', text: String(b.text ?? ''), ...(mid ? { mid, block: textBlock++ } : {}), ...subFlag }
          : { kind: 'thinking', text: String(b.thinking ?? ''), ...subFlag }
        // The complete block replaces the entry its deltas built, in place.
        const slot = mainThread ? partialSlot(state.entries, entry.kind) : -1
        if (slot >= 0) state.entries[slot] = entry
        else state.entries.push(entry)
      } else if (b.type === 'tool_use') {
        const id = String(b.id ?? '')
        const idx = state.entries.length
        const toolMeta = metaById.get(id) ?? {}
        state.entries.push({
          kind: 'tool',
          id,
          name: String(b.name ?? 'tool'),
          input: b.input,
          ...subFlag,
          ...(toolMeta.displayName ? { displayName: toolMeta.displayName } : {}),
          ...(toolMeta.serverDisplayName ? { serverDisplayName: toolMeta.serverDisplayName } : {}),
        })
        if (id) state.toolIndex.set(id, idx)
      }
    }
    return
  }

  if (type === 'user') {
    const message = e.message as Record<string, unknown> | undefined
    const rawContent = message?.content
    const turn = typeof e.turn === 'number' ? e.turn : undefined
    const quoteSet = typeof e.quote_set === 'string' && e.quote_set ? e.quote_set : undefined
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
        if (subUser) injected.sub = true
        if (!attachNudge(state.entries, injected)) state.entries.push(injected)
        return
      }
      if (subUser) return
      const rest = handleCommandMessage(state, text)
      if (rest !== null) {
        if (rest) finalizeUserEntry(state, rest, undefined, turn, quoteSet)
        return
      }
      finalizeUserEntry(state, text, undefined, turn, quoteSet)
      return
    }
    const content = (rawContent ?? []) as unknown[]
    // A real user turn we sent may bundle text + image blocks; merge them into a
    // single 'user' bubble. tool_result blocks (the SDK's echo of tool outputs)
    // are folded back into their originating tool entry instead.
    let userText = ''
    const userImages: ImageAttachment[] = []
    for (const block of content) {
      if (!block || typeof block !== 'object') continue
      const b = block as Record<string, unknown>
      if (b.type === 'tool_result') {
        const useId = String(b.tool_use_id ?? '')
        const text = blockText(b.content)
        const isError = !!b.is_error
        const idx = state.toolIndex.get(useId)
        if (idx !== undefined) {
          const entry = state.entries[idx]
          if (entry && entry.kind === 'tool') {
            entry.result = { content: text, is_error: isError }
          }
        }
      } else if (b.type === 'text') {
        const text = String(b.text ?? '').trim()
        if (text) userText = userText ? `${userText}\n${text}` : text
      } else if (b.type === 'image') {
        const img = parseImageBlock(b)
        if (img) userImages.push(img)
      }
    }
    if (userText) {
      const injected = classifyInjected(e, userText)
      if (injected) {
        if (subUser) injected.sub = true
        if (!attachNudge(state.entries, injected)) state.entries.push(injected)
        return
      }
    }
    if (subUser) return
    if (userText) {
      const rest = handleCommandMessage(state, userText)
      if (rest !== null) userText = rest
    }
    if (userText || userImages.length) {
      finalizeUserEntry(state, userText, userImages, turn, quoteSet)
    }
    return
  }

  if (type === 'result') {
    // A turn cut short (interrupt, error) never sends the complete block: keep
    // what was streamed, but as a settled entry.
    settlePartials(state.entries)
    // Claude's SDK echoes the final assistant message in `result`, which we
    // already rendered as a `text` entry — drop it here so the "Completed"
    // summary doesn't duplicate that content. (Codex sends no result text.)
    const resultText = String(e.result ?? '')
    const lastText = [...state.entries].reverse().find((x) => x.kind === 'text')
    const isDuplicate = !!resultText && lastText?.kind === 'text' && lastText.text.trim() === resultText.trim()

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

    state.entries.push({
      kind: 'result',
      text: isDuplicate ? '' : resultText || failedResultReasons(e),
      cost_usd: costUsd,
      cost_estimated: costEstimated,
      total_tokens: turnTokens > 0 ? turnTokens : undefined,
      model_usage: modelUsage ?? (prev?.model_usage && sameProcess ? prev.model_usage : undefined),
      cli_version: cliVersion ?? (sameProcess ? prev?.cli_version : undefined),
      duration_ms: typeof e.duration_ms === 'number' ? e.duration_ms : undefined,
      num_turns: typeof e.num_turns === 'number' ? e.num_turns : undefined,
      is_error: !!e.is_error,
    })
    return
  }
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

/** Sum every input-side token (incl. cache) plus output for one `usage` blob. */
function sumUsage(usage: Record<string, unknown> | undefined): number | null {
  if (!usage || typeof usage !== 'object') return null
  const tok = (k: string) => (typeof usage[k] === 'number' ? (usage[k] as number) : 0)
  const total =
    tok('input_tokens') +
    tok('output_tokens') +
    tok('cache_creation_input_tokens') +
    tok('cache_read_input_tokens')
  return total > 0 ? total : null
}

/**
 * Tokens occupying the context window after a single `assistant` message — its
 * per-API-call `usage` (uncached input + cache read/creation + output). This is
 * the true window occupancy at that point in the turn: the whole prior history
 * rides in as `cache_read_input_tokens`, so the figure grows turn over turn.
 *
 * Deliberately ignores `result` events: in an agentic turn the SDK makes many
 * model calls and the `result` usage is their *cumulative sum*, which massively
 * over-counts the window (and swings with how many tool calls ran). Use
 * `extractTurnTotalTokens` for that cumulative figure instead.
 */
export function extractContextTokens(evt: unknown): number | null {
  if (!evt || typeof evt !== 'object') return null
  const e = evt as Record<string, unknown>
  if (e.type !== 'assistant') return null
  // A subagent's message (RT-09): its own, smaller window, not the session's.
  if (e.parent_tool_use_id != null) return null
  const message = e.message as Record<string, unknown> | undefined
  return sumUsage(message?.usage as Record<string, unknown> | undefined)
}

/**
 * Cumulative token usage for a whole turn, read from the `result` event. Sums
 * across every model call the turn made, so it is *not* a context-window size —
 * use it only as a last-resort occupancy estimate for engines that never emit
 * per-message `assistant` usage.
 */
export function extractTurnTotalTokens(evt: unknown): number | null {
  if (!evt || typeof evt !== 'object') return null
  const e = evt as Record<string, unknown>
  if (e.type !== 'result') return null
  return sumUsage(e.usage as Record<string, unknown> | undefined)
}

/** True when the event is a compaction boundary (context was just shrunk). */
export function isCompactBoundary(evt: unknown): boolean {
  if (!evt || typeof evt !== 'object') return false
  const e = evt as Record<string, unknown>
  return e.type === 'system' && e.subtype === 'compact_boundary'
}

/** The context meter's fields, on a live session or a parsed log window. */
export interface ContextMeter {
  contextTokens: number
  /**
   * The figure predates the last `/compact` (RT-09): the window was shrunk but
   * no reply has measured it again. The meter stays, marked as re-measuring.
   */
  contextStale: boolean
  /** True once a per-message `assistant` usage has set `contextTokens`. */
  sawAssistantUsage: boolean
}

/**
 * Feeds one event to the context meter: the LATEST per-message `assistant`
 * usage is the window size, the cumulative `result` total only a fallback for
 * engines without per-message usage. A compaction keeps a figure (the
 * boundary's `post_tokens` when given, else the one before) marked stale until
 * the next usage, instead of 0 — which hid the meter (RT-09).
 */
export function applyContextUsage(m: ContextMeter, evt: unknown): void {
  if (isCompactBoundary(evt)) {
    const meta = (evt as Record<string, unknown>).compact_metadata as Record<string, unknown> | undefined
    const post = Number(meta?.post_tokens)
    if (Number.isFinite(post) && post > 0) m.contextTokens = post
    m.contextStale = true
    m.sawAssistantUsage = false
    return
  }
  const ctx = extractContextTokens(evt)
  if (ctx !== null) {
    m.contextTokens = ctx
    m.contextStale = false
    m.sawAssistantUsage = true
  } else if (!m.sawAssistantUsage) {
    const total = extractTurnTotalTokens(evt)
    if (total !== null) {
      m.contextTokens = total
      m.contextStale = false
    }
  }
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

export function parseStreamLog(raw: string): StreamState | null {
  const lines = raw.split(/\r?\n/).filter((l) => l.trim().length > 0)
  if (lines.length === 0) return null

  let firstNonStderr: string | null = null
  for (const line of lines) {
    if (line.startsWith('[stderr]')) continue
    firstNonStderr = line
    break
  }
  if (!firstNonStderr) return null

  try {
    const head = JSON.parse(firstNonStderr)
    if (!head || typeof head !== 'object' || typeof (head as Record<string, unknown>).type !== 'string') {
      return null
    }
  } catch {
    return null
  }

  return parseStreamLogWindow(lines)
}

/**
 * Parse a set of log records into stream state.
 *
 * Unlike `parseStreamLog` this takes records that may be a WINDOW out of the
 * middle/end of a log rather than the whole thing, so it does no "is this really
 * a stream log?" head check and never returns null — the caller already knows.
 *
 * `seedModel` covers what a window structurally cannot see: the model id is
 * announced once in the `system.init` record at the very top of the log, so a
 * tail window has no way to recover it, and without it the context-window limit
 * is unknown. The backend ships that record separately as the page `preamble`.
 *
 * A `tool_result` whose matching `tool_use` fell outside the window simply
 * doesn't attach (`applyStreamEvent` ignores an unknown id) — correct here,
 * since the tool call it belongs to isn't being rendered either.
 */
export function parseStreamLogWindow(
  lines: string[],
  opts?: { seedModel?: string | null },
): StreamState {
  const state = createStreamState()
  // Reconstruct context-window occupancy the same way the live store does:
  // the LATEST per-message `assistant` usage (newest message = true current
  // window size), marked stale on compaction, with the cumulative `result` total
  // only as a fallback for engines that never emit per-message usage. A
  // high-water max would stay pinned to an earlier spike after the window
  // shrinks. See `applyContextUsage`.
  const meter: ContextMeter = { contextTokens: 0, contextStale: false, sawAssistantUsage: false }
  for (const line of lines) {
    const logMatch = line.match(/^\[log:([a-z]+)\]\s?([\s\S]*)$/)
    if (logMatch) {
      state.entries.push({ kind: 'log', level: logMatch[1], text: logMatch[2] })
      continue
    }
    if (line.startsWith('[stderr]')) {
      state.entries.push({ kind: 'error', text: line.slice('[stderr]'.length).trim() })
      continue
    }
    try {
      const parsed = JSON.parse(line)
      applyStreamEvent(state, parsed)
      applyContextUsage(meter, parsed)
    } catch {
    }
  }
  state.contextTokens = meter.contextTokens
  state.contextStale = meter.contextStale
  // Latest model id seen on a system.init entry — feeds the context limit.
  for (let i = state.entries.length - 1; i >= 0; i--) {
    const e = state.entries[i]
    if (e.kind === 'system' && e.model) {
      state.model = e.model
      break
    }
  }
  if (!state.model && opts?.seedModel) state.model = opts.seedModel
  return state
}

/** Pull just the model id out of a page preamble record, without emitting an entry. */
export function modelFromPreamble(preamble: string | null | undefined): string | null {
  if (!preamble) return null
  try {
    const parsed = JSON.parse(preamble)
    const state = createStreamState()
    applyStreamEvent(state, parsed)
    for (const e of state.entries) if (e.kind === 'system' && e.model) return e.model
  } catch {
    /* not JSON — nothing to recover */
  }
  return null
}

function ideContextLine(it: IdeContextItem): string {
  const verb = it.kind === 'selection' ? 'Selected' : it.kind === 'opened' ? 'Opened' : 'Context'
  return `⊕ ${verb}${it.path ? ` ${it.path}` : ''}${it.detail ? ` ${it.detail}` : ''}`.trimEnd()
}

export function entriesToPlainText(entries: StreamEntry[]): string {
  const parts: string[] = []
  for (const e of entries) {
    switch (e.kind) {
      case 'system':
        parts.push(`▸ session started${e.model ? ` (${e.model})` : ''}`)
        break
      case 'text':
        parts.push(e.text)
        break
      case 'user': {
        const ctx = (e.ideContext ?? []).map(ideContextLine)
        parts.push([...ctx, `> ${e.text}`].join('\n'))
        break
      }
      case 'ide-context':
        for (const it of e.items) parts.push(ideContextLine(it))
        break
      case 'compact':
        parts.push('— context compacted —')
        break
      case 'command': {
        const head = `⌘ ${e.name}${e.args ? ` ${e.args}` : ''}`.trimEnd()
        parts.push(e.stdout ? `${head}\n  → ${e.stdout}` : head)
        break
      }
      case 'injected':
        parts.push(`⋯ ${e.source}${e.label ? `: ${e.label}` : ''}`)
        break
      case 'thinking':
        parts.push(`(thinking) ${e.text}`)
        break
      case 'tool': {
        const inputStr =
          typeof e.input === 'string' ? e.input : JSON.stringify(e.input ?? {})
        const label = e.displayName ? `${e.displayName} (${e.name})` : e.name
        parts.push(`◆ ${e.serverDisplayName ? `${e.serverDisplayName} · ` : ''}${label}(${inputStr.length > 200 ? inputStr.slice(0, 200) + '…' : inputStr})`)
        if (e.result) {
          const head = e.result.content.split('\n').slice(0, 6).join('\n')
          parts.push(`  ${e.result.is_error ? '✗' : '→'} ${head}${
            e.result.content.split('\n').length > 6 ? '\n  …' : ''
          }`)
        }
        break
      }
      case 'result': {
        const dur = e.duration_ms ? `${(e.duration_ms / 1000).toFixed(1)}s` : ''
        const cost = e.cost_usd ? `$${e.cost_usd.toFixed(4)}` : ''
        const turns = e.num_turns ? `${e.num_turns} turns` : ''
        const meta = [dur, turns, cost].filter(Boolean).join(' · ')
        parts.push(`${e.is_error ? '✗ failed' : '✓ done'}${meta ? ' — ' + meta : ''}`)
        if (e.text) parts.push(e.text)
        break
      }
      case 'error':
        parts.push(`[stderr] ${e.text}`)
        break
      case 'log':
        parts.push(`[${e.level}] ${e.text}`)
        break
    }
  }
  return parts.join('\n\n')
}
