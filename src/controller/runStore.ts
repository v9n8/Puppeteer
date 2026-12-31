/**
 * Turns decrypted {@link StreamPayload}s into the `StreamEntry[]` that the
 * reused {@link StreamLog} component renders, plus the pending
 * permission request the {@link PermissionPrompt} shows.
 *
 * History vs live: the Host replays the persisted log in
 * `history` batches while live events keep coming. History is rebuilt from the
 * batched raw NDJSON lines; live events of the load the log lacks go on top,
 * once each ({@link createLiveHolds}). A reconnect re-requests history; we
 * reset the run's entries and rebuild, so nothing is duplicated.
 */
import { reactive } from 'vue'
import { i18n } from '@/i18n/core'
import {
  createCodexContext, foldCodexContext, isCodexContext, mergeCodexHistory, reconcileCodexContext,
  resolveCodexReading, type CodexContext,
} from '@/lib/codexContext'
import { codexCatalogWindow } from '@/lib/codexCatalogWindow'
import { EMPTY_CLAUDE_WINDOW, measuredAfterCompact, resolveClaudeLimit } from '@/lib/claudeContext'
import type { PickerSelection } from './sessionPicker'
import {
  applyStreamEvent,
  extractContextTokens,
  extractTurnTotalTokens,
  isCompactBoundary,
  parseStreamLog,
  pushStderrLine,
  type ImageAttachment,
  type StreamEntry,
  type StreamState,
} from '@/lib/streamEvents'
import type { RateLimitWindows } from '@/stores/liveRuns'
import {
  applyAttention,
  createSyncGate,
  dequeuePending,
  dropRun,
  enqueuePending,
  headOf,
  retainPending,
  type StuckNotices,
} from '@/lib/remoteInbox'
import { ALL_MODELS_ON, type EnabledModels } from '@/lib/enabledModels'
import { slashCommandsFromEvent, slashCommandsFromLog } from '@/lib/codexSlash'
import type { PermissionRequest } from '@/lib/permissionRequest'
import type {
  ClaudeAccountChoice,
  ClaudeAccountUsage,
  PlanBudget,
  ProjectInfo,
  RunInfo,
  SlashCommand,
  StreamPayload,
} from './protocol'
import { createPushedFileLists, fileListKey } from './projectFileLists'
import { createRunMetas, emptyRunMeta, type RunMetaView } from './runMetas'
import { createLiveHolds, dropCutReplays } from './historyLiveMerge'
import { rejectedNoticeKey } from './rejectNotice'
import type { ModelSource, ProjectDefaults } from './modelSources'

/** The bound run's per-turn usage badge (tokens + cost), from a `result` event. */
export interface UsageInfo {
  totalTokens?: number
  costUsd?: number
  costEstimated?: boolean
}

/** Live + replayed state for a single run the Controller is viewing. */
interface RunView {
  runId: string
  /** Rendered entries (history first, then live) for StreamLog. */
  entries: StreamEntry[]
  toolIndex: Map<string, number>
  /** Accumulating raw history NDJSON lines until the final batch arrives. */
  historyBuffer: string[]
  /** True once history has been received & folded in (so live can append). */
  historyDone: boolean
  status: string | null
  /** Context-window occupancy (tokens), mirrors the desktop context chip (SessionContextChip). */
  contextTokens: number
  codexContext: CodexContext
  /** Model id from `system.init`. From a reconnect until its tail is folded, and after a tail
   * with neither an init nor a reply, the Claude init model known before it — resolves the
   * context-window limit. */
  model: string | null
  /** True once a per-message `assistant` usage set contextTokens this turn. */
  sawAssistantUsage: boolean
  /** Real claude.ai subscription rate-limit windows, if reported. */
  rateLimit: RateLimitWindows | null
  /** Latest turn's usage (tokens + cost) for the usage badge. */
  usage: UsageInfo | null
  /** The run's own `/` list, from its live stream or replayed history; else the Host's baseline. */
  slashCommands?: SlashCommand[]
  /** A live event set `slashCommands` after this history stream began: newer than the replayed log. */
  slashSetLive?: boolean
  /** Its log was dropped when the user left it: the next history stream reloads it, so the
   * log, not what came live meanwhile, decides the Claude window (as for a folded log). */
  released?: boolean
  /** Left by the user: a replay still coming for it is dropped while it is off screen. */
  dropHistory?: boolean
  /** A history stream came in part (kept or dropped): the rest of it is still coming. */
  loading?: boolean
  /** Reopened while a replay cut by leaving still comes: its rest, the tail alone, is dropped. */
  dropUntilDone?: boolean
}

