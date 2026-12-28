import { createCodexContext, foldCodexContext, isCodexContext, type CodexContext } from './codexContext'
import { STEP_MARK_TYPE, applyStepMark } from './stepMarks'
import { TURN_END_TYPE, applyTurnEnd } from './turnEndMarks'
import { TURN_CUT_TYPE, parseTurnCut, type TurnCut } from './turnCut'
import { WORKER_RESULTS_TYPE, parseWorkerResults, attachCards, type WorkerResult } from './workerResults'
import type { ModelUsageMap } from './modelUsage'
import type { ToolResultImage } from './toolResultImages'
import { applyPartialEvent, countMainTextBlocks, partialSlot, priorTextBlocks } from './streamPartials'
import { applyUserEvent, type IdeContextItem, type ImageAttachment } from './streamUserMessage'
import { applyResultEvent } from './streamResult'
import { dropEchoedErrors, echoesTurnResult } from './streamErrorDedupe'
import { applyContextUsage, type ContextMeter } from './contextMeter'
import { subagentFlags } from './subagentGroups'
import { PROMPT_SUGGESTION_TYPE, applyPromptSuggestion } from './promptSuggestion'
import { parseSlashMeta, type SlashMeta } from './codexSlash'
import { asyncQuestionOf, type AsyncQuestion } from './asyncQuestion'
import { localCommandOutput } from './localCommandOutput'

/** The record the app writes after its own `/compact` before the cache expired (TR-16, `runs/precompact.rs`). */
export const AUTO_COMPACT_TYPE = '_puppeteer_auto_compact'

export { parseIdeContext } from './streamUserMessage'
export type { IdeContextItem, ImageAttachment } from './streamUserMessage'
export { settlePartials } from './streamPartials'
export { applyContextUsage, extractContextTokens, extractTurnTotalTokens, isCompactBoundary } from './contextMeter'
export type { ContextMeter } from './contextMeter'

/**
 * Every entry may end an answer: `turnEndAt` (epoch ms) is when it finished and
 * `turnDurationMs` how long it took when no `result` says so (a mirrored log),
 * both from a `_puppeteer_turn_end` record (lib/turnEndMarks).
 */
