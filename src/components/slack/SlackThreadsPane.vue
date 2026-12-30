<script setup lang="ts">
// The body of the Slack screen: a Slack-like reader of the threads Puppeteer fetched
// from Slack and translated into Vietnamese.
//
//   ┌ sidebar: search · pin · reload,         │ thread pane header: title /   │
//   │ project filter + Add, link filter,      │ #channel · [project][Sessions]│
//   │ workspace → #channel → threads          │                               │
//   │                                         │ | Original · Refresh · Slack ·  │
//   │                                         │ ⋯ (New session from this      │
//   │                                         │ thread · Copy ID · Delete)    │
//   │                                         │ banners, parent · N replies · │
//   │                                         │ replies                       │
//   └─────────────────────────────────────────┴───────────────────────────────┘
//
// Two hosts: the main window's `/slack` screen (views/SlackView.vue) and the Slack
// window (views/SlackThreadsWindow.vue, `standalone`). Hosts pass the thread and the
// project by prop; the pane tells them what is selected (`selected`) and asks them
// to show an app screen (`openRoute`). `standalone` adds what only a window has: the
// pin and the re-point events from the app.
//
// The thread's project sits next to its "Sessions" menu (linked sessions +
// "Link a session"), since what can be linked depends on the project.
//
// The data is read straight from the DB and resynced on the backend's
// `slack-threads://changed` (debounced) and `slack-threads://progress` events, and
// on focus (the MCP sidecar writes the DB without emitting events).
//
// Sessions (runs) live in the main window: opening a linked session or starting
// a new one from the thread is a request to it (WINDOW_OPEN_RUN /
// WINDOW_NEW_SESSION of lib/sessionLinks, handled in useMainWindowEvents).
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { openUrl } from '@tauri-apps/plugin-opener'
import { RotateCw, Slack } from 'lucide-vue-next'
import { Banner, Button, EmptyState, Modal } from '@/components/ui'
import SlackSidebar from '@/components/slack/SlackSidebar.vue'
import SlackThreadPane from '@/components/slack/SlackThreadPane.vue'
import SlackAddDialog from '@/components/slack/SlackAddDialog.vue'
import TelegramImportPanel from '@/components/slack/TelegramImportPanel.vue'
import TelegramBotThreadAdd from '@/components/slack/TelegramBotThreadAdd.vue'
import { useSlackText } from '@/components/slack/useSlackText'
import { useDebouncedSearch } from '@/composables/useDebouncedSearch'
import { useToast } from '@/composables/useToast'
import { useTrashToast } from '@/composables/useTrashToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useFloatingWindow } from '@/composables/useFloatingWindow'
import { createSeenGuard } from '@/lib/slackThreadUtils'
import { trashThreads } from '@/lib/slackThreadTrash'
import { EVT_TRASH_CHANGED } from '@/lib/trash'
import {
  SLACK_WINDOW_ADD,
  SLACK_WINDOW_SELECT,
  type SlackWindowAdd,
  type SlackWindowSelect,
} from '@/lib/slackWindow'
import {
  WINDOW_NEW_SESSION,
  WINDOW_OPEN_RUN,
  linkReference,
  type SessionLink,
  type WindowNewSession,
  type WindowOpenRun,
} from '@/lib/sessionLinks'
import { useProjectsStore } from '@/stores/projects'
import { useFeaturesStore } from '@/stores/features'
import {
  addActions, addedToastText, effectiveSourceFilter, enabledThreadSources, filterThreadsBySource, type AddAction, type SourceFilter,
} from '@/lib/threadSources'
import type { ThreadSource } from '@/lib/channelTypes'
import { peerOfChannelId } from '@/lib/telegramImport'
import { backendErrorText } from '@/lib/backendError'
import {
  SLACK_THREADS_CHANGED,
  SLACK_THREADS_PROGRESS,
  errorCode,
  useSlackThreadsStore,
  type AddSlackThreadResult,
  type SlackThreadProgress,
  type SlackThreadsChanged,
} from '@/stores/slackThreads'

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const trashToast = useTrashToast()
const { errorText } = useSlackText()
const store = useSlackThreadsStore()
const projects = useProjectsStore()