/** Coerce a claude.ai `resets_at` (ISO string or epoch secs/ms) to ISO. */
function toIso(v: unknown): string | null {
  if (typeof v === 'string') return v
  if (typeof v === 'number') return new Date(v > 1e12 ? v : v * 1000).toISOString()
  return null
}

/** Fold claude.ai rate-limit windows from a `system.init` / `rate_limit_event`
 * (mirror of `liveRuns.captureRateLimit`). Claude subscription only. */
function captureRateLimit(run: RunView, p: Record<string, unknown> | null): void {
  if (!p) return
  if (p.type === 'system' && p.subtype === 'init' && p.rate_limits && typeof p.rate_limits === 'object') {
    const rl = p.rate_limits as Record<string, unknown>
    const win = (k: string): RateLimitWindows['fiveHour'] | undefined => {
      const w = rl[k] as Record<string, unknown> | null | undefined
      if (!w) return undefined
      return {
        utilization: typeof w.utilization === 'number' ? w.utilization : null,
        resetsAt: toIso(w.resets_at),
      }
    }
    run.rateLimit = { fiveHour: win('five_hour'), sevenDay: win('seven_day') }
  } else if (p.type === 'rate_limit_event' && p.rate_limit_info && typeof p.rate_limit_info === 'object') {
    const info = p.rate_limit_info as Record<string, unknown>
    const win = {
      utilization: typeof info.utilization === 'number' ? info.utilization : null,
      resetsAt: toIso(info.resetsAt),
    }
    const next: RateLimitWindows = { ...(run.rateLimit ?? {}) }
    if (info.rateLimitType === 'five_hour') next.fiveHour = win
    else if (typeof info.rateLimitType === 'string' && info.rateLimitType.startsWith('seven_day'))
      next.sevenDay = win
    run.rateLimit = next
  }
}

/** Fold usage/context metrics from one stream event (mirror of the desktop
 * liveRuns pipeline). Must run AFTER `applyStreamEvent` so a `result` entry is
 * already in `run.entries`. */
function foldMetrics(run: RunView, event: unknown): void {
  const p = event && typeof event === 'object' ? (event as Record<string, unknown>) : null
  // Before this event's init moves `run.model`: what was shown until now.
  const measuredBefore = measuredAfterCompact(run.codexContext.claude, run.model)
  if (p) {
    if (p.type === 'system' && p.subtype === 'init' && typeof p.model === 'string') run.model = p.model
    const slash = slashCommandsFromEvent(p)
    if (slash) {
      run.slashCommands = slash
      run.slashSetLive = true
    }
    captureRateLimit(run, p)
  }
  run.codexContext = foldCodexContext(run.codexContext, event)
  // Claude context-window occupancy (a Codex run reports through codexContext,
  // so this stays 0): use the LATEST per-message assistant usage (the
  // newest message carries the full history as cache_read, so it is the true
  // current window size — mirrors Claude's own context indicator). Fall back to
  // the result cumulative total; reset on a compaction boundary.
  if (isCodexContext(run.codexContext)) {
    run.contextTokens = 0
    run.sawAssistantUsage = false
  } else if (isCompactBoundary(event)) {
    run.contextTokens = 0
    run.sawAssistantUsage = false
  } else {
    const ctx = extractContextTokens(event)
    if (ctx !== null) {
      run.contextTokens = ctx
      run.sawAssistantUsage = true
    } else if (!run.sawAssistantUsage) {
      const total = extractTurnTotalTokens(event)
      if (total !== null) run.contextTokens = total
    }
    // Measured by the engine after a /compact, before the next reply: ends the reset sooner.
    // Dropped without a reply (another model's init): back to the reset.
    const measured = measuredAfterCompact(run.codexContext.claude, run.model)
    if (measured) run.contextTokens = measured
    else if (measuredBefore && ctx === null) run.contextTokens = 0
  }
  // Usage badge from the just-folded `result` entry.
  const last = run.entries[run.entries.length - 1]
  if (last && last.kind === 'result') {
    run.usage = {
      totalTokens: last.total_tokens,
      costUsd: last.cost_usd,
      costEstimated: last.cost_estimated,
    }
  }
}

