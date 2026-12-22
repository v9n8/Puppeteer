import { defineStore } from 'pinia'
import { invoke } from '@/lib/tauri'
import { ref, reactive, computed } from 'vue'
import type { ImageAttachment } from '@/lib/streamEvents'
import type { BookmarkSide, RunBookmark } from '@/lib/bookmarks'
import type { QuoteInput, RunQuote } from '@/lib/quote'
import type { PermissionRequest } from '@/components/PermissionPrompt.vue'
import { i18n } from '@/i18n'
import { modelBlockedError } from '@/lib/enabledModels'
import { backendErrorMessage } from '@/lib/backendError'
import { applyRunTitle } from '@/lib/runTitle'
import { parseSteerAck, type SteerAck } from '@/lib/steerReturn'
import { applyArchived, type ArchiveOutcome } from '@/lib/runArchive'
import { compareRuns, mergeKeepingOrder as mergeRunsKeepingOrder, touchRunOrder } from '@/lib/runOrder'
import { useUnreadRunsStore } from './unreadRuns'
import { useSnoozedRunsStore } from './snoozedRuns'

export { runActivityAt } from '@/lib/runOrder'

/**
 * Fingerprint of the file(s) backing a run's log, from `get_run_log_revision`.
 *
 * `transcript_*` matters for mirrored Claude/Codex sessions: those can be
 * continued outside Puppeteer (the CLI, the IDE extension), and the conventional
 * `<id>.log` in the run's log folder would NOT change when that happens. Watching only the
 * target file's own size/mtime would silently serve a stale log.
 */
export interface RunLogRevision {
  source: 'conventional' | 'transcript' | 'output' | null
  path: string | null
  size: number
  /** Nanoseconds. Second resolution is too coarse for a streaming run. */
  mtime_ns: number
  transcript_size: number | null
  transcript_mtime_ns: number | null
}

export interface RunLogPage {
  /** Complete records, oldest first — never a partial line. */
  records: string[]
  /** Byte offset the first record starts at; pass back as `before` to go older. */
  cursor: number
  has_more: boolean
  /** The `system` init record, present when the window doesn't reach the file top. */
  preamble: string | null
  revision: RunLogRevision
}

/** One record of a run's log whose text matches a `searchRunLog` query. */
export interface RunLogHit {
  /** Byte offset the record starts at — a `getRunLogForward` cursor. */
  offset: number
  snippet: string
}

export interface RunLogSearch {
  hits: RunLogHit[]
  /** More records matched than were returned. */
  truncated: boolean
}

/** True when two fingerprints describe the same bytes, so a re-read is pointless. */
export function sameRunLogRevision(
  a: RunLogRevision | null,
  b: RunLogRevision | null,
): boolean {
  if (!a || !b) return false
  return (
    a.source === b.source &&
    a.path === b.path &&
    a.size === b.size &&
    a.mtime_ns === b.mtime_ns &&
    a.transcript_size === b.transcript_size &&
    a.transcript_mtime_ns === b.transcript_mtime_ns
  )
}

/** What `rewind_run` would do, from `preview_rewind`: files are never touched. */
export interface RewindPreview {
  turn: number
  /** The conversation can go back (else the rewind is refused, and why). */
  conversation: boolean
  conversation_reason: 'engine' | 'session_changed' | 'not_in_log' | null
  fingerprint: string
}

export interface RewindOutcome {
  /** Always true: a rewind the conversation cannot follow is refused. */
  conversation: boolean
}