const props = defineProps<{
  /** Thread to select once loaded. */
  id?: string | null
  /** Project to pre-filter the sidebar with (and default the add dialog to). */
  projectId?: string | null
  /** Open the add dialog on mount. */
  add?: boolean
  /** In the Slack window: the pin and the re-point events. */
  standalone?: boolean
}>()
const emit_ = defineEmits<{
  /** The selected thread changed (null = none). */
  selected: [id: string | null]
  /** Show an app screen (the main window; a window asks it to). */
  openRoute: [path: string]
}>()

const floating = props.standalone ? useFloatingWindow() : null
const initialProject = props.projectId || null

// ── Sidebar: search (server-side) + project / link filters (client-side) ────

const NO_PROJECT = '__none__'
const { typed: search, applied: appliedSearch, flush: applySearch } = useDebouncedSearch()
/** '' = all projects, NO_PROJECT = threads without one, else a project id. */
const projectFilter = ref<string>(initialProject ?? '')
/** '' = all, else only threads linked / not linked to a session. */
const linkFilter = ref<'' | 'linked' | 'unlinked'>('')
const sourceFilter = ref<SourceFilter>('all')
const features = useFeaturesStore()
const sources = computed(() => enabledThreadSources(features.tree))
const adds = computed(() => addActions(sources.value))

watch(appliedSearch, (q) => void store.fetchList(q))

const visibleThreads = computed(() =>
  filterThreadsBySource(store.threads, effectiveSourceFilter(sourceFilter.value, sources.value)).filter((th) => {
    if (linkFilter.value === 'linked' && th.linkedRunCount === 0) return false
    if (linkFilter.value === 'unlinked' && th.linkedRunCount > 0) return false
    if (projectFilter.value === NO_PROJECT) return !th.projectId
    if (projectFilter.value) return th.projectId === projectFilter.value
    return true
  }),
)

const projectOptions = computed(() => {
  const ids = new Set<string>()
  for (const th of store.threads) if (th.projectId) ids.add(th.projectId)
  if (projectFilter.value && projectFilter.value !== NO_PROJECT) ids.add(projectFilter.value)
  const named = [...ids]
    .map((id) => ({ value: id, label: projects.projects.find((p) => p.id === id)?.name ?? id }))
    .sort((a, b) => a.label.localeCompare(b.label))
  return [
    { value: '', label: t('slackThread.sidebar.allProjects') },
    ...named,
    { value: NO_PROJECT, label: t('slackThread.sidebar.noProject') },
  ]
})

/** Store empty with no search: the "nothing yet" hint rather than "no results". */
const emptyStore = computed(() => store.threads.length === 0 && !store.query.trim())

// ── Selection ───────────────────────────────────────────────────────────────

const view = computed(() => store.view)
const progress = computed<SlackThreadProgress | null>(() =>
  store.selectedId ? store.progress[store.selectedId] ?? null : null,
)
/** New-message count captured when the thread was opened (marking it seen clears it). */
const openedNewCount = ref(0)

async function select(id: string | null) {
  renaming.value = false
  openedNewCount.value = id ? store.threads.find((x) => x.id === id)?.newCount ?? 0 : 0
  await store.open(id)
}

// The host's address follows the selection — including when the thread is deleted
// elsewhere (event / MCP) and the store drops it — so a reload never reopens a dead id.
watch(() => store.selectedId, (id) => emit_('selected', id))

