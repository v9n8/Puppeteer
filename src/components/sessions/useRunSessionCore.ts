// The run screen's shared core: stores, the route's project / run, the run on
// screen with its live session, and the per-run engine / model / permission
// selection (synced with a remote controller).
//
// Part of the RunView split (UX-03): createRunSession (useRunSession.ts) calls
// this first and hands the result to the other parts.
import { ref, computed, onUnmounted, watch, nextTick } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { useProjectsStore } from '@/stores/projects'
import { useRunsStore, type RunRecord } from '@/stores/runs'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useWorkspaceTabsStore } from '@/stores/workspaceTabs'
import { useChatDraftsStore } from '@/stores/chatDrafts'
import { useGithubAccountsStore } from '@/stores/githubAccounts'
import { useGitlabAccountsStore } from '@/stores/gitlabAccounts'
import { useServersStore } from '@/stores/servers'
import { useAwsAccountsStore } from '@/stores/awsAccounts'
import { useAzureAccountsStore } from '@/stores/azureAccounts'
import { useClaudeAccountsStore } from '@/stores/claudeAccounts'
import { useCodexAccountsStore } from '@/stores/codexAccounts'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useFeaturesStore } from '@/stores/features'
import { useModelCatalogStore } from '@/stores/modelCatalog'
import { useUILayoutStore } from '@/stores/uiLayout'
import { invoke } from '@/lib/tauri'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useConductorStore } from '@/stores/conductor'
import { useConfirm } from '@/composables/useConfirm'
import { usePrompt } from '@/composables/usePrompt'
import { useToast } from '@/composables/useToast'
import { IS_AGENTS_WINDOW, IS_SESSION_WINDOW, IS_SIDE_CHAT_WINDOW } from '@/lib/windowMode'
import { sessionSelection, type SessionPick } from '@/lib/sessionSelection'
import { composerDefaults } from '@/lib/composerChips'
import { livePin } from '@/lib/projectAccountPin'
import { applyModeApplied, type ModeApplied } from '@/lib/appliedPermissionMode'
import { useSessionRoot } from './useSessionRoot'
import { useSeenWhileViewing } from './useSeenWhileViewing'
import { useCodexHistory } from './useCodexHistory'