export interface RunRecord {
  id: string
  project_id: string
  repo_id: string | null
  run_type: string
  ref_number: number | null
  status: 'fetched' | 'running' | 'done' | 'failed' | 'cancelled'
  engine: string
  /**
   * Model the run executes with, resolved at start/resume (per-run override else
   * the engine default). Null until the run has started, or when the engine used
   * its own default. Lets the History list and composer show the applied model.
   */
  model: string | null
  input_path: string | null
  output_path: string | null
  session_id: string | null
  claude_account_id: string | null
  /**
   * The Codex account the run ran with or was switched to; null = the shared
   * `~/.codex` login (before its first start: follow the project / default).
   */
  codex_account_id: string | null
  started_at: string | null
  finished_at: string | null
  created_at: string
  /**
   * Last time the session was worked on — start/resume, a follow-up turn, a
   * finished turn, or a transcript touched by the CLI outside Puppeteer. `list_runs`
   * always fills it (COALESCE on the backend); the single-run endpoints may
   * return null, so read it through `runActivityAt`.
   */
  last_activity_at: string | null
  title: string | null
  pinned: boolean
  /**
   * Protected sessions are skipped by "Clear all" so an important session
   * survives a bulk cleanup. Independent of `pinned` (which only sorts to top).
   */
  protected: boolean
  /**
   * Orchestration role: 'conductor' for a session that drives worker sessions,
   * null/undefined for an ordinary session or an issue/PR run. Only `list_runs`
   * fills it; single-run endpoints return null. Lets the History list flag a
   * conductor without a per-row lookup.
   */
  role?: string | null
  /**
   * Id of the conductor run that spawned this session, when it is a worker.
   * null/undefined for standalone sessions, conductors, and issue/PR runs. Lets
   * the History list nest workers under their conductor.
   */
  conductor_run_id?: string | null
  /**
   * Response style the run last ran with (a built-in key or a style id), which a
   * resume keeps. Only `list_runs` fills it.
   */
  style?: string | null
  /**
   * Reasoning effort the run last ran with, which a resume keeps (UX-19). Only
   * `list_runs` fills it; null = the engine's default, or an older run.
   */
  effort?: string | null
  /**
   * The session this one was forked from (UX-28); null when it was not, or that
   * session was deleted since. `list_runs` and `fork_run` fill it.
   */
  forked_from_run_id?: string | null
  /**
   * Why the run ended when the user did not end it (HD-04 / HD-07):
   * 'app_closed' when the app exited mid-run, 'quota' when it was stopped at
   * the quota limit; null otherwise, and again once it runs a turn. Only
   * `list_runs` fills it; History labels the status with it.
   */
  end_reason?: string | null
  /**
   * The session's flag (V3-18): a `SessionFlag` id; null = "No flag". Only
   * `list_runs` fills it; a new, rerun or forked session has none.
   */
  flag_id?: string | null
  /** The worker's own git worktree (`runs.worktree_path`, V3-23); null / absent =
   *  it ran in the Project directory. `list_runs` fills it. */
  worktree_path?: string | null
  /** The compare group this session was started in (`runs.compare_group_id`, TU-04);
   *  null / absent = not a comparison. `list_runs` fills it. */
  compare_group_id?: string | null
  /** When the session was archived (`runs.archived_at`, CA-08); null / absent = not archived.
   * History and the Board leave an archived session out (lib/runArchive). */
  archived_at?: string | null
  /** When the run's turn ended unread (`runs.unread_at`, UX-106); null = read. Only `list_runs`
   * fills it, and stores/unreadRuns keeps the live copy: read that, not this. */
  unread_at?: string | null
  /** When a snoozed session comes back (`runs.snoozed_until`, TU-11); null = not snoozed. Only
   * `list_runs` fills it, and stores/snoozedRuns keeps the live copy: read that, not this. */
  snoozed_until?: string | null
  /** Synced in from outside the app (`runs.mirrored`, UX-174): the Claude / Codex CLI or app.
   * Marks origin, so it stays after the session is continued here. Only `list_runs` fills it. */
  mirrored?: boolean
}

export interface ProjectEntry {
  path: string
  is_dir: boolean
}

export interface FileContent {
  path: string
  content: string
  truncated: boolean
  /** Encoding used / detected (WHATWG names), whole file size in bytes. */
  encoding?: string
  bom?: boolean
  detected?: string
  size?: number
}

export interface DirEntry {
  name: string
  path: string
  is_dir: boolean
  /** Covered by .gitignore — still listed, shown dimmed in the tree. */
  ignored: boolean
}

export interface HandoffResult {
  run: RunRecord
  context_path: string
  /** First lines of the context file that hold the handoff summary; null without one (AC-19). */
  summary_lines: number | null
}

/** `fork_run`: the new session, and whether the engine conversation goes with it. */
export interface ForkOutcome {
  run: RunRecord
  conversation: boolean
}

/** A backend error that comes coded (`lib/backendError`) in the UI language; other errors pass as is. */
function localizedError(e: unknown): unknown {
  return backendErrorMessage(e, i18n.global.t) ?? e
}

/** A start refused because its model is off in Settings › Model (or Project › Model) comes back
 * coded (`model_policy`); show it in the UI language. Other errors as {@link localizedError}. */
function localizedStartError(e: unknown): unknown {
  const blocked = modelBlockedError(e)
  if (!blocked) return localizedError(e)
  // Off in the project's own list (V3-64): the message names the project.
  const key = blocked.project === undefined ? blocked.code : `${blocked.code}Project`
  return i18n.global.t(`run.errors.${key}`, { model: blocked.model, project: blocked.project })
}