// Mark seen once a ready thread has been on screen for a second — at most once
// per (thread, newest reply): marking seen emits `changed`, which reloads the
// view, which must not mark it again. The backend does not expose last_seen_ts,
// so a thread never seen (newCount 0) is marked on its first view too.
const seenGuard = createSeenGuard()
let seenTimer: ReturnType<typeof setTimeout> | null = null
watch(
  // A primitive key: a reloaded view with the same values does not re-fire.
  () => (view.value ? `${view.value.id}|${view.value.fetchStatus}|${view.value.lastReplyTs ?? ''}` : ''),
  () => {
    if (seenTimer) clearTimeout(seenTimer)
    seenTimer = null
    const v = view.value
    if (!v || v.fetchStatus !== 'ready' || !v.lastReplyTs) return
    const { id, lastReplyTs } = v
    seenTimer = setTimeout(() => {
      const cur = store.view
      if (cur?.id !== id || cur.fetchStatus !== 'ready' || cur.lastReplyTs !== lastReplyTs) return
      if (!seenGuard.take(id, lastReplyTs)) return
      store.markSeen(id).catch(() => seenGuard.release(id, lastReplyTs))
    }, 1000)
  },
)

// ── Thread actions ──────────────────────────────────────────────────────────

const SHOW_ORIGINAL_KEY = 'slackThreads.showOriginal'
const showOriginal = ref(localStorage.getItem(SHOW_ORIGINAL_KEY) === '1')
function toggleShowOriginal() {
  showOriginal.value = !showOriginal.value
  try {
    localStorage.setItem(SHOW_ORIGINAL_KEY, showOriginal.value ? '1' : '0')
  } catch {
    /* storage unavailable */
  }
}

// Translate switch / retry: toasts like a refresh; the job's progress shows in the pane.
async function setTranslate(on: boolean) {
  const id = store.selectedId
  if (!id) return
  try {
    await store.setTranslate(id, on)
  } catch (e) {
    const { code, detail } = errorCode(e)
    toastError(e, { fallback: errorText(code, detail) })
  }
}

async function retryFailed() {
  const id = store.selectedId
  if (!id) return
  try {
    await store.retryFailed(id)
  } catch (e) {
    const { code, detail } = errorCode(e)
    toastError(e, { fallback: errorText(code, detail) })
  }
}

const refreshing = ref(false)
async function refreshThread(retranslate = false) {
  const id = store.selectedId
  if (!id || refreshing.value) return
  refreshing.value = true
  try {
    await (retranslate ? store.retranslate(id) : store.refresh(id))
  } catch (e) {
    const { code, detail } = errorCode(e)
    // An imported thread updates only from a newer file: open the import on its chat.
    if (code === 'reimport_required') openTelegram(peerOfChannelId(view.value?.channelId))
    else toastError(e, { fallback: errorText(code, detail) })
  } finally {
    refreshing.value = false
  }
}

const renaming = ref(false)
async function commitRename(title: string) {
  renaming.value = false
  const v = view.value
  if (!v || !title || title === v.title) return
  try {
    await store.rename(v.id, title)
  } catch (e) {
    const { code, detail } = errorCode(e)
    toastError(e, { fallback: t('slackThread.renameFailed', { error: errorText(code, detail) }) })
  }
}

function openInSlack() {
  const url = view.value?.threadUrl
  if (url) openUrl(url).catch((e) => toast.error(t('common.openLinkFailed'), undefined, undefined, backendErrorText(e, t)))
}

async function onProjectChange(next: string | null) {
  const v = view.value
  if (!v || next === v.projectId) return
  try {
    await store.setProject(v.id, next)
  } catch (e) {
    const { code, detail } = errorCode(e)
    toastError(e, { fallback: errorText(code, detail) })
  }
}

/** Moves the open thread to the Trash; the toast's Undo restores it. */
async function removeThread() {
  const v = view.value
  if (!v) return
  try {
    await trashThreads([{ id: v.id, name: v.title || t('slackThread.untitled') }], {
      remove: store.remove,
      restore: store.restore,
      ...trashToast,
    })
  } catch (e) {
    toastError(e, { summary: t('errors.slack.trashFailed') })
  }
}