export type StreamEntry = (
  | {
      kind: 'system'
      model?: string
      tools?: string[]
      cwd?: string
      sessionId?: string
      slashCommands?: string[]
      /** Codex: where each of `slashCommands` comes from (lib/codexSlash). */
      slashMeta?: SlashMeta[]
      /** `claude_code_version` — decides whether usage totals carry over resumes. */
      cliVersion?: string
      /** Skill names and MCP server names the engine lists, for the composer's `@` popup (lib/mentionSources). */
      skills?: string[]
      mcpServers?: string[]
      /** Same model, tool count and cwd as the system entry before it: no banner (the entry stays for the palette). */
      repeat?: boolean
    }
  /**
   * `streaming`: still being assembled from partial deltas (live only).
   * `mid` / `block`: the engine's id of the message it came from and which of
   * that message's text blocks it is — what a structured quote is anchored by
   * (UX-29). Claude's `message.id` survives in transcripts; Codex gets one from
   * its sidecar. Absent while streaming and in logs written without one.
   * `sub`: written by a subagent (`parent_tool_use_id`), not the main thread;
   * absent on main-thread entries. `parent`: that `parent_tool_use_id`, the
   * Agent call the subagent works for (lib/subagentGroups shows the entry in
   * its card). Same on `thinking`, `tool` and `injected`.
   * `phase`: Codex's own word on what the text is, `commentary` or
   * `final_answer`; absent for Claude.
   * `question`: a Codex async question (`message.async_question`, main thread
   * only), drawn as a card the user answers (lib/asyncQuestion); never a phase.
   */
  | { kind: 'text'; text: string; streaming?: boolean; mid?: string; block?: number; sub?: boolean; parent?: string; phase?: string; question?: AsyncQuestion }
  | { kind: 'thinking'; text: string; streaming?: boolean; sub?: boolean; parent?: string }
  /**
   * `turn`: the Rewind turn recorded before this prompt (Puppeteer's log only).
   * `quoteSet`: names the structured quotes the prompt carried (`runs::quotes`).
   * `steer`: sent while the agent ran (`runs::steer_run`); no turn of its own (lib/streamSteer).
   */
  | {
      kind: 'user'
      text: string
      images?: ImageAttachment[]
      ideContext?: IdeContextItem[]
      turn?: number
      quoteSet?: string
      steer?: boolean
      /** The steer's id as its log record names it (`steer_id`); the sending window sets it on its own echo (lib/promptEcho). */
      steerId?: string
      /** Pushed by this window when it sent the prompt; its echo (`lib/promptEcho`) is still due. */
      echoPending?: boolean
      /** Epoch ms the prompt was handed to the engine (or, mirrored, written to the transcript). */
      at?: number
    }
  | { kind: 'ide-context'; items: IdeContextItem[] }
  /**
   * One compaction: the summary Claude injects and/or its `compact_boundary`,
   * which carries the window size before (and, on newer CLIs, after) it.
   * `summary` is '' while only the boundary has arrived.
   */
  | { kind: 'compact'; summary: string; preTokens?: number; postTokens?: number }
  /** A local slash command; `stdoutMore`: the part of its output shown only on a click (`/compact`'s hook report). */
  | { kind: 'command'; name: string; args?: string; stdout?: string; stdoutMore?: string }
  /** Harness-injected user message (skill body, conductor nudge, task wake-up, interrupt, meta) — collapsed by default. */
  | { kind: 'injected'; source: 'skill' | 'session' | 'system' | 'task' | 'interrupt'; label?: string; text: string; sub?: boolean; parent?: string }
  /** The workers that finished a turn, one result card each (V3-30), with the nudge the conductor got after them. */
  | { kind: 'worker_results'; workers: WorkerResult[]; nudge?: string }
  /** The turn above was cut short (V3-29): a one-line mark, not a message. */
  | ({ kind: 'turn_cut' } & TurnCut)
  /** The app sent `/compact` by itself before the cache expired (TR-16): a one-line mark. */
  | { kind: 'auto_compact' }
  | {
      kind: 'tool'
      id: string
      name: string
      input: unknown
      displayName?: string
      serverDisplayName?: string
      sub?: boolean
      parent?: string
      /** `images`: the result's pictures, taken out of `content` (CA-24). */
      result?: { content: string; is_error: boolean; images?: ToolResultImage[] }
      /** How long the call has run, from the engine's `tool_progress` (Claude). */
      elapsedSecs?: number
      /** Epoch ms the call started / its result came back, from `_puppeteer_step_at` log records. */
      startedAt?: number
      endedAt?: number
      /** The subagent / background task this call started (`task_started`, `task_progress`). */
      task?: TaskProgress
      /** An Agent call's sub-agent: the model its latest message names (UX-140). */
      agentModel?: string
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
      /** Codex: the failure's `codexErrorInfo` code, e.g. 'usageLimitExceeded' (lib/streamResult). */
      error_code?: string
      /** FU-58: the CLI texts of auto-mode skips on a turn that ended well (lib/autoModeUnchecked), shown as a muted note. */
      auto_mode_unchecked?: string[]
      /** The SDK's suggested next prompt, sent after this result (UX-104, lib/promptSuggestion). */
      suggestion?: string
    }
  | { kind: 'error'; text: string }
  /** `mark`: a resume / fork / stop line the app writes between sessions (`stderrEntry`). */
  | { kind: 'log'; level: string; text: string; mark?: boolean }
  /**
   * Claude switched this turn to its fallback model (AC-17): `model` was
   * overloaded or unavailable. The next turn tries `model` again.
   */
  | { kind: 'model-fallback'; model: string; fallback: string }
  /**
   * A plain-text line the engine shows the user (`system` / `informational`): a hook's
   * block reason, hook feedback, a notice. `level` as the engine sends it.
   */
  | { kind: 'notice'; level: string; text: string; toolUseId?: string }
) & { turnEndAt?: number; turnDurationMs?: number }