export const useRunsStore = defineStore('runs', () => {
  const runs = ref<RunRecord[]>([])
  const loading = ref(false)
  // The project whose runs currently occupy the shared `runs` array. This is a
  // single global list (one project at a time), so with the multi-project tabs
  // feature a background project's run finishing must NOT refetch over the
  // foreground project's list — callers gate on this id to avoid clobbering the
  // view of whatever project is on screen.
  const loadedProjectId = ref<string | null>(null)

  // Metadata for every run we've loaded this session, keyed by run id and kept
  // across project switches. The `runs` array only ever holds ONE project's
  // runs (it gets replaced on every tab switch), so app-wide surfaces like the
  // active-runs dock can't rely on it to label a background project's run. They
  // read titles from this accumulated cache instead.
  const runMeta = reactive(new Map<string, RunRecord>())

  function rememberRuns(list: RunRecord[]) {
    for (const r of list) runMeta.set(r.id, r)
  }

  /**
   * Fold a fresh `list_runs` result into the on-screen list WITHOUT reordering
   * rows the user can already see: background refetches (a run finishing, the
   * transcript watcher, a worker spawn) only update each row's data in place,
   * so the History list doesn't jump around while sessions are running. Rows
   * new to the list are slotted in at their sorted position. The order is only
   * re-sorted by user actions (`touchRun`, pin toggle, `sortRuns`) or a fresh
   * load of the project.
   */
  function mergeKeepingOrder(list: RunRecord[]): RunRecord[] {
    return mergeRunsKeepingOrder(runs.value, list)
  }

  /**
   * `keepOrder` (default): when this project's list is already loaded, keep the
   * current row order (see `mergeKeepingOrder`). Pass false to take the
   * backend's freshly sorted order, e.g. when the History view (re)opens.
   */
  let fetchTicket = 0
  const revisions = new Map<string, number>()
  function nextRevision(project: string) {
    const revision = (revisions.get(project) ?? 0) + 1
    revisions.set(project, revision)
    return revision
  }
  async function fetchRuns(project_id: string, opts: { keepOrder?: boolean } = {}) {
    const keepOrder = (opts.keepOrder ?? true) && loadedProjectId.value === project_id
    const mine = ++fetchTicket
    const revision = nextRevision(project_id)
    // A same-project refresh keeps the rows on screen, so skip the "Loading…"
    // swap that would blank the list on every background refetch.
    if (!keepOrder) loading.value = true
    try {
      const list = await invoke<RunRecord[]>('list_runs', { projectId: project_id })
      if (mine !== fetchTicket || (revision !== revisions.get(project_id) && loadedProjectId.value === project_id)) return
      useUnreadRunsStore().syncFromList(list)
      useSnoozedRunsStore().syncFromList(list)
      runs.value = keepOrder && loadedProjectId.value === project_id ? mergeKeepingOrder(list) : list
      loadedProjectId.value = project_id
      rememberRuns(runs.value)
    } catch (e) {
      // Switching project and the load fails: the old project's rows must not stay
      // on screen as if they were this one's. A failure of an older call (a newer
      // one already started) leaves the list alone. The caller still gets the error.
      if (mine === fetchTicket && loadedProjectId.value !== project_id) {
        runs.value = []
        loadedProjectId.value = null
      }
      throw e
    } finally {
      if (mine === fetchTicket) loading.value = false
    }
  }

  /**
   * True when the frozen on-screen order no longer matches the activity order
   * (e.g. a session was continued from the CLI or Remote Control). Only
   * top-level rows count — workers render nested under their conductor.
   */
  const orderStale = computed(() => {
    const top = runs.value.filter(r => !r.conductor_run_id)
    return top.some((r, i) => i > 0 && compareRuns(top[i - 1], r) > 0)
  })

  /** After a failed start: the host settles the row (`failed`, or a never-started
   * draft back to `fetched`) just after the error, so re-read until it left
   * `running`, for at most about a second. */
  async function refreshUntilSettled(project_id: string, run_id: string) {
    for (let i = 0; i < 10; i++) {
      await refreshMeta(project_id)
      if (runs.value.find((r) => r.id === run_id)?.status !== 'running') return
      await new Promise((resolve) => setTimeout(resolve, 100))
    }
  }

  /**
   * Refresh `runMeta` for a project. `list_runs` is the only endpoint that fills
   * `role` and `conductor_run_id`, so app-wide surfaces (the active-runs dock)
   * need this to learn a freshly-spawned worker's conductor before they can group
   * it. For a BACKGROUND project this must not clobber whatever project the user
   * is currently viewing, so it only folds the result into `runMeta`.
   *
   * When the project IS the one on screen, it also replaces the foreground `runs`
   * array in place — but WITHOUT toggling `loading`, so RunView's History tree
   * (and a conductor's expand chevron) picks up freshly-spawned workers at once
   * instead of only after a later `fetchRuns`. A full `fetchRuns` can't be used
   * here: its `loading` flash blanks the whole session list to "Loading…" on
   * every spawn, which flickers badly when a conductor spawns a batch of workers.
   */
  async function refreshMeta(project_id: string) {
    const revision = nextRevision(project_id)
    const list = await invoke<RunRecord[]>('list_runs', { projectId: project_id })
    if (revision !== revisions.get(project_id)) return
    useUnreadRunsStore().syncFromList(list)
    useSnoozedRunsStore().syncFromList(list)
    rememberRuns(list)
    if (project_id === loadedProjectId.value) runs.value = mergeKeepingOrder(list)
  }

  async function fetchIssue(project_id: string, repo_id: string, issue_number: number): Promise<RunRecord> {
    return invoke<RunRecord>('fetch_issue', { projectId: project_id, repoId: repo_id, issueNumber: issue_number }).catch(
      (e) => {
        throw localizedError(e)
      },
    )
  }

  async function fetchPr(
    project_id: string,
    repo_id: string,
    pr_number: number,
    linked_issue?: number,
    allow_missing_issue?: boolean,
    title?: string,
    github_account_id?: string,
    /** `'guide'` = a reading guide (lib/prInboxGuide); none = a review. */
    purpose?: string,
  ): Promise<RunRecord> {
    return invoke<RunRecord>('fetch_pr', {
      projectId: project_id,
      repoId: repo_id,
      prNumber: pr_number,
      linkedIssue: linked_issue ?? null,
      allowMissingIssue: allow_missing_issue ?? false,
      title: title ?? null,
      githubAccountId: github_account_id ?? null,
      purpose: purpose ?? null,
    }).catch((e) => {
      throw localizedError(e)
    })
  }

  async function startRun(
    run_id: string,
    engine_override?: string,
    permission_mode_override?: string,
    prompt_override?: string,
    model_override?: string,
    images?: ImageAttachment[],
    override_budget?: boolean,
    effort_override?: string,
    style_override?: string,
    expected_account_id?: string,
  ): Promise<void> {
    await invoke('start_run', {
      payload: {
        run_id,
        engine_override: engine_override ?? null,
        expected_account_id: expected_account_id ?? null,
        permission_mode_override: permission_mode_override ?? null,
        prompt_override: prompt_override ?? null,
        model_override: model_override ?? null,
        effort_override: effort_override ?? null,
        style_override: style_override ?? null,
        images: images ?? [],
        override_budget: override_budget ?? false,
      },
    }).catch((e) => {
      throw localizedStartError(e)
    })
    touchRun(run_id)
  }

  /** Permission requests a live run is still blocked on (for listener recovery). */
  async function listPendingPermissions(run_id: string): Promise<PermissionRequest[]> {
    return invoke<PermissionRequest[]>('list_pending_permissions', { runId: run_id })
  }

  /** A live run's turn / background-task snapshot (BG-01); null when not live. */
  async function getBackgroundTasks(run_id: string): Promise<unknown> {
    return invoke<unknown>('get_background_tasks', { runId: run_id })
  }

  /** Stop one background task of a live run (BG-02). */
  async function stopBackgroundTask(run_id: string, task_id: string): Promise<void> {
    await invoke('stop_background_task', { runId: run_id, taskId: task_id })
  }

  /** Ids of every run whose sidecar is still alive in the backend. */
  async function listLiveRuns(): Promise<string[]> {
    return invoke<string[]>('list_live_runs')
  }

  async function respondPermission(
    run_id: string,
    request_id: string,
    decision: 'allow' | 'deny' | 'ask',
    reason?: string,
    extra?: { answers?: Record<string, string>; response?: string; remember?: boolean; autoRule?: boolean },
  ): Promise<void> {
    await invoke('respond_permission', {
      payload: {
        run_id,
        request_id,
        decision,
        reason: reason ?? null,
        answers: extra?.answers ?? null,
        response: extra?.response ?? null,
        // "Always" — lets an engine with its own session approval cache (codex)
        // stop re-asking instead of round-tripping to the UI every time.
        remember: extra?.remember ?? false,
        // Answered by a standing choice, not a person: labels the audit record.
        auto_rule: extra?.autoRule ?? false,
      },
    })
  }

  async function sendUserMessage(
    run_id: string,
    content: string,
    images?: ImageAttachment[],
    override_budget?: boolean,
    quotes?: { set: string; items: QuoteInput[] },
  ): Promise<number | null> {
    // The Rewind turn the prompt was logged under, if one was recorded.
    const turn = await invoke<number | null>('send_user_message', {
      payload: {
        run_id, content, images: images ?? [], override_budget: override_budget ?? false,
        // Structured quotes (UX-29): saved with the send, named on the prompt's log record.
        quotes: quotes?.items ?? [], quote_set: quotes?.set ?? null,
      },
    })
    touchRun(run_id)
    return turn ?? null
  }

  /**
   * Steer (D4-06): add instructions to the turn in flight; starts no turn.
   * Resolves once the engine answered on it: whether it landed (and the quote set its record names), or why not.
   */
  async function steerRun(
    run_id: string,
    content: string,
    images?: ImageAttachment[],
    override_budget?: boolean,
    steerId?: string,
    quotes?: { set: string; items: QuoteInput[] },
  ): Promise<SteerAck> {
    const ack = parseSteerAck(await invoke<unknown>('steer_run', {
      payload: {
        run_id, content, images: images ?? [], override_budget: override_budget ?? false,
        // Kept in the host and saved when the engine takes the steer, as `sendUserMessage` does.
        quotes: quotes?.items ?? [], quote_set: quotes?.set ?? null,
      },
      // Names it in a late `run:steer_late` event, so its held copy is withdrawn.
      steerId: steerId ?? null,
    }))
    touchRun(run_id)
    return ack
  }

  async function previewRewind(run_id: string, turn: number): Promise<RewindPreview> {
    return invoke<RewindPreview>('preview_rewind', { runId: run_id, turn })
  }

  async function rewindRun(run_id: string, turn: number, fingerprint: string): Promise<RewindOutcome> {
    return invoke<RewindOutcome>('rewind_run', { runId: run_id, turn, fingerprint })
  }

  async function listBookmarks(run_id: string): Promise<RunBookmark[]> {
    return invoke<RunBookmark[]>('list_run_bookmarks', { runId: run_id })
  }

  async function addBookmark(run_id: string, log_offset: number, side: BookmarkSide, label: string): Promise<RunBookmark> {
    return invoke<RunBookmark>('add_run_bookmark', { runId: run_id, logOffset: log_offset, side, label })
  }

  async function deleteBookmark(id: string): Promise<void> {
    await invoke('delete_run_bookmark', { id })
  }

  /** The structured quotes of a run's sent prompts, each with where its source sits in the log now. */
  async function listRunQuotes(run_id: string): Promise<RunQuote[]> {
    return invoke<RunQuote[]>('list_run_quotes', { runId: run_id })
  }

  // Writes the conversation to the project's exports folder (redacted) and
  // returns the file's path.
  async function exportTranscript(run_id: string): Promise<string> {
    return invoke<string>('export_run_transcript', { runId: run_id })
  }

  async function endRunInput(run_id: string): Promise<void> {
    await invoke('end_run_input', { runId: run_id })
  }

  async function rerunRun(run_id: string): Promise<RunRecord> {
    return invoke<RunRecord>('rerun_run', { runId: run_id })
  }

  // Re-fetch fresh PR/issue content from GitHub and overwrite the run's input
  // markdown in place. The AI output/session are preserved. Returns the run.
  async function refetchRun(run_id: string): Promise<RunRecord> {
    return invoke<RunRecord>('refetch_run', { runId: run_id }).catch((e) => {
      throw localizedError(e)
    })
  }

  async function cancelRun(run_id: string): Promise<void> {
    await invoke('cancel_run', { runId: run_id })
  }

  /**
   * Whole log as one string. Real logs reach ~29MB, so this is deliberately NOT
   * the path the run viewer takes any more — use `getRunLogPage`. Kept for the
   * few actions that genuinely need everything at once (plain-text export, the
   * "files changed" scan), which load it on demand and drop it again.
   */
  async function getRunLog(run_id: string): Promise<string> {
    const result = await invoke<{ content: string }>('get_run_log', { runId: run_id })
    return result.content
  }

  /**
   * Cheap "did this log change?" fingerprint — no file read, no session upsert.
   * Compare with `sameRunLogRevision` before paying for a real read.
   */
  async function getRunLogRevision(run_id: string): Promise<RunLogRevision> {
    return invoke<RunLogRevision>('get_run_log_revision', { runId: run_id })
  }

  /**
   * Every tool call in the run that touched a file, pruned to just the fields
   * the "files changed" list reads. Scanned in Rust so the whole log never
   * crosses IPC — see `get_run_tool_records`.
   */
  async function getRunToolRecords(run_id: string): Promise<string[]> {
    const r = await invoke<{ records: string[] }>('get_run_tool_records', { runId: run_id })
    return r.records
  }

  /** The whole run's Agent calls and task events, pruned (UX-113, `get_run_subagent_records`). */
  async function getRunSubagentRecords(run_id: string): Promise<string[]> {
    return (await invoke<{ records: string[] }>('get_run_subagent_records', { runId: run_id })).records
  }

  /** One sub-agent's own transcript, pruned (UX-113, `get_subagent_transcript`). */
  async function getSubagentTranscript(run_id: string, task_id: string): Promise<string[]> {
    return (await invoke<{ records: string[] }>('get_subagent_transcript', { runId: run_id, taskId: task_id })).records
  }

  /**
   * The file-editing calls of the whole run WITH their before / after text, plus
   * the ids of calls whose text was too large to bring (`get_run_edit_records`).
   * Backs the Session's "Changed files" tab.
   */
  async function getRunEditRecords(run_id: string): Promise<{ records: string[]; truncated: string[] }> {
    const r = await invoke<{ records: string[]; truncated: string[] }>('get_run_edit_records', { runId: run_id })
    return { records: r.records, truncated: r.truncated }
  }

  /**
   * Every `type: "user"` prompt in the run, pruned to just text/image stubs,
   * each with the byte offset it starts at (so the viewer can jump straight to
   * it with a forward read). Scanned in Rust so the whole log never crosses IPC
   * — see `get_run_user_records`. Backs the turn navigator, which has to list
   * every prompt even though the viewer only loads a window.
   */
  async function getRunUserRecords(run_id: string): Promise<{ offset: number; json: string }[]> {
    const r = await invoke<{ records: { offset: number; json: string }[] }>('get_run_user_records', { runId: run_id })
    return r.records
  }

  /**
   * Records of the WHOLE run whose prompt / reply text contains `query` (⌘F in
   * the run viewer, which only holds a window of the log). Scanned in Rust so
   * the log never crosses IPC — see `search_run_log`.
   */
  async function searchRunLog(run_id: string, query: string, caseSensitive: boolean): Promise<RunLogSearch> {
    return invoke<RunLogSearch>('search_run_log', { runId: run_id, query, caseSensitive })
  }

  /**
   * One window of records reading FORWARD from `after` (a cursor from a previous
   * read). Pairs with `getRunLogPage` (which reads backward) to append as the
   * reader scrolls down and to load a fresh window at a jumped-to byte offset.
   */
  async function getRunLogForward(run_id: string, after: number, limit?: number): Promise<RunLogPage> {
    return invoke<RunLogPage>('get_run_log_forward', { runId: run_id, after, limit })
  }

  /**
   * One window of log records, newest last. Omit `before` for the newest page;
   * pass a previous response's `cursor` to walk backwards.
   */
  async function getRunLogPage(
    run_id: string,
    before?: number,
    limit?: number,
  ): Promise<RunLogPage> {
    return invoke<RunLogPage>('get_run_log_page', { runId: run_id, before, limit })
  }

  // Absolute path of the log file backing a run/session (`<id>.log` in the run's
  // log folder, or the mirrored Claude/Codex transcript). Null when no log file exists yet.
  async function getRunLogPath(run_id: string): Promise<string | null> {
    const result = await invoke<{ path: string | null }>('get_run_log_path', { runId: run_id })
    return result.path
  }

  async function readRunInput(run_id: string): Promise<string> {
    return invoke<string>('read_run_input', { runId: run_id })
  }

  async function resumeRun(
    run_id: string,
    permission_mode_override?: string,
    model_override?: string,
    override_budget?: boolean,
    effort_override?: string,
    style_override?: string,
  ): Promise<void> {
    await invoke('resume_run', {
      runId: run_id,
      permissionModeOverride: permission_mode_override ?? null,
      modelOverride: model_override ?? null,
      effortOverride: effort_override ?? null,
      styleOverride: style_override ?? null,
      overrideBudget: override_budget ?? false,
    }).catch((e) => {
      throw localizedStartError(e)
    })
    touchRun(run_id)
  }

  async function listProjectFiles(project_path: string): Promise<ProjectEntry[]> {
    return invoke<ProjectEntry[]>('list_project_files', { projectPath: project_path })
  }

  // `encoding`: the picker's choice; left out for detection.
  async function readProjectFile(project_path: string, file_path: string, encoding?: string | null): Promise<FileContent> {
    return invoke<FileContent>('read_project_file', { projectPath: project_path, filePath: file_path, ...(encoding ? { encoding } : {}) })
  }

  // Which of `paths` (absolute, or relative to the project) name a file the
  // viewer could open, in input order.
  async function statPaths(project_path: string, paths: string[]): Promise<boolean[]> {
    return invoke<boolean[]>('stat_paths', { projectPath: project_path, paths })
  }

  // Overwrite a project text file with edited contents from the file viewer.
  async function writeProjectFile(project_path: string, file_path: string, content: string): Promise<void> {
    await invoke('write_project_file', { projectPath: project_path, filePath: file_path, content })
  }

  // List one level of a directory (lazy tree loading for the file-tree panel).
  async function listDir(project_path: string, rel_dir: string): Promise<DirEntry[]> {
    return invoke<DirEntry[]>('list_dir', { projectPath: project_path, relDir: rel_dir })
  }

  // ── File-tree mutations (context-menu actions). Each returns the new relative
  // path (except delete) so the caller can refresh/expand the affected subtree.
  async function createDir(project_path: string, rel_dir: string, name: string): Promise<string> {
    return invoke<string>('create_dir', { projectPath: project_path, relDir: rel_dir, name })
  }
  async function createFile(project_path: string, rel_dir: string, name: string): Promise<string> {
    return invoke<string>('create_file', { projectPath: project_path, relDir: rel_dir, name })
  }
  async function renameEntry(project_path: string, rel_path: string, new_name: string): Promise<string> {
    return invoke<string>('rename_entry', { projectPath: project_path, relPath: rel_path, newName: new_name })
  }
  async function deleteEntry(project_path: string, rel_path: string): Promise<void> {
    await invoke('delete_entry', { projectPath: project_path, relPath: rel_path })
  }
  async function copyEntry(project_path: string, src_rel: string, dest_dir: string): Promise<string> {
    return invoke<string>('copy_entry', { projectPath: project_path, srcRel: src_rel, destDir: dest_dir })
  }
  async function moveEntry(project_path: string, src_rel: string, dest_dir: string): Promise<string> {
    return invoke<string>('move_entry', { projectPath: project_path, srcRel: src_rel, destDir: dest_dir })
  }
  async function importExternalEntries(project_path: string, src_paths: string[], dest_dir: string): Promise<string[]> {
    return invoke<string[]>('import_external_entries', { projectPath: project_path, srcPaths: src_paths, destDir: dest_dir })
  }

  async function createSessionRun(project_id: string, engine_override?: string): Promise<RunRecord> {
    return invoke<RunRecord>('create_session_run', {
      projectId: project_id,
      engineOverride: engine_override ?? null,
    })
  }

  // Mirror every Claude session for the project's working dir into runs
  // (importing externally-created ones, refreshing existing ones). Returns the
  // number of runs imported or refreshed.
  async function reconcileClaudeSessions(project_id: string): Promise<number> {
    return invoke<number>('reconcile_claude_sessions', { projectId: project_id })
  }

  // Same, for Codex rollout sessions (matched to the project by cwd).
  async function reconcileCodexSessions(project_id: string): Promise<number> {
    return invoke<number>('reconcile_codex_sessions', { projectId: project_id })
  }

  async function createHandoffRun(
    run_id: string,
    target_engine: string,
    transcript: string,
  ): Promise<HandoffResult> {
    return invoke<HandoffResult>('create_handoff_run', {
      runId: run_id,
      targetEngine: target_engine,
      transcript,
    })
  }

  /**
   * Fork a stopped session into a new one (UX-28): its whole conversation, or up
   * to the end of the turn whose prompt record starts at byte `atOffset` of its log.
   */
  async function forkRun(run_id: string, atOffset?: number): Promise<ForkOutcome> {
    return invoke<ForkOutcome>('fork_run', { runId: run_id, atOffset: atOffset ?? null })
  }

  /**
   * "Delete" moves the run and its workers to the Trash. Files stay until a
   * purge from the Trash screen, which reports any transcript left over.
   */
  async function deleteRun(run_id: string): Promise<void> {
    const trashed = new Set(await invoke<string[]>('trash_run', { runId: run_id }))
    runs.value = runs.value.filter(r => r.id !== run_id && !trashed.has(r.id))
    runMeta.delete(run_id)
    for (const id of trashed) runMeta.delete(id)
  }

  // Keep the local list ordered the same way the backend does: pinned runs
  // first, then by last activity descending. Called after pin toggles and after
  // `touchRun` so the row jumps without a round-trip refetch.
  function sortRuns() {
    runs.value.sort(compareRuns)
  }

  /**
   * Mark a run as just-interacted-with locally. The backend stamps the same
   * thing, but only the next `list_runs` would reveal it — this moves the row to
   * the top the instant the user starts/resumes a run or sends a turn.
   */
  function touchRun(run_id: string) {
    touchRunOrder(runs.value, runMeta, run_id, new Date().toISOString())
  }

  async function renameRun(run_id: string, title: string): Promise<void> {
    await invoke('rename_run', { runId: run_id, title })
    setRunTitle(run_id, title.trim() || null)
  }

  /** A title the backend already stored (a rename, or a session's automatic name). */
  function setRunTitle(run_id: string, title: string | null) {
    applyRunTitle(runs.value, runMeta, run_id, title)
  }

  async function setRunPinned(run_id: string, pinned: boolean): Promise<void> {
    await invoke('set_run_pinned', { runId: run_id, pinned })
    const run = runs.value.find(r => r.id === run_id)
    if (run) {
      run.pinned = pinned
      sortRuns()
    }
  }

  /** Flag a session (`null`: no flag). No event follows: this window updates its own records, like a pin. */
  async function setRunFlag(run_id: string, flagId: string | null): Promise<void> {
    await invoke('set_run_flag', { runId: run_id, flagId })
    noteRunFlag(run_id, flagId)
  }

  /** A flag the backend already stored (this window's own, or auto-Done's). */
  function noteRunFlag(run_id: string, flagId: string | null) {
    const run = runs.value.find(r => r.id === run_id)
    if (run) run.flag_id = flagId
    const cached = runMeta.get(run_id)
    if (cached) cached.flag_id = flagId
  }

  /** Archive (or bring back) a session with the workers that move with it (CA-08). */
  async function setRunArchived(run_id: string, archived: boolean): Promise<ArchiveOutcome> {
    const outcome = await invoke<ArchiveOutcome>('set_run_archived', { runId: run_id, archived })
    markArchived(outcome.run_ids, outcome.archived_at)
    return outcome
  }

  /** Apply an archive change the backend made (this window's own, or `run:unarchived`). */
  function markArchived(ids: string[], archivedAt: string | null) {
    applyArchived(runs.value, ids, archivedAt)
    applyArchived(runMeta.values(), ids, archivedAt)
  }

  async function setRunProtected(run_id: string, protectedFlag: boolean): Promise<void> {
    await invoke('set_run_protected', { runId: run_id, protected: protectedFlag })
    const run = runs.value.find(r => r.id === run_id)
    if (run) run.protected = protectedFlag
    const cached = runMeta.get(run_id)
    if (cached) cached.protected = protectedFlag
  }

  // What the switch did to a live process (RT-04, Claude and Codex):
  // 'restarted' = the idle session (and its background tasks) was stopped, the
  // next message resumes; 'after_turn' = it is replaced when the running turn ends.
  async function setRunClaudeAccount(run_id: string, account_id: string | null): Promise<'applied' | 'after_turn' | 'restarted'> {
    const outcome = await invoke<'applied' | 'after_turn' | 'restarted'>('set_run_claude_account', { runId: run_id, accountId: account_id })
    const next = account_id?.trim() || null
    const run = runs.value.find(r => r.id === run_id)
    if (run) {
      nextRevision(run.project_id)
      run.claude_account_id = next
    }
    const cached = runMeta.get(run_id)
    if (cached) cached.claude_account_id = next
    return outcome
  }

  /** `null` = no pick: follow project → default, as for Claude. */
  async function setRunCodexAccount(run_id: string, account_id: string | null): Promise<'applied' | 'after_turn' | 'restarted'> {
    const outcome = await invoke<'applied' | 'after_turn' | 'restarted'>('set_run_codex_account', { runId: run_id, accountId: account_id })
    const next = account_id?.trim() || null
    const run = runs.value.find(r => r.id === run_id)
    if (run) {
      nextRevision(run.project_id)
      run.codex_account_id = next
    }
    const cached = runMeta.get(run_id)
    if (cached) cached.codex_account_id = next
    return outcome
  }

  return {
    runs, loading, loadedProjectId, runMeta, orderStale,
    fetchRuns, sortRuns, refreshMeta, fetchIssue, fetchPr,
    startRun, rerunRun, refetchRun, cancelRun, resumeRun,
    getRunLog, getRunLogRevision, getRunLogPage, getRunLogForward, getRunLogPath, getRunToolRecords, getRunSubagentRecords, getSubagentTranscript, getRunEditRecords, getRunUserRecords, searchRunLog, readRunInput,
    respondPermission, listPendingPermissions, listLiveRuns, getBackgroundTasks, stopBackgroundTask, sendUserMessage, steerRun, endRunInput,
    previewRewind, rewindRun, listBookmarks, addBookmark, deleteBookmark, listRunQuotes, exportTranscript,
    listProjectFiles, readProjectFile, statPaths, writeProjectFile, listDir,
    createDir, createFile, renameEntry, deleteEntry, copyEntry, moveEntry, importExternalEntries,
    createHandoffRun, createSessionRun, forkRun, refreshUntilSettled,
    reconcileClaudeSessions, reconcileCodexSessions,
    deleteRun, renameRun, setRunTitle, setRunClaudeAccount, setRunCodexAccount, setRunPinned, setRunFlag, noteRunFlag, setRunProtected, setRunArchived, markArchived, touchRun,
  }
})