/** A store error (`"<code>: <detail>"` or plain) as user text. */
function errorLine(raw: string): string {
  const { code, detail } = errorCode(raw)
  return errorText(code, detail)
}

const copiedId = ref(false)
async function copyId() {
  const id = store.selectedId
  if (!id) return
  try {
    await navigator.clipboard.writeText(id)
    copiedId.value = true
    setTimeout(() => (copiedId.value = false), 1500)
    toast.success(t('item.idCopied'))
  } catch (e) {
    toast.error(t('common.copyFailed'), undefined, undefined, backendErrorText(e, t))
  }
}

// ── Linked sessions ─────────────────────────────────────────────────────────

/** Show a linked session: its pop-out if it has one, else the main window. */
function openRun(link: SessionLink) {
  emit(WINDOW_OPEN_RUN, {
    projectId: link.projectId,
    runId: link.runId,
  } satisfies WindowOpenRun).catch(() => {})
}

async function unlinkRun(link: SessionLink) {
  const v = view.value
  if (!v) return
  try {
    await store.unlinkRun(v.id, link.runId)
  } catch (e) {
    const { code, detail } = errorCode(e)
    toastError(e, { fallback: t('sessionLink.unlinkFailed', { error: errorText(code, detail) }) })
  }
}

async function linkSession(runId: string) {
  const v = view.value
  if (!v) return
  try {
    await store.linkRun(v.id, runId, 'manual')
  } catch (e) {
    const { code, detail } = errorCode(e)
    toastError(e, { fallback: t('sessionLink.linkFailed', { error: errorText(code, detail) }) })
  }
}

/**
 * Ask the main window for a new session in the thread's project, its composer
 * prefilled with the thread reference; it links the thread once the run exists.
 */
function newSession() {
  const v = view.value
  if (!v) return
  if (!v.projectId) {
    toast.info(t('slackThread.links.needProject'))
    return
  }
  emit(WINDOW_NEW_SESSION, {
    projectId: v.projectId,
    text: linkReference('slack', v.id, v.title.trim() || t('slackThread.untitled')),
    target: { kind: 'slack', id: v.id },
  } satisfies WindowNewSession).catch((e) => toast.error(t('errors.slack.newSessionFailed'), undefined, undefined, backendErrorText(e, t)))
}

function openMcp() {
  emit_('openRoute', '/settings/mcp')
}

// ── Add dialog ──────────────────────────────────────────────────────────────

const addOpen = ref(!!props.add)
const addProjectId = ref<string | null>(initialProject)

function openAdd(projectId?: string | null) {
  addProjectId.value =
    projectId !== undefined
      ? projectId
      : projectFilter.value && projectFilter.value !== NO_PROJECT
        ? projectFilter.value
        : null
  addOpen.value = true
}

// Import from Telegram (Add, or a thread asking for its file again).
const tgOpen = ref(false)
const tgChat = ref<string | null>(null)

function openTelegram(chatKey: string | null = null) {
  tgChat.value = chatKey
  addProjectId.value = projectFilter.value && projectFilter.value !== NO_PROJECT ? projectFilter.value : null
  tgOpen.value = true
}

// Add from a Telegram bot's buffer (a link or a recent chain).
const tgBotOpen = ref(false)

function onAdd(action: AddAction) {
  if (action === 'telegramImport') openTelegram()
  else if (action === 'telegramBot') {
    addProjectId.value = projectFilter.value && projectFilter.value !== NO_PROJECT ? projectFilter.value : null
    tgBotOpen.value = true
  } else openAdd()
}

async function onImported(results: AddSlackThreadResult[]) {
  tgOpen.value = false
  toast.success(t('slackThread.telegram.imported', results.length))
  if (results.length) await onShown(results[0].id)
}

// The link dialog names its source (Slack or Discord); the bot dialog adds Telegram threads.
async function onAdded(res: AddSlackThreadResult, source: ThreadSource = 'telegram') {
  addOpen.value = false
  tgBotOpen.value = false
  const text = addedToastText(res.status, source)
  if (res.status === 'existing') toast.info(t(text.key, text.params))
  else toast.success(t(text.key, text.params))
  await onShown(res.id)
}