/** The reactive facade the UI binds to. */
export interface RunStoreState {
  /** Ordered run ids seen (newest activity last). */
  runIds: string[]
  /** Per-run views keyed by run id. */
  runs: Record<string, RunView>
  /** The run currently shown in the UI, or null (null → show the run browser). */
  activeRunId: string | null
  /** All runs the Host reports, newest activity first (the run browser). */
  runList: RunInfo[]
  /** Projects the runs belong to (groups the browser). */
  projectList: ProjectInfo[]
  /**
   * Pending permission requests keyed by run id.
   *
   * Keyed rather than a single slot because the Host forwards prompts for EVERY
   * run once multi-run is negotiated: a prompt from a run the user is not
   * watching must queue up as a badge, not overwrite the one they are looking at.
   */
  pendingByRun: Record<string, PermissionRequest>
  /** Every open prompt per run, oldest first (`pendingByRun` is each head). A
   * run may have several at once (parallel tool calls); the Inbox lists all. */
  pendingQueues: Record<string, PermissionRequest[]>
  /** request id → when this Controller first saw it (ms), for Inbox order. */
  pendingSeenAt: Record<string, number>
  /** Runs the watchdog says may be stuck (open notices per run), for the
   * Inbox. Only notices seen while connected: the Host does not replay them. */
  stuck: StuckNotices
  /** Transient advisory from the Host (e.g. "already handled"). */
  notice: string | null
  /** Slash commands the Host advertises for the bound run (composer palette). */
  slashCommands: SlashCommand[]
  /** Project file paths for the active run (`@`-mention autocomplete): its
   * project's cached list (RT-22), the same array until that list changes. */
  projectFiles: string[]
  /** The bound run's live selection, mirrored from the Host (engine/model/mode). */
  runMeta: RunMetaView
  /** The Host's verified catalog: eligible models per source, projects' saved
   * overrides, the app's default engine (empty / '' from an older Host). */
  /** null: an older Host that sends no catalog (nothing is checked then). */
  modelSources: ModelSource[] | null
  projectDefaults: Record<string, ProjectDefaults>
  defaultEngine: string
  /** Managed Claude accounts the run may be switched to (run-settings menu). */
  claudeAccountChoices: ClaudeAccountChoice[]
  /** The same for Codex. */
  codexAccountChoices: ClaudeAccountChoice[]
  /** Models that are on per engine (Settings › Model on the Host); all on by default. */
  enabledModels: EnabledModels
  /** Per project id, the project's own list (Project › Model, V3-64); a project left
   * out follows `enabledModels`. Empty from an older Host. */
  projectEnabledModels: Record<string, EnabledModels>
  /** The Host's default permission mode (UR-40); '' from an older Host, which
   * does not send it. A project's own one, per project id, wins. */
  defaultPermissionMode: string
  projectPermissionModes: Record<string, string>
  /** Subscription plan-usage badges, mirrored from the desktop `BudgetBadge`. */
  claudeBudget: PlanBudget | null
  codexBudget: PlanBudget | null
  /** Label of the Claude account the focused run is using (null = global/legacy). */
  claudeAccount: string | null
  /** Every managed Claude account with its own usage — desktop badge parity.
   * Empty from an older Host, or when no accounts are configured. */
  claudeAccounts: ClaudeAccountUsage[]
}

/**
 * A tiny reactive store. Not Pinia (the controller app is deliberately minimal
 * and standalone) — a `reactive` object is enough and keeps the bundle small.
 */