export function useRunSessionCore() {
  const { t } = useI18n()
  const route = useRoute()
  const router = useRouter()
  const projectStore = useProjectsStore()
  const runsStore = useRunsStore()
  const live = useLiveRunsStore()
  const conductorStore = useConductorStore()
  const tabsStore = useWorkspaceTabsStore()
  const draftsStore = useChatDraftsStore()
  const ghStore = useGithubAccountsStore()
  const glStore = useGitlabAccountsStore()
  const serversStore = useServersStore()
  const awsStore = useAwsAccountsStore()
  const azureStore = useAzureAccountsStore()
  const claudeStore = useClaudeAccountsStore()
  const codexStore = useCodexAccountsStore()
  const appSettings = useAppSettingsStore()
  const features = useFeaturesStore()
  const modelCatalog = useModelCatalogStore()
  const uiLayout = useUILayoutStore()
  const { confirm } = useConfirm()
  const { prompt } = usePrompt()
  const { toast } = useToast()

  const projectId = computed(() => route.params.projectId as string)
  const project = computed(() => projectStore.projects.find(p => p.id === projectId.value))

  // True when THIS webview is a standalone session pop-out (see lib/sessionWindow).
  // Such a window is locked to its one run: the session-switching chrome (left rail
  // + the navigation buttons in the toolbar) is hidden so it stays a single
  // conversation, and its own "pop out" button is suppressed. Read from windowMode
  // (captured at module load) rather than the live URL, which the router rewrites
  // once it navigates this window to the run.
  const isSessionWindow = IS_SESSION_WINDOW

  const activeRunId = computed(() => route.params.runId as string | undefined)

  const currentRunId = ref<string | null>(null)
  const currentRun = computed(() => runsStore.runs.find(r => r.id === currentRunId.value && r.project_id === projectId.value))
  const sessionDefaults = computed(() =>
    composerDefaults({ settings: appSettings.settings, project: project.value?.session_defaults }),
  )
  // A link to a removed account falls through to the default, as the backend resolves it.
  const accountDefaults = computed(() => ({
    claude: livePin(project.value?.claude_account_id, claudeStore.accounts, claudeStore.loaded) || claudeStore.accounts.find(a => a.is_default)?.id || null,
    codex: livePin(project.value?.codex_account_id, codexStore.accounts, codexStore.loaded) || codexStore.accounts.find(a => a.is_default)?.id || null,
  }))
  const selections = ref<Record<string, SessionPick>>({})
  function selectModel(id: string, engine: string, model: string) {
    if (engine) selections.value[id] = { engine, model }
    else delete selections.value[id]
  }
  const selection = computed(() => {
    const run = currentRun.value
    if (!run || !project.value || !appSettings.settings || !modelCatalog.loaded || !claudeStore.loaded || !codexStore.loaded) return null
    return sessionSelection(run, selections.value, sessionDefaults.value.engine, accountDefaults.value, modelCatalog)
  })
  const loadedRunEngine = computed(() => selection.value?.locked ? selection.value.engine : '')
  const effectiveEngine = computed(() => selection.value?.engine ?? '')
  const modelOverride = computed(() => selection.value?.model ?? '')

  // Mode picks per run, like the effort and style picks: a session without a
  // pick of its own shows and runs the defaults, not the last session's pick.
  const modePicks = ref<Record<string, string>>({})
  const permissionMode = computed({
    get: () => modePicks.value[currentRunId.value ?? ''] ?? '',
    set: (value: string) => {
      modePicks.value = { ...modePicks.value, [currentRunId.value ?? '']: value }
    },
  })

  // ── Remote meta sync ────────────────────────────────────────────────────────
  // The composer's engine / model / permission-mode selection is the single source
  // of truth shared with a remote controller. Local edits are pushed to the backend
  // store (which fans them out to the controller); controller-originated edits are
  // applied back onto these selectors. `applyingRemoteMeta` guards the echo so an
  // applied value doesn't bounce straight back out.
  // Only picks travel: a view's resolved defaults are never pushed, so another
  // window or the controller cannot mistake them for a choice.
  let applyingRemoteMeta = false
  const origin = crypto.randomUUID()
  const listening = ref<string | null>(null)
  type SharedMeta = { origin?: string; engine?: string | null; model?: string | null; permission_mode?: string | null }
  let metaRevision = 0
  function pushRunMeta(id: string, patch: { engine?: string; model?: string; permissionMode?: string }) {
    metaRevision++
    invoke('set_run_meta', { runId: id, origin, ...patch })
      .catch((e) => console.warn('[runMeta] set_run_meta failed', e))
  }
  watch(permissionMode, (mode) => {
    const id = currentRunId.value
    if (!id || listening.value !== id || applyingRemoteMeta || !mode) return
    pushRunMeta(id, { permissionMode: mode })
  })
  /** A pick the user made for run `id`: kept for it and shared with the other surfaces. */
  function pickModel(id: string, engine: string, model: string) {
    selectModel(id, engine, model)
    pushRunMeta(id, { engine, model })
  }
  // Another surface's pick for run `id` (pushed, or stored before this view opened).
  function adoptMeta(id: string, m: SharedMeta) {
    if (m.engine && loadedRunEngine.value && m.engine !== loadedRunEngine.value) return
    applyingRemoteMeta = true
    if (m.engine) {
      selectModel(id, m.engine, m.model || '')
    }
    if (typeof m.permission_mode === 'string') permissionMode.value = m.permission_mode
    void nextTick(() => { applyingRemoteMeta = false })
  }
  watch(
    [currentRunId, projectId],
    async ([id], _, onCleanup) => {
      listening.value = null
      if (!id) return
      // The cleanup can run before `listen` resolves: then drop the late listener.
      let stale = false
      const registered: UnlistenFn[] = []
      onCleanup(() => {
        stale = true
        registered.forEach(fn => fn())
      })
      const stop = await listen<SharedMeta>(`run:meta:${id}`, ({ payload: m }) => {
        if (stale || m.origin === origin || currentRunId.value !== id) return
        metaRevision++
        adoptMeta(id, m)
      })
      if (stale) return stop()
      registered.push(stop)
      listening.value = id
      // Picks made before this view opened (another window, the controller).
      const revision = metaRevision
      const stored = await invoke<SharedMeta>('set_run_meta', { runId: id, origin, engine: null, model: null, permissionMode: null })
        .catch((e) => { console.warn('[runMeta] reading the run selection failed', e); return null })
      if (stored && !stale && revision === metaRevision && currentRunId.value === id) adoptMeta(id, stored)
    },
    { immediate: true, flush: 'sync' },
  )

  // The mode a live Codex session now runs in, for any run (lib/appliedPermissionMode).
  let modeUnlisten: UnlistenFn | null = null
  let unmounted = false
  void listen<ModeApplied>('run:mode_applied', (e) => {
    modePicks.value = applyModeApplied(modePicks.value, e.payload)
  }).then((fn) => (unmounted ? fn() : (modeUnlisten = fn)))

  const currentIsSession = computed(() => currentRun.value?.run_type === 'session')

  // Live streaming state for the focused run is owned by the liveRuns store so it
  // survives navigation and lets multiple runs stream at once.
  const session = computed(() => currentRunId.value ? live.get(currentRunId.value) : undefined)
  // Viewing a run reads it (UX-106): only while this window is shown and focused.
  // The agents (UX-119) and side chat (SE-41) windows show none of the run's replies, so they read nothing.
  useSeenWhileViewing(IS_AGENTS_WINDOW || IS_SIDE_CHAT_WINDOW ? ref(null) : currentRunId)
  const liveEntries = computed(() => session.value?.entries ?? [])
  const liveOutputLines = computed(() => session.value?.outputLines ?? [])
  const liveHasStream = computed(() => session.value?.hasStreamEvents ?? false)
  // Prefer the live session's status, fall back to the persisted run row.
  const currentStatus = computed(() => session.value?.status ?? currentRun.value?.status ?? 'idle')
  const currentSessionId = computed(() => session.value?.sessionId ?? currentRun.value?.session_id ?? null)
  // Where this Session's file tabs and links read relative paths from.
  // Settled once the worktree was probed: only then are tabs rewritten under it.
  const { root: sessionRoot, settled: sessionRootSettled } =
    useSessionRoot(currentRun, computed(() => project.value?.path), currentStatus)
  // The history pane's Codex context: the log loads it, the context meter reads it.
  const codexHistory = useCodexHistory()

  // Sidebar/label text for a run: its title when set (sessions, or a PR inbox
  // review titled with its author); otherwise issue/PR show "#N".
  function runLabel(run: RunRecord): string {
    if (run.title?.trim()) return run.title.trim()
    if (run.run_type === 'session') return t('run.labelSession')
    return `${run.run_type === 'analyze_issue' ? t('run.labelIssue') : t('run.labelPr')} #${run.ref_number}`
  }

  onUnmounted(() => {
    unmounted = true
    modeUnlisten?.()
  })

  return {
    t, route, router, projectStore, runsStore, live, conductorStore, tabsStore, draftsStore, ghStore,
    glStore, serversStore, awsStore, azureStore, claudeStore, codexStore, appSettings, features,
    modelCatalog, uiLayout, confirm, prompt, toast, projectId, project, isSessionWindow, activeRunId,
    accountDefaults, selection, selectModel, pickModel, modelOverride, loadedRunEngine, effectiveEngine, sessionDefaults,
    permissionMode, modePicks, currentRunId, currentRun, currentIsSession, session, liveEntries,
    liveOutputLines, liveHasStream, currentStatus, currentSessionId, runLabel, sessionRoot,
    sessionRootSettled, codexHistory,
  }
}

export type RunSessionCore = ReturnType<typeof useRunSessionCore>