/** Select a new row, making sure it is visible under the current filters. */
async function onShown(id: string) {
  const row = store.threads.find((x) => x.id === id)
  if (row && !visibleThreads.value.some((x) => x.id === id)) {
    projectFilter.value = ''
    linkFilter.value = ''
  }
  await select(id)
}

// ── Reload / events ─────────────────────────────────────────────────────────

const reloading = ref(false)
async function reloadAll() {
  reloading.value = true
  try {
    await Promise.all([store.fetchList(appliedSearch.value), store.reloadView()])
  } finally {
    reloading.value = false
  }
}

let listTimer: ReturnType<typeof setTimeout> | null = null
let viewTimer: ReturnType<typeof setTimeout> | null = null
function scheduleList() {
  if (listTimer) clearTimeout(listTimer)
  listTimer = setTimeout(() => void store.fetchList(appliedSearch.value), 300)
}
function scheduleView() {
  if (viewTimer) clearTimeout(viewTimer)
  viewTimer = setTimeout(() => void store.reloadView(), 300)
}

/** The OS title of the Slack window: the open thread. */
const windowTitle = computed(() =>
  view.value ? t('slackThread.window.titleWith', { name: view.value.title }) : t('slackThread.window.title'),
)

/** Point the pane at a thread and / or a project filter, as the host is asked again. */
function applyLocation(loc: { id?: string | null; projectId?: string | null }) {
  if (loc.projectId) projectFilter.value = loc.projectId
  if (loc.id && loc.id !== store.selectedId) void select(loc.id)
}

defineExpose({ windowTitle, applyLocation, openAdd })

let unlisten: UnlistenFn[] = []

onMounted(async () => {
  void projects.fetchProjects()
  // Listen first, so progress / changes emitted while the first load is in
  // flight (e.g. the startup re-fetch of legacy threads) are not lost.
  // One at a time, each unlisten kept as soon as it exists: if a later listen()
  // fails, the earlier ones are still torn down on unmount.
  try {
    unlisten.push(
      await listen<SlackThreadsChanged>(SLACK_THREADS_CHANGED, (e) => {
        const p = e.payload
        if (p?.action === 'deleted' && p.id) store.onDeleted(p.id)
        scheduleList()
        if (!p?.id || p.id === store.selectedId) scheduleView()
      }),
    )
    unlisten.push(
      await listen<SlackThreadProgress>(SLACK_THREADS_PROGRESS, (e) => {
        if (e.payload) store.applyProgress(e.payload)
      }),
    )
    // Reopened from the app while this is the Slack window.
    if (props.standalone) {
      unlisten.push(
        await listen<SlackWindowSelect>(SLACK_WINDOW_SELECT, (e) => {
          if (e.payload?.id) void select(e.payload.id)
        }),
      )
      unlisten.push(
        await listen<SlackWindowAdd>(SLACK_WINDOW_ADD, (e) => {
          openAdd(e.payload?.projectId ?? null)
        }),
      )
    }
    // A thread restored, purged or re-added from the Trash.
    unlisten.push(
      await listen(EVT_TRASH_CHANGED, () => {
        scheduleList()
        scheduleView()
      }),
    )
    // MCP sidecar writes (rename / delete / set_project) emit no Tauri event.
    unlisten.push(
      await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (focused) void reloadAll()
      }),
    )
  } catch {
    /* running outside the Tauri shell */
  }
  await store.fetchList(appliedSearch.value)
  // In the window an event may already have selected a thread meanwhile; keep it.
  const first = (props.standalone ? store.selectedId : null) ?? props.id ?? store.selectedId ?? visibleThreads.value[0]?.id ?? null
  if (first && first !== store.selectedId) await select(first)
})