/** Progress of a task (subagent, background shell…) as of its latest `task_*` event. */
export interface TaskProgress {
  /** The engine's id of the task, as the background-task list names it. */
  taskId?: string
  toolUses?: number
  tokens?: number
  durationMs?: number
  lastTool?: string
  /** One-line status, when the engine sends one. */
  summary?: string
  /** How the task ended, from its notification: `completed`, `failed` or `stopped`. */
  status?: string
  /** A background agent's final report, when it handed back (`handback_report`). */
  report?: string
  /** The engine runs it in the background (`task_started.is_backgrounded`), asked or not (UX-115). */
  backgrounded?: boolean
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
  codexContext: CodexContext
  entries: StreamEntry[]
  toolIndex: Map<string, number>
  /** Context-window occupancy after the last turn (parsed from a saved log). */
  contextTokens: number
  /** `contextTokens` predates the last `/compact` (see `ContextMeter`). */
  contextStale: boolean
  /** TR-07: the prompt cache's TTL in ms, null when unknown (see `ContextMeter`). */
  cacheTtlMs: number | null
  /** Model id seen on the latest `system.init` (for the context-window limit). */
  model: string | null
}

export function createStreamState(): StreamState {
  return { codexContext: createCodexContext(), entries: [], toolIndex: new Map(), contextTokens: 0, contextStale: false, cacheTtlMs: null, model: null }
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
 * An `informational` line (a hook's block reason, hook feedback, a notice) as
 * plain text; one without text adds nothing. The engine repeats a tool's
 * progress line under one `tool_use_id`: the newest replaces the older line.
 */
function applyNotice(entries: StreamEntry[], e: Record<string, unknown>): void {
  const text = typeof e.content === 'string' ? e.content.trim() : ''
  if (!text) return
  const level = typeof e.level === 'string' ? e.level : 'info'
  const toolUseId = typeof e.tool_use_id === 'string' ? e.tool_use_id : undefined
  const entry: StreamEntry = { kind: 'notice', level, text, ...(toolUseId ? { toolUseId } : {}) }
  // A loop, not findLastIndex: tsconfig's lib is ES2020.
  let at = -1
  for (let i = entries.length - 1; toolUseId && i >= 0; i--) {
    const x = entries[i]
    if (x.kind === 'notice' && x.toolUseId === toolUseId) { at = i; break }
  }
  // A new object either way: StreamLog's v-memo keys on the entry's identity.
  if (at >= 0) entries[at] = entry
  else entries.push(entry)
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
 * Only a sub-agent's own messages say which model it runs on: keep it on its
 * Agent call. The latest wins, so a switch to the fallback model shows. A
 * `<synthetic>` message (an API error the CLI writes) names no real model.
 */
function noteAgentModel(state: Pick<StreamState, 'entries' | 'toolIndex'>, parent: unknown, model: unknown) {
  if (typeof parent !== 'string' || typeof model !== 'string' || !model || model.startsWith('<')) return
  const idx = state.toolIndex.get(parent)
  const entry = idx === undefined ? undefined : state.entries[idx]
  // New object, not a mutation: StreamLog's v-memo keys on entry identity.
  if (idx !== undefined && entry?.kind === 'tool' && entry.agentModel !== model) state.entries[idx] = { ...entry, agentModel: model }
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

// Claude re-sends its init every turn and Codex on every restart: the banner
// only says something when the model, tools or cwd changed since the last one.
function repeatsLastInit(entries: StreamEntry[], next: Extract<StreamEntry, { kind: 'system' }>): boolean {
  for (let i = entries.length - 1; i >= 0; i--) {
    const prev = entries[i]
    if (prev.kind !== 'system') continue
    return prev.model === next.model && prev.cwd === next.cwd && (prev.tools?.length ?? 0) === (next.tools?.length ?? 0)
  }
  return false
}

// `mcp_servers` is `{ name, status, source? }[]`; only the names are kept.
function initServerNames(list: unknown[]): string[] {
  const names: string[] = []
  for (const s of list) {
    const name = s && typeof s === 'object' ? (s as Record<string, unknown>).name : undefined
    if (typeof name === 'string') names.push(name)
  }
  return names
}

export function applyStreamEvent(
  state: Pick<StreamState, 'entries' | 'toolIndex'>,
  evt: unknown,
): void {
  if (!evt || typeof evt !== 'object') return
  const e = evt as Record<string, unknown>
  const type = e.type

  if (type === 'system' && e.subtype === 'init') {
    const entry: Extract<StreamEntry, { kind: 'system' }> = {
      kind: 'system',
      model: typeof e.model === 'string' ? e.model : undefined,
      tools: Array.isArray(e.tools) ? (e.tools as string[]) : undefined,
      cwd: typeof e.cwd === 'string' ? e.cwd : undefined,
      sessionId: typeof e.session_id === 'string' ? e.session_id : undefined,
      slashCommands: Array.isArray(e.slash_commands) ? (e.slash_commands as unknown[]).map(String) : undefined,
      slashMeta: parseSlashMeta(e),
      cliVersion: typeof e.claude_code_version === 'string' ? e.claude_code_version : undefined,
      skills: Array.isArray(e.skills) ? e.skills.filter((s): s is string => typeof s === 'string') : undefined,
      mcpServers: Array.isArray(e.mcp_servers) ? initServerNames(e.mcp_servers) : undefined,
    }
    if (repeatsLastInit(state.entries, entry)) entry.repeat = true
    state.entries.push(entry)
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

  // A hook's block reason and other engine notices (SDKInformationalMessage). Same key in a saved log.
  if (type === 'system' && e.subtype === 'informational') {
    applyNotice(state.entries, e)
    return
  }

  if (type === STEP_MARK_TYPE) {
    applyStepMark(state, e)
    return
  }

  if (type === TURN_END_TYPE) {
    applyTurnEnd(state, e)
    return
  }

  if (type === TURN_CUT_TYPE) {
    state.entries.push({ kind: 'turn_cut', ...parseTurnCut(e) })
    return
  }

  if (type === AUTO_COMPACT_TYPE) {
    state.entries.push({ kind: 'auto_compact' })
    return
  }

  if (type === WORKER_RESULTS_TYPE) {
    const workers = parseWorkerResults(e)
    if (!workers.length) return
    // Cards of workers the conductor read itself (`session_wait`, CO-19): no nudge goes with
    // them, so none is attached, before or after.
    if (e.nudge === false) state.entries.push({ kind: 'worker_results', workers, nudge: '' })
    else if (!attachCards(state.entries, workers)) state.entries.push({ kind: 'worker_results', workers })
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

  if (type === 'system' && (e.subtype === 'task_started' || e.subtype === 'task_progress' || e.subtype === 'task_notification')) {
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
        taskId: str(e.task_id) ?? prev.taskId,
        toolUses: num(usage.tool_uses) ?? prev.toolUses,
        tokens: num(usage.total_tokens) ?? prev.tokens,
        durationMs: num(usage.duration_ms) ?? prev.durationMs,
        lastTool: str(e.last_tool_name) ?? prev.lastTool,
        summary: str(e.summary) ?? prev.summary,
        status: str(e.status) ?? prev.status,
        report: str((e.handback_report as Record<string, unknown> | undefined)?.text) ?? prev.report,
        backgrounded: e.subtype === 'task_started' ? e.is_backgrounded === true : prev.backgrounded,
        done: e.subtype === 'task_notification',
      },
    }
    return
  }

  if (type === 'assistant') {
    // A sub-agent never runs the user's slash command: only the main thread is checked.
    const local = e.parent_tool_use_id == null ? localCommandOutput(e) : null
    if (local !== null) {
      if (!local) return
      const entry: StreamEntry = { kind: 'command', name: '', stdout: local }
      // Replaces the text its deltas built, should the CLI ever stream it.
      const slot = partialSlot(state.entries, 'text')
      if (slot >= 0) state.entries[slot] = entry
      else state.entries.push(entry)
      return
    }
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
    const subFlag = mainThread ? {} : subagentFlags(e.parent_tool_use_id)
    if (!mainThread) noteAgentModel(state, e.parent_tool_use_id, message?.model)
    // The SDK sends a message one content block per event, all with the same
    // id: number its text blocks across those events.
    const mid = typeof message?.id === 'string' && message.id ? message.id : undefined
    const phase = typeof message?.phase === 'string' && message.phase ? { phase: message.phase } : {}
    // A sub-agent's question stays text: an answer from here would reach the wrong thread.
    const question = mainThread ? asyncQuestionOf(message?.async_question) : null
    let textBlock = mid ? priorTextBlocks(state.entries, mid) : 0
    for (const block of content) {
      if (!block || typeof block !== 'object') continue
      const b = block as Record<string, unknown>
      if (b.type === 'text' || b.type === 'thinking') {
        const entry: StreamEntry = b.type === 'text'
          ? { kind: 'text', text: String(b.text ?? ''), ...(mid ? { mid, block: textBlock++ } : {}), ...phase, ...(question ? { question } : {}), ...subFlag }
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
    if (mid && mainThread) countMainTextBlocks(state.entries, mid, textBlock)
    return
  }

  if (type === 'user') {
    applyUserEvent(state, e)
    return
  }

  if (type === 'result') {
    applyResultEvent(state, e)
    dropEchoedErrors(state)
    return
  }

  if (type === PROMPT_SUGGESTION_TYPE) applyPromptSuggestion(state.entries, e)
}

export function parseStreamLog(raw: string, opts?: LogWindowOptions): StreamState | null {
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

  return parseStreamLogWindow(lines, opts)
}

// The lines the app itself writes into a run's stderr between two sessions
// (`--- resumed session … ---`, `--- forked session … ---`, `--- session
// stopped … ---`): they mark a boundary, they are not failures.
const SESSION_MARK_RE = /^--- .+ ---$/
// Marks the user must not miss: the agent lost its earlier context (a gone
// transcript, a fork that cannot continue) or the run was stopped (account
// switch). Substrings of the texts in src-tauri commands/runs.rs and
// runs/account_switch.rs.
const CONTEXT_LOST_RE = /earlier context is not available/
const WARN_MARK_RE = new RegExp(`${CONTEXT_LOST_RE.source}|--- session stopped `)

/**
 * Whether a `_puppeteer_log` level is a developer diagnostic: kept in the run
 * log file but never a chat row (desktop live, any parsed log, Controller).
 */
export function isDebugLogLevel(level: string): boolean {
  return level === 'debug' || level === 'trace'
}

/** Whether `e` is a session mark saying the agent lost its earlier context. */
export function isContextLostMark(e: StreamEntry): boolean {
  return e.kind === 'log' && e.mark === true && CONTEXT_LOST_RE.test(e.text)
}

/**
 * The entry for one stderr line (without its `[stderr]` prefix), for the log
 * parser and the live stores alike: a session mark is a `log` (`warn` when
 * context was lost or the run stopped, else a muted `info`), anything else an
 * error.
 */
export function stderrEntry(text: string): StreamEntry {
  const line = text.trim()
  if (!SESSION_MARK_RE.test(line)) return { kind: 'error', text }
  return { kind: 'log', level: WARN_MARK_RE.test(line) ? 'warn' : 'info', text, mark: true }
}

/** Push a stderr line's entry, unless it is an error repeating a failed result of this turn (lib/streamErrorDedupe). */
export function pushStderrLine(entries: StreamEntry[], text: string): void {
  const entry = stderrEntry(text)
  if (entry.kind === 'error' && echoesTurnResult(entries, entry.text)) return
  entries.push(entry)
}

interface LogWindowOptions {
  seedModel?: string | null
  contextSelection?: Parameters<typeof createCodexContext>[0]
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
  opts?: LogWindowOptions,
): StreamState {
  const state = createStreamState()
  // Reconstruct context-window occupancy the same way the live store does:
  // the LATEST per-message `assistant` usage (newest message = true current
  // window size), marked stale on compaction, with the cumulative `result` total
  // only as a fallback for engines that never emit per-message usage. A
  // high-water max would stay pinned to an earlier spike after the window
  // shrinks. See `applyContextUsage`.
  state.codexContext = createCodexContext(opts?.contextSelection)
  const meter: ContextMeter = { contextTokens: 0, contextStale: false, sawAssistantUsage: false, cacheTtlMs: null }
  for (const line of lines) {
    const logMatch = line.match(/^\[log:([a-z]+)\]\s?([\s\S]*)$/)
    if (logMatch) {
      if (!isDebugLogLevel(logMatch[1])) state.entries.push({ kind: 'log', level: logMatch[1], text: logMatch[2] })
      continue
    }
    if (line.startsWith('[stderr]')) {
      pushStderrLine(state.entries, line.slice('[stderr]'.length).trim())
      continue
    }
    try {
      const parsed = JSON.parse(line)
      applyStreamEvent(state, parsed)
      state.codexContext = foldCodexContext(state.codexContext, parsed)
      if (!isCodexContext(state.codexContext)) applyContextUsage(meter, parsed)
    } catch {
    }
  }
  if (!isCodexContext(state.codexContext)) {
    state.contextTokens = meter.contextTokens
    state.contextStale = meter.contextStale
    state.cacheTtlMs = meter.cacheTtlMs ?? null
  }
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