export function createRunStore() {
  const state = reactive<RunStoreState>({
    runIds: [],
    runs: {},
    activeRunId: null,
    runList: [],
    projectList: [],
    pendingByRun: {},
    pendingQueues: {},
    pendingSeenAt: {},
    stuck: {},
    notice: null,
    slashCommands: [],
    projectFiles: [],
    runMeta: emptyRunMeta(),
    modelSources: null,
    projectDefaults: {},
    defaultEngine: '',
    claudeAccountChoices: [],
    codexAccountChoices: [],
    enabledModels: { ...ALL_MODELS_ON },
    projectEnabledModels: {},
    defaultPermissionMode: '',
    projectPermissionModes: {},
    claudeBudget: null,
    codexBudget: null,
    claudeAccount: null,
    claudeAccounts: [],
  })

  // Request ids re-sent since `beginPendingSync` (null when not syncing); the
  // gate makes sure only that sync's own ack may prune the queues.
  let resent: Set<string> | null = null
  const syncGate = createSyncGate()

  // `@`-mention lists per project path (RT-22); `state.projectFiles` shows the
  // active run's one.
  const fileLists = createPushedFileLists()
  const metas = createRunMetas()
  const holds = createLiveHolds()
  const NO_FILES: string[] = []

  function filesKey(runId: string): string {
    return fileListKey(runId, state.runList, state.projectList)
  }

  /** Show the active run's cached list (none yet = empty, not another project's). */
  function syncProjectFiles(): void {
    const id = state.activeRunId
    if (!id) return
    const next = fileLists.get(filesKey(id)) ?? fileLists.get(`run:${id}`) ?? NO_FILES
    if (state.projectFiles !== next) state.projectFiles = next
  }

  /** Replace the prompt queues and re-derive the per-run heads. */
  function setQueues(next: Record<string, PermissionRequest[]>): void {
    state.pendingQueues = next
    state.pendingByRun = headOf(next)
    const live = new Set(Object.values(next).flat().map((p) => p.request_id))
    for (const id of Object.keys(state.pendingSeenAt)) {
      if (!live.has(id)) delete state.pendingSeenAt[id]
    }
  }

  function ensureRun(runId: string): RunView {
    let run = state.runs[runId]
    if (!run) {
      run = {
        runId,
        entries: [],
        toolIndex: new Map(),
        historyBuffer: [],
        historyDone: false,
        status: null,
        contextTokens: 0,
        codexContext: createCodexContext(),
        model: null,
        sawAssistantUsage: false,
        rateLimit: null,
        usage: null,
      }
      state.runs[runId] = run
      state.runIds.push(runId)
    }
    // NOTE: we do NOT auto-select the active run here. The user browses the run
    // list and explicitly opens a run — a live event from any run must not hijack
    // whatever the user is currently viewing.
    return run
  }

  /** Fold a decrypted payload into the store. */
  function apply(payload: StreamPayload): void {
    switch (payload.kind) {
      case 'history':
        applyHistory(payload.run_id, payload.lines, payload.done)
        break
      case 'stream':
        ensureRun(payload.run_id).status = 'running'
        applyLiveEvent(payload.run_id, payload.event)
        break
      case 'output':
        ensureRun(payload.run_id).status = 'running'
        applyOutput(payload.run_id, payload.line, payload.is_stderr === true)
        break
      case 'output_batch':
        // A batch is exactly the `output` frames it replaces — apply in order.
        ensureRun(payload.run_id).status = 'running'
        for (const l of payload.lines) {
          applyOutput(payload.run_id, l.line, l.is_stderr === true)
        }
        break
      case 'permission_request':
        if (!(payload.request_id in state.pendingSeenAt)) {
          state.pendingSeenAt[payload.request_id] = Date.now()
        }
        setQueues(
          enqueuePending(state.pendingQueues, {
            run_id: payload.run_id,
            request_id: payload.request_id,
            tool_name: payload.tool,
            tool_input: payload.input,
            cwd: payload.cwd ?? null,
            once_only: payload.once_only === true,
          }),
        )
        resent?.add(payload.request_id)
        ensureRun(payload.run_id).status = 'running'
        // Deliberately NOT stealing focus: with multi-run the Host forwards
        // prompts from every run, and yanking the user out of what they are
        // reading (or typing into) would be worse than a badge they can tap.
        break
      case 'done':
        ensureRun(payload.run_id).status = payload.status
        // An ended run is not stuck, whatever notice it left open.
        state.stuck = dropRun(state.stuck, payload.run_id)
        // Reflect the new status in the browse list too, if present.
        {
          const info = state.runList.find((r) => r.id === payload.run_id)
          if (info) {
            info.status = payload.status
            info.end_reason = payload.end_reason ?? null
            // Stamp it so the Inbox's "since last visit" sees it finish now.
            info.updated_at = new Date().toISOString()
          }
          // A finished run asks nothing any more.
          if (state.pendingQueues[payload.run_id]) {
            setQueues(dropRun(state.pendingQueues, payload.run_id))
          }
        }
        break
      case 'attention':
        state.stuck = applyAttention(state.stuck, payload)
        break
      case 'slash_command_list':
        state.slashCommands = payload.commands
        break
      case 'engine_model_options':
        state.claudeAccountChoices = payload.claude_accounts ?? []
        state.codexAccountChoices = payload.codex_accounts ?? []
        state.modelSources = payload.model_sources ?? null
        state.projectDefaults = payload.project_defaults ?? {}
        state.defaultEngine = payload.default_engine ?? ''
        state.enabledModels = payload.enabled_models ?? { ...ALL_MODELS_ON }
        state.projectEnabledModels = payload.project_enabled_models ?? {}
        state.defaultPermissionMode = payload.default_permission_mode ?? ''
        state.projectPermissionModes = payload.project_permission_modes ?? {}
        break
      case 'project_file_list':
        if (fileLists.put(filesKey(payload.run_id), payload.files)) syncProjectFiles()
        break
      case 'run_meta': {
        // Mirror the Host's live selection of that run (runMetas.ts).
        const merged = metas.put(payload)
        updateContextSelection(ensureRun(payload.run_id), merged)
        if (payload.run_id === state.activeRunId) state.runMeta = { ...merged }
        break
      }
      case 'plan_usage':
        // Mirror the desktop BudgetBadge (Claude + Codex). A provider may be null
        // or `source==='disabled'` when no plan snapshot exists yet.
        state.claudeBudget = payload.claude ?? null
        state.codexBudget = payload.codex ?? null
        state.claudeAccount = payload.claude_account ?? null
        state.claudeAccounts = payload.claude_accounts ?? []
        break
      case 'run_list':
        state.runList = payload.runs
        for (const info of payload.runs) {
          const run = ensureRun(info.id)
          run.status = info.status
          updateContextSelection(run, metas.of(info.id), info)
        }
        syncProjectFiles()
        break
      case 'project_list':
        state.projectList = payload.projects
        syncProjectFiles()
        break
      case 'session_token':
      case 'auth_result':
        // Transport-level auth signals — handled in `connection.ts`; ignore here.
        break
      case 'notice': {
        const own = rejectedNoticeKey(payload.text)
        state.notice = own ? i18n.global.t(own) : payload.text
        // A "notice" often means a permission was resolved elsewhere; clear the
        // stale prompt so the Controller isn't stuck on a handled request.
        if (/already handled/i.test(payload.text)) {
          if (payload.run_id) {
            setQueues(dropRun(state.pendingQueues, payload.run_id))
          } else setQueues({})
        }
        break
      }
      case 'permission_resolved':
        // Accepted means the Host delivered the decision. "already_handled"
        // also resolves this exact stale prompt. A delivery failure stays
        // visible so the user can retry.
        if (payload.accepted || payload.reason === 'already_handled') {
          setQueues(dequeuePending(state.pendingQueues, payload.run_id, payload.request_id))
        }
        if (!payload.accepted && payload.reason === 'delivery_failed') {
          state.notice = i18n.global.t('controller.inbox.deliveryFailed')
        }
        // This device answered, but the desktop (or a standing choice) was first.
        if (!payload.accepted && payload.reason === 'already_handled') {
          state.notice = i18n.global.t('controller.inbox.alreadyHandled')
        }
        if (!payload.accepted && payload.reason === 'remember_not_allowed') {
          state.notice = i18n.global.t('controller.inbox.onceOnly')
        }
        if (payload.accepted && payload.remembered === false) {
          state.notice = i18n.global.t('controller.inbox.notRemembered')
        }
        break
      case 'command_ack':
        // Transport correlation is consumed by connection.ts.
        break
    }
  }

  function updateContextSelection(
    run: RunView, meta: RunMetaView, row = state.runList.find(info => info.id === run.runId),
  ): void {
    const engine = row && row.status !== 'fetched' ? row.engine : meta.engine || row?.engine
    const accountChoice = meta.codexAccountId || (row && state.projectDefaults[row.project_id]?.codex_account_id)
      || state.codexAccountChoices.find(account => account.is_default)?.id
    run.codexContext = reconcileCodexContext(run.codexContext, {
      engine, model: meta.model || undefined, accountId: meta.codexAccountId || undefined, accountChoice,
    })
  }

  function codexReadingFor(runId: string, selection: PickerSelection | null, engine: string, accountId: string) {
    const run = state.runs[runId]
    if (!run) return null
    const stateForRun = reconcileCodexContext(run.codexContext, {
      engine: run.status === 'fetched' ? engine || run.codexContext.selection.engine : run.codexContext.selection.engine
        || (isCodexContext(run.codexContext) ? 'codex' : engine),
      model: selection?.model || run.codexContext.selection.model,
    })
    if (!isCodexContext(stateForRun)) return null
    const account = stateForRun.accountId === undefined ? selection?.accountId ?? accountId : stateForRun.accountId
    const model = stateForRun.model ?? selection?.model ?? stateForRun.selection.model
    return resolveCodexReading(stateForRun, { catalog: codexCatalogWindow(state.modelSources, account, model) })
  }

  /** The phone applies no override: the window the engine reported, else the model-name estimate. */
  function claudeLimitFor(runId: string, contextModel: string | null) {
    const run = state.runs[runId]
    return run ? resolveClaudeLimit(run.codexContext.claude, { model: contextModel, reported: run.model }) : null
  }

  function applyHistory(runId: string, lines: string[], done: boolean): void {
    const run = ensureRun(runId)
    run.loading = !done
    // The Host ends a replay before it reads the `close_run` that follows: what comes after
    // the user left would rebuild the log just freed. Opening the run replays it anyway.
    if (run.dropUntilDone || (run.dropHistory && runId !== state.activeRunId)) {
      if (!done) return
      holds.settle(runId, [])
      run.dropUntilDone = false
      // The reopen's replay comes next: keep the live events it may lack from now.
      if (runId === state.activeRunId) holds.open(runId)
      return
    }
    const reset = run.historyDone || !!run.released
    // A fresh history stream (first batch after a (re)connect) resets the run so
    // a reconnect rebuilds cleanly without duplicating entries.
    if (reset) {
      run.released = false
      run.entries = []
      run.toolIndex = new Map()
      run.historyBuffer = []
      run.historyDone = false
      // The phone saw nothing while the run was closed: the log decides the Claude window.
      // Until it is folded, the window's model is the init model the phone knew; none after
      // a Codex phase, an engine switch or a fork, which leave no Claude window (a Codex init's
      // model is not it). A reply's model is not kept: a newer live reply must replace it.
      const before = run.codexContext.claude
      run.model = before === EMPTY_CLAUDE_WINDOW ? null : before.model ?? run.model
      run.codexContext = { ...run.codexContext, claude: EMPTY_CLAUDE_WINDOW }
    }
    // First batch of any history stream: a list set live before it is older than the log.
    // A view that only saw live frames (phone-started or link run) never took the reset.
    if (run.historyBuffer.length === 0) {
      run.slashSetLive = false
      holds.open(runId, reset)
    }
    run.historyBuffer.push(...lines)
    if (!done) return
    const buffered = run.historyBuffer
    const parsed: StreamState | null = parseStreamLog(buffered.join('\n'), {
      contextSelection: run.codexContext.selection,
    })
    if (parsed) {
      run.entries = parsed.entries
      run.toolIndex = parsed.toolIndex
      run.codexContext = mergeCodexHistory(parsed.codexContext, run.codexContext)
      // Claude context occupancy + model come folded from the parser.
      run.contextTokens = parsed.contextTokens
      // A Claude init seen live during the load is newer than the tail's own. A reply
      // stays in the window state, where a newer live reply replaces it; the stored model
      // would outrank that reply. Neither: the model the phone knew (set at the reset).
      const claude = run.codexContext.claude
      run.model = claude.model ?? parsed.model ?? (claude.reply ? null : run.model)
      run.sawAssistantUsage = parsed.contextTokens > 0
      // The log's post-compact measurement, unless the live state moved to another model.
      const measured = measuredAfterCompact(claude, run.model)
      if (measured) run.contextTokens = measured
      // Usage badge = the last result entry in history.
      const lastResult = [...parsed.entries].reverse().find((e) => e.kind === 'result')
      if (lastResult && lastResult.kind === 'result') {
        run.usage = {
          totalTokens: lastResult.total_tokens,
          costUsd: lastResult.cost_usd,
          costEstimated: lastResult.cost_estimated,
        }
      }
      // Rate-limit windows aren't captured by parseStreamLog — scan raw lines.
      for (const line of buffered) {
        const t = line.trim()
        if (!t.startsWith('{')) continue
        try {
          captureRateLimit(run, JSON.parse(t) as Record<string, unknown>)
        } catch {
          // ignore malformed history line
        }
      }
    }
    // The run's own `/` list from its log; one set live during the load is newer.
    if (!run.slashSetLive) run.slashCommands = slashCommandsFromLog(buffered) ?? run.slashCommands
    // Live events of this load the log lacks go on top, as they arrived. A log that did not
    // parse shows nothing, so none is in it: they are in the entries already, unless the
    // first batch cleared those; then the held events are all there is.
    const held = holds.settle(runId, parsed ? buffered : [])
    if (!parsed && held.reset) {
      run.entries = []
      run.toolIndex = new Map()
    }
    if (parsed || held.reset) {
      for (const e of held.fresh) {
        applyStreamEvent(run, e)
        foldMetrics(run, e)
      }
    }
    run.historyBuffer = []
    run.historyDone = true
  }

  function applyLiveEvent(runId: string, event: unknown): void {
    const run = ensureRun(runId)
    if (holds.isEcho(runId, event)) return
    holds.keep(runId, event)
    applyStreamEvent(run, event)
    foldMetrics(run, event)
    // Do not steal focus: live events fold into their run's view silently; the
    // user stays on whatever they opened.
  }

  function applyOutput(runId: string, line: string, isStderr: boolean): void {
    const run = ensureRun(runId)
    // A raw output line may itself be a JSON SDK event (NDJSON) — fold it in as
    // a stream event when so; otherwise show it as a console log/error entry.
    const trimmed = line.trim()
    if (trimmed.startsWith('{')) {
      try {
        applyStreamEvent(run, JSON.parse(trimmed))
        return
      } catch {
        // not JSON — fall through to a plain line
      }
    }
    if (isStderr) pushStderrLine(run.entries, line)
    else run.entries.push({ kind: 'log', level: 'info', text: line })
  }

  /** Open a run (from the browse list or the seen set). Creates its view if the
   * run has not streamed anything yet, so history can be requested into it. */
  function setActiveRun(runId: string): void {
    if (state.activeRunId !== runId) releaseRun(state.activeRunId)
    const run = ensureRun(runId)
    if (run.dropHistory && run.loading) run.dropUntilDone = true
    run.dropHistory = false
    if (state.activeRunId !== runId) state.runMeta = metas.of(runId)
    state.activeRunId = runId
    syncProjectFiles()
  }

  /** A request that replays the run's log went out: keep its live events from now. */
  function beginHistory(runId: string): void {
    ensureRun(runId)
    holds.open(runId)
  }

  /** Leaving a run drops its parsed log (a replay is up to 2 MB); opening it again replays it.
   * Its status, prompts and Codex context stay. */
  function releaseRun(runId: string | null): void {
    const run = runId ? state.runs[runId] : undefined
    if (!run) return
    run.released = run.historyDone || run.released
    run.dropHistory = true
    run.entries = []
    run.toolIndex = new Map()
    run.historyBuffer = []
    run.historyDone = false
  }

  /** A new session: replays cut under the last one never go on, so nothing is left to drop. */
  function dropCutHistory(): void {
    dropCutReplays(state.runs, holds)
    for (const run of Object.values(state.runs)) run.dropHistory = run.loading = run.dropUntilDone = false
  }

  /** Return to the run browser (home). */
  function clearActiveRun(): void {
    releaseRun(state.activeRunId)
    state.activeRunId = null
    state.runMeta = emptyRunMeta()
  }

  /** Optimistically echo the user's own turn into the timeline. The live SDK
   * stream does NOT replay our prompt, so — like the desktop `live.pushUser` —
   * the controller must render it itself. A later history rebuild resets and
   * replaces the entries (from the transcript), so this never duplicates. */
  function pushUser(runId: string, text: string, images?: ImageAttachment[]): void {
    const run = ensureRun(runId)
    const t = text.trim()
    if (!t && !(images && images.length)) return
    run.entries.push({ kind: 'user', text: t, ...(images && images.length ? { images } : {}) })
    run.status = 'running'
  }

  function clearPending(runId: string): void {
    setQueues(dropRun(state.pendingQueues, runId))
  }

  /** A `list_pending` was just sent: collect the prompts the Host re-sends. */
  /** Start a `list_pending` sync and return its token, or null while one is
   * already in flight (that one's ack covers this request too; a lost ack is
   * failed by the connection's timeout / link-down, which frees the slot). */
  function beginPendingSync(): number | null {
    const token = syncGate.begin()
    if (token !== null) resent = new Set()
    return token
  }

  /** Its ack arrived (after every re-sent prompt): drop prompts the Host no
   * longer has — they were answered elsewhere while this device was away. A
   * stale token (a sync abandoned by a reset) is ignored. Kept prompts keep
   * their `pendingSeenAt`; only dropped ones lose it. */
  function endPendingSync(token: number, accepted: boolean): void {
    if (!syncGate.end(token)) return
    if (accepted && resent) setQueues(retainPending(state.pendingQueues, resent))
    resent = null
  }

  /** The prompt awaiting an answer for `runId`, if any. */
  function pendingFor(runId: string | null): PermissionRequest | null {
    return runId ? (state.pendingByRun[runId] ?? null) : null
  }

  /** Run ids waiting on an answer other than `exceptRunId` — the browser badge. */
  function pendingElsewhere(exceptRunId: string | null): string[] {
    return Object.keys(state.pendingByRun).filter((id) => id !== exceptRunId)
  }

  function clearNotice(): void {
    state.notice = null
  }

  /** Drop everything (used when the connection is torn down / re-paired). */
  function reset(): void {
    state.runIds = []
    state.runs = {}
    state.activeRunId = null
    state.runList = []
    state.projectList = []
    state.pendingByRun = {}
    state.pendingQueues = {}
    state.pendingSeenAt = {}
    state.stuck = {}
    resent = null
    syncGate.reset()
    state.notice = null
    state.slashCommands = []
    fileLists.clear()
    state.projectFiles = []
    metas.clear()
    holds.clear()
    state.runMeta = emptyRunMeta()
    state.modelSources = null
    state.projectDefaults = {}
    state.defaultEngine = ''
    state.claudeAccountChoices = []
    state.codexAccountChoices = []
    state.enabledModels = { ...ALL_MODELS_ON }
    state.projectEnabledModels = {}
    state.defaultPermissionMode = ''
    state.projectPermissionModes = {}
    state.claudeAccounts = []
  }

  return {
    state,
    apply,
    pushUser,
    setActiveRun,
    beginHistory,
    dropCutHistory,
    clearActiveRun,
    clearPending,
    beginPendingSync,
    endPendingSync,
    pendingFor,
    pendingElsewhere,
    clearNotice,
    reset,
    codexReadingFor,
    claudeLimitFor,
  }
}