onBeforeUnmount(() => {
  for (const timer of [listTimer, viewTimer, seenTimer]) if (timer) clearTimeout(timer)
  unlisten.forEach((off) => off())
  unlisten = []
})
</script>

<template>
  <div class="flex h-full min-h-0 w-full flex-col overflow-hidden bg-background text-foreground">
    <!-- Reloading the open thread failed: its last good copy stays on screen. -->
    <Banner
      v-if="view && store.viewError"
      tone="destructive"
      class="shrink-0 items-center rounded-none border-x-0 border-t-0 px-4 text-xs"
    >
      <p class="truncate" :title="store.viewError">{{ errorLine(store.viewError) }}</p>
      <template #actions>
        <Button variant="outline" size="xs" @click="store.reloadView()">
          <RotateCw class="h-3 w-3" />
          {{ t('slackThread.banner.retry') }}
        </Button>
      </template>
    </Banner>

    <div class="flex min-h-0 flex-1">
      <SlackSidebar
        v-model:search="search"
        v-model:project="projectFilter"
        v-model:link="linkFilter"
        v-model:source="sourceFilter"
        :sources="sources"
        :add-actions="adds"
        :threads="visibleThreads"
        :empty-store="emptyStore"
        :selected-id="store.selectedId"
        :progress="store.progress"
        :project-options="projectOptions"
        :error="store.error ? errorLine(store.error) : null"
        :pinned="!!floating?.pinned.value"
        :hide-pin="!floating"
        :reloading="reloading"
        @select="select"
        @add="onAdd"
        @retry="store.fetchList(appliedSearch)"
        @submit="applySearch"
        @toggle-pin="floating?.togglePin()"
        @reload="reloadAll"
      />

      <SlackThreadPane
        v-if="view"
        :view="view"
        :links="store.links"
        :progress="progress"
        :show-original="showOriginal"
        :new-count="openedNewCount"
        :renaming="renaming"
        :refreshing="refreshing"
        :copied-id="copiedId"
        @start-rename="renaming = true"
        @commit-rename="commitRename"
        @cancel-rename="renaming = false"
        @toggle-original="toggleShowOriginal"
        @refresh="refreshThread()"
        @retranslate="refreshThread(true)"
        @set-translate="setTranslate"
        @retry-failed="retryFailed"
        @open-in-slack="openInSlack"
        @open-mcp="openMcp"
        @open-run="openRun"
        @unlink-run="unlinkRun"
        @link-run="linkSession"
        @new-session="newSession"
        @copy-id="copyId"
        @delete="removeThread"
        @set-project="onProjectChange"
      />
      <EmptyState
        v-else
        :icon="Slack"
        class="min-w-0 flex-1"
        :hint="store.selectedId && store.viewError ? undefined : store.selectedId ? t('common.loading') : t('slackThread.noSelection')"
      >
        <Banner v-if="store.selectedId && store.viewError" tone="destructive" live class="max-w-sm">
          {{ errorLine(store.viewError) }}
          <template #actions>
            <Button variant="outline" size="xs" @click="store.reloadView()">
              <RotateCw class="h-3 w-3" />
              {{ t('slackThread.banner.retry') }}
            </Button>
          </template>
        </Banner>
      </EmptyState>
    </div>

    <SlackAddDialog
      :open="addOpen"
      :default-project-id="addProjectId"
      @close="addOpen = false"
      @added="onAdded"
      @open-mcp="openMcp"
    />
    <Modal :open="tgOpen" :title="t('slackThread.telegram.import')" size="md" @close="tgOpen = false">
      <TelegramImportPanel v-if="tgOpen" :project-id="addProjectId" :preselect="tgChat" @done="onImported" />
    </Modal>
    <Modal :open="tgBotOpen" :title="t('slackThread.telegram.fromBot')" size="md" @close="tgBotOpen = false">
      <TelegramBotThreadAdd v-if="tgBotOpen" :project-id="addProjectId" @added="onAdded" />
    </Modal>
  </div>
</template>
