<script setup lang="ts">
// Settings › Connections › MCP (V3-51; was the `/mcp` screen): MCP servers, Notes-style master-detail:
//
//   ┌ sidebar: search · import · refresh   │ detail: name / transport · enabled │
//   │ + New ▾ (by hand / with AI)          │ · added           [Test][Save][⋯]  │
//   │ Built-in · stdio · http · sse ·      │ General / Process+Environment or   │
//   │ Recommended folders                  │ Endpoint+Headers                   │
//   └──────────────────────────────────────┴────────────────────────────────────┘
//
// Two tabs (MX-02): "Managed" — the built-in native servers and the user's
// reviewed servers, in folders by transport (it decides the whole shape of a
// server's config, process + env vs. URL + headers, and Codex support: sse is
// Claude-only) — and "Suggestions": servers found on this machine outside
// Puppeteer (local only; global, then each project's own), servers an agent
// proposed, and the catalog. The type
// dropdown narrows either tab. Built-ins, catalog entries and found servers have
// a read-only pane; so do managed claude.ai connectors (only their switch).
// Importing a found server turns it on app-wide; a run still needs its project
// to switch it on, so the import lands in Managed with a hint saying so. A
// managed copy whose source changed since shows it there, with Sync (MX-06).
//
// Selection lives in the URL (`/settings/mcp?id=` a server or a `builtin:` /
// `catalog:` / `found:` row, `?new=1` a blank draft, `?tab=suggested` the tab,
// `?server=<name>` a found row by name)
// — never anything secret. In the Settings window (no route of the app) it is
// kept in memory only.
// Narrow (one column): the list, or the open server with a "back to the list" bar.
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { useElementSize } from '@vueuse/core'
import { invoke } from '@/lib/tauri'
import { open, save } from '@tauri-apps/plugin-dialog'
import { ChevronLeft, Import, Server, Upload, RefreshCw } from 'lucide-vue-next'
import { AppSelect, Button } from '@/components/ui'
import ListDetailSidebar from '@/components/listDetail/ListDetailSidebar.vue'
import DetailEmpty from '@/components/listDetail/DetailEmpty.vue'
import McpServerDetail from '@/components/mcp/McpServerDetail.vue'
import McpInfoDetail from '@/components/mcp/McpInfoDetail.vue'
import McpAiAddDialog from '@/components/mcp/McpAiAddDialog.vue'
import McpNewMenu from '@/components/mcp/McpNewMenu.vue'
import McpConnectorDetail from '@/components/mcp/McpConnectorDetail.vue'
import McpFoundDetail from '@/components/settings/McpFoundDetail.vue'
import McpSuggestionsOverview from '@/components/settings/McpSuggestionsOverview.vue'
import McpSyncNotice from '@/components/settings/McpSyncNotice.vue'
import ConfigImportDialog from '@/components/import/ConfigImportDialog.vue'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useTrashToast } from '@/composables/useTrashToast'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import { deleteWithImpact } from '@/lib/accountDelete'
import { isFormServer, useMcpServersStore, type FormMcpServer, type McpServer, type PastedServer } from '@/stores/mcpServers'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useFeaturesStore } from '@/stores/features'
import { useMcpDiscoveryStore } from '@/stores/mcpDiscovery'
import { useProjectsStore } from '@/stores/projects'
import { backendErrorMessage } from '@/lib/backendError'
import { settingsLocation } from '@/lib/settingsSections'
import { IMPORT_FEATURE } from '@/lib/configImport'
import {
  FOUND_PREFIX,
  LEGACY_GLOBAL_ID,
  changedCopies,
  goneCopies,
  findFoundRow,
  foundIdOf,
  foundRows,
  groupSuggestions,
  rowTab,
  selectionQuery,
  suggestionCount,
  tabFromQuery,
  type McpTab,
} from '@/lib/mcpSuggestions'
import {
  BUILTIN_PREFIX,
  MCP_CATALOG,
  availableCatalog,
  builtinRow,
  catalogRow,
  copyName,
  duplicateForm,
  formFromPasted,
  formFromServer,
  groupMcpRows,
  mcpRowType,
  MCP_TYPES,
  GROUP_CATALOG,
  matchesMcpRow,
  serverRow,
  type BuiltinInfo,
  type CatalogEntry,
  type McpForm,
  type McpRow,
} from '@/lib/mcpRows'

const props = defineProps<{
  /** In the Settings window: no URL to keep the selection in. */
  windowed?: boolean
  /** Windowed only: the server (or the add form) a link asked for, in place of `?id=` / `?new=1`. */
  selection?: { id: string | null; isNew: boolean } | null
}>()
const emit = defineEmits<{
  /** A built-in row's "settings" button: the section (`google`) the host opens. */
  'open-section': [section: string]
}>()

const MCP_PATH = settingsLocation({ section: 'mcp' }).path
/** Below this width the list and the detail do not fit side by side (900px window). */
const NARROW_BELOW = 760

const root = ref<HTMLElement | null>(null)
const { width } = useElementSize(root)
const narrow = computed(() => width.value > 0 && width.value < NARROW_BELOW)

const route = useRoute()
const router = useRouter()
const store = useMcpServersStore()
const appSettings = useAppSettingsStore()
const { confirm } = useConfirm()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { movedToTrash } = useTrashToast()
const { confirmImpact } = useImpactConfirm()
const { t } = useI18n()

const deletingId = ref<string | null>(null)
const togglingId = ref<string | null>(null)
const importing = ref(false)
const addingName = ref<string | null>(null)

// ── Built-in native servers ─────────────────────────────────────────────────

// Built-in servers are injected at run launch (not stored servers): switched
// on/off app-wide here (`mcp_builtin_<name>_enabled`) and per project in the
// project's MCP tab — never deleted.
function builtinOn(name: string): boolean {
  const key = `mcp_builtin_${name}_enabled` as 'mcp_builtin_puppeteer_enabled' | 'mcp_builtin_google_enabled'
  return appSettings.settings?.[key] !== 'false'
}

// Settings → Features writes the Puppeteer switch too (prop
// `library.builtin_mcp_puppeteer`): re-read the settings when the tree changes.
const features = useFeaturesStore()
watch(() => features.tree, () => {
  if (appSettings.loaded) appSettings.refresh().catch(() => {})
})

// Import from other AI tools (UX-56): reads this machine's tool configs.
const canImportTools = computed(() => features.isOn(IMPORT_FEATURE))
const importToolsOpen = ref(false)

// The Google-backed built-in is injected at run launch only when an OAuth client
// is configured AND at least one account is connected (mirrors the backend
// `with_builtin_google` gate). Fetch that status so its row reflects it.
const googleAccountCount = ref(0)
const googleHasClient = ref(false)
async function loadGoogleStatus() {
  try {
    const accounts = await invoke<unknown[]>('list_google_accounts')
    googleAccountCount.value = Array.isArray(accounts) ? accounts.length : 0
    googleHasClient.value = (await invoke<{ has_client: boolean }>('google_client_status')).has_client
  } catch {
    googleAccountCount.value = 0
    googleHasClient.value = false
  }
}

interface Builtin extends BuiltinInfo {
  description: string
  purpose: string
  status: string
  enabled: boolean
  /** Settings section that sets it up (accounts), if any. */
  section?: string
  toolGroups?: string[]
}

/**
 * Tool groups of the `puppeteer` server. `features`: the props that switch the group
 * off (backend `PUPPETEER_TOOL_GROUPS`), listed while any of them is on; none = core.
 */
const PUPPETEER_TOOL_GROUPS: { label: string; features?: string[] }[] = [
  { label: '📝 notes_list / read / search / create / update / append / set_project / reorder / delete', features: ['productivity.notes'] },
  { label: '🧠 sessions_recent / search / read', features: ['sessions.cross_session_search'] },
  { label: '📁 project_info / projects_list / projects_create / repos_list / repos_add / repos_remove / file_tree' },
  { label: '🔀 git_status / git_diff / git_accounts_list' },
  { label: '🖥️ vps_list / vps_run', features: ['infra_access.vps'] },
  { label: '☁️ cloud_accounts_list', features: ['infra_access.aws', 'infra_access.azure'] },
  { label: '🧩 skills_list / read / create / update / delete / list_files / read_file / write_file / delete_file' },
  { label: '📏 rules_list / read / create / update / delete' },
  { label: '💬 slack_threads_list / read / search / rename / set_project / delete', features: ['integrations.slack', 'integrations.discord', 'integrations.telegram'] },
  { label: '🗓️ schedule_propose', features: ['orchestration.schedules'] },
  { label: '🚀 dev_server_list / start / logs / stop', features: ['orchestration.dev_servers'] },
  { label: '🔎 code_index', features: ['library.code_index'] },
  { label: '📥 pr_inbox_list / pr_review_history / mentions_list', features: ['code_hosting.pr_inbox'] },
]

const builtins = computed<Builtin[]>(() => {
  const puppeteerOn = builtinOn('puppeteer')
  const puppeteer: Builtin = {
    name: 'puppeteer',
    tools: 'mcp__puppeteer__*',
    tone: puppeteerOn ? 'success' : 'neutral',
    status: puppeteerOn ? t('mcp.list.builtin.active') : t('mcp.list.builtin.disabled'),
    description: t('mcp.list.builtin.description', { tools: 'mcp__puppeteer__*' }),
    purpose: t('mcp.list.builtin.purpose'),
    enabled: puppeteerOn,
    toolGroups: PUPPETEER_TOOL_GROUPS.filter((g) => !g.features || g.features.some((f) => features.isOn(f))).map((g) => g.label),
  }
  const googleOn = builtinOn('google')
  const googleState = !googleOn ? 'disabled' : !googleHasClient.value ? 'needsClient' : googleAccountCount.value === 0 ? 'noAccount' : 'active'
  const google: Builtin = {
    name: 'google',
    tools: 'mcp__google__*',
    tone: googleState === 'active' ? 'success' : googleState === 'disabled' ? 'neutral' : 'warning',
    status: t(`mcp.list.builtin.${googleState}`),
    description: t('mcp.list.builtin.googleDescription', { tools: 'mcp__google__*' }),
    purpose: t('mcp.list.builtin.googlePurpose'),
    enabled: googleOn,
    // Settings hides the Google section while `integrations.google` is off.
    section: features.isOn('integrations.google') ? 'google' : undefined,
  }
  return [puppeteer, google]
})

// ── Sidebar rows ────────────────────────────────────────────────────────────

const search = ref('')
/** '' = all types, else a folder key (see mcpRowType). */
const typeFilter = ref('')

const typeOptions = computed(() => [
  { value: '', label: t('mcp.list.allTypes') },
  ...MCP_TYPES.map((type) => ({ value: type, label: typeLabel(type) })),
])

function typeLabel(type: string): string {
  if (type === GROUP_CATALOG) return t('mcp.suggestions.groups.library')
  return t(`mcp.list.groups.${type}`)
}

const catalog = computed(() => availableCatalog(MCP_CATALOG, store.items))

// Servers found outside Puppeteer (Suggestions › Found on this machine).
const discovery = useMcpDiscoveryStore()
const discoveryView = computed(() => discovery.viewOf(null))
/** The found rows are known (or failed to load): a `found:` selection can be judged. */
const foundSettled = computed(() => !!discoveryView.value || !!discovery.errors[''])
/** Global rows, then every project's own (Settings' view lists both). */
const found = computed(() => (discoveryView.value ? [...discoveryView.value.global, ...discoveryView.value.project] : []))
/** Managed copies whose source changed since the import. */
const changed = computed(() => changedCopies(found.value))
/** Managed copies whose source file is gone. */
const gone = computed(() => goneCopies(discoveryView.value))
const projects = useProjectsStore()
function projectName(id: string | null): string {
  return (id && projects.projects.find((p) => p.id === id)?.name) || id || ''
}

const allRows = computed<McpRow[]>(() => [
  ...builtins.value.map((b) => builtinRow(b, b.description)),
  ...store.items.map(serverRow),
  ...foundRows(found.value, t('mcp.discovery.globalProfile')),
  ...catalog.value.map(catalogRow),
])

const tab = ref<McpTab>('managed')
const suggestions = computed(() => suggestionCount(found.value, store.items))
const tabOptions = computed(() => [
  { value: 'managed', label: t('mcp.tabs.managed') },
  { value: 'suggested', label: suggestions.value > 0 ? t('mcp.tabs.suggestedCount', { count: suggestions.value }) : t('mcp.tabs.suggested') },
])

const groups = computed(() => {
  const rows = allRows.value.filter((r) =>
    rowTab(r) === tab.value
    && (!typeFilter.value || mcpRowType(r) === typeFilter.value)
    && matchesMcpRow(r, search.value))
  return tab.value === 'managed'
    ? groupMcpRows(rows, { builtin: t('mcp.list.groups.builtin'), transport: (tr) => t(`mcp.list.groups.${tr}`) })
    : groupSuggestions(rows, {
      machine: t('mcp.suggestions.groups.machine'),
      project: (id) => t('mcp.suggestions.groups.project', { project: projectName(id) }),
      agent: t('mcp.suggestions.groups.agent'),
      library: t('mcp.suggestions.groups.library'),
    })
})

// The MCP list is global (not project-scoped). Codex supports stdio and
// streamable HTTP; legacy SSE remains Claude-only.
const defaultIsCodex = computed(() => appSettings.settings?.default_engine === 'codex')

// ── Selection (URL query) ───────────────────────────────────────────────────

const selectedId = ref<string | null>(null)
const isNew = ref(false)
/** Bumped by "+ New" so a fresh draft remounts the pane. */
const draftKey = ref(0)
/** A draft's prefill (Duplicate); kept in memory, never in the URL. */
const draftSeed = ref<McpForm | null>(null)
const detailRef = ref<InstanceType<typeof McpServerDetail> | null>(null)

function queryToString(q: { id: string | null; isNew: boolean }): string {
  return q.isNew ? 'new' : q.id ?? ''
}

/** Puts the selection in the URL; the refs change first so the watcher below sees no news. */
function setSelection(id: string | null, draft = false) {
  selectedId.value = draft ? null : id
  isNew.value = draft
  // A draft is a server of Managed; a known row shows in its own tab.
  const row = id && !draft ? allRows.value.find((r) => r.id === id) : null
  if (draft) tab.value = 'managed'
  else if (row) tab.value = rowTab(row)
  if (!draft) draftSeed.value = null
  if (props.windowed) return
  router.replace({ path: MCP_PATH, query: selectionQuery({ tab: tab.value, id, isNew: draft }) }).catch(() => {})
}

function restoreQuery() {
  if (props.windowed) return
  router
    .replace({ path: MCP_PATH, query: selectionQuery({ tab: tab.value, id: selectedId.value, isNew: isNew.value }) })
    .catch(() => {})
}

// A link naming a server (a session's blocked notice, `?server=`): open its found
// row once the scan is in, else search for the name.
const pendingServer = ref<string | null>(null)
watch([pendingServer, foundSettled, found], () => {
  const name = pendingServer.value
  if (!name || !foundSettled.value) return
  pendingServer.value = null
  const row = findFoundRow(found.value, name)
  if (row) {
    setSelection(FOUND_PREFIX + row.id)
    return
  }
  search.value = name
  restoreQuery()
})

// Only this section's own query drives the selection. A bare /settings/mcp (the
// nav item) restores the current one; `?tab=` alone opens that tab with nothing
// selected, `?server=` Suggestions on that server; a different ?id= / ?new=1 from outside (e.g. an old editor URL)
// asks first when there are unsaved edits. The old pinned "Global connections"
// id opens Suggestions.
watch(
  () => [route?.name, route?.params.section, route?.query.id, route?.query.new, route?.query.tab, route?.query.server],
  async () => {
    if (props.windowed || route.name !== 'settings-section' || route.params.section !== 'mcp') return
    const legacy = route.query.id === LEGACY_GLOBAL_ID
    const id = !legacy && typeof route.query.id === 'string' && route.query.id ? route.query.id : null
    const askedServer = typeof route.query.server === 'string' && route.query.server ? route.query.server : null
    const askedTab = legacy || askedServer ? 'suggested' : tabFromQuery(route.query.tab)
    const incoming = { id, isNew: !id && route.query.new === '1' }
    const current = { id: selectedId.value, isNew: isNew.value }
    if (!incoming.id && !incoming.isNew) {
      if (askedServer || (askedTab && askedTab !== tab.value)) {
        if (!(await confirmDiscard())) {
          restoreQuery()
          return
        }
        tab.value = askedTab ?? tab.value
        selectedId.value = null
        isNew.value = false
        draftSeed.value = null
        if (askedServer) pendingServer.value = askedServer
        else restoreQuery()
        return
      }
      if (current.id || current.isNew || legacy) restoreQuery()
      return
    }
    if (queryToString(incoming) === queryToString(current)) return
    if (!(await confirmDiscard())) {
      restoreQuery()
      return
    }
    if (incoming.isNew) draftKey.value++
    tab.value = incoming.isNew ? 'managed' : askedTab ?? tab.value
    selectedId.value = incoming.id
    isNew.value = incoming.isNew
    if (!incoming.isNew) draftSeed.value = null
  },
  { immediate: true },
)

// The Settings window has no URL: a link's selection (Channels › "Open MCP server") comes as a prop.
watch(
  () => props.selection,
  async (sel) => {
    if (!props.windowed || !sel || (!sel.id && !sel.isNew)) return
    const incoming = { id: sel.isNew ? null : sel.id, isNew: sel.isNew }
    if (queryToString(incoming) === queryToString({ id: selectedId.value, isNew: isNew.value })) return
    if (!(await confirmDiscard())) return
    if (incoming.isNew) draftKey.value++
    if (incoming.isNew) tab.value = 'managed'
    selectedId.value = incoming.id
    isNew.value = incoming.isNew
    if (!incoming.isNew) draftSeed.value = null
  },
  { immediate: true },
)

/** Narrow: the detail replaces the list once something is open (or a draft). */
const showDetail = computed(() => isNew.value || !!selectedRow.value)
const selectedItem = computed(() => store.items.find((s) => s.id === selectedId.value) ?? null)
const selectedServer = computed(() => (selectedItem.value && isFormServer(selectedItem.value) ? selectedItem.value : null))
/** A claude.ai connector: its own read-only pane. */
const selectedConnector = computed(() => (selectedItem.value && !isFormServer(selectedItem.value) ? selectedItem.value : null))
const selectedRow = computed(() => allRows.value.find((r) => r.id === selectedId.value) ?? null)
const selectedFound = computed(() => {
  const id = foundIdOf(selectedId.value)
  return id ? found.value.find((r) => r.id === id) ?? null : null
})
const selectedEntry = computed(() =>
  selectedRow.value?.kind === 'catalog' ? MCP_CATALOG.find((c) => c.name === selectedRow.value?.name) ?? null : null,
)
const selectedBuiltin = computed(() =>
  selectedRow.value?.kind === 'builtin' ? builtins.value.find((b) => b.name === selectedRow.value?.name) ?? null : null,
)

/** Leaving unsaved edits takes a confirm; true = go ahead. */
async function confirmDiscard(): Promise<boolean> {
  if (!detailRef.value?.dirty) return true
  return confirm({
    title: t('mcp.detail.confirmDiscard.title'),
    message: t('mcp.detail.confirmDiscard.message'),
    confirmLabel: t('mcp.detail.confirmDiscard.confirm'),
  })
}

async function select(id: string) {
  if (id === selectedId.value && !isNew.value) return
  if (!(await confirmDiscard())) return
  setSelection(id)
}

async function switchTab(value: string) {
  const next = tabFromQuery(value)
  if (!next || next === tab.value) return
  if (!(await confirmDiscard())) return
  tab.value = next
  setSelection(null)
}

// A row opened from elsewhere (a link, a reviewed proposal saved into Managed) shows in its own tab.
watch(selectedRow, (row) => {
  if (!row || rowTab(row) === tab.value) return
  tab.value = rowTab(row)
  restoreQuery()
})

/** Opens a blank (or prefilled) draft; false = the user kept their edits. */
async function startNew(seed: McpForm | null = null): Promise<boolean> {
  if (!(await confirmDiscard())) return false
  draftKey.value++
  setSelection(null, true)
  draftSeed.value = seed
  return true
}

// The selected row vanished (deleted elsewhere, or a catalog entry got added
// under the same name): clear the selection once the store has settled.
watch(
  () => [store.loading, foundSettled.value, allRows.value] as const,
  ([loading, settled]) => {
    if (loading || !settled || !selectedId.value) return
    if (!selectedRow.value) setSelection(null)
  },
)

// ── Data ────────────────────────────────────────────────────────────────────

function refresh() {
  void store.fetchServers()
  void loadGoogleStatus()
  if (tab.value === 'suggested') void discovery.reload(null)
}

onMounted(() => {
  store.fetchServers()
  appSettings.ensureLoaded()
  loadGoogleStatus()
  void discovery.watch(null)
  // Names the "Found in <project>" folders (the Settings window has not loaded them).
  if (projects.projects.length === 0) void projects.fetchProjects()
})
onUnmounted(() => {
  discovery.unwatch(null)
})

// ── Actions ─────────────────────────────────────────────────────────────────

async function handleImport() {
  const selected = await open({
    multiple: false,
    filters: [{ name: 'MCP Server', extensions: ['json'] }],
  })
  if (!selected) return
  importing.value = true
  try {
    const { server, empty_value_keys: emptyKeys } = await store.importServer(selected as string)
    if (emptyKeys.length) toast.info(t('mcp.list.toast.importedNeedsValues', { keys: emptyKeys.join(', ') }), 8000)
    else toast.success(t('mcp.list.toast.imported'))
    void select(server.id)
  } catch (e) {
    toastError(e, { summary: t('mcp.list.toast.importFailed') })
  } finally {
    importing.value = false
  }
}

async function handleExport(server: McpServer, includeSecrets: boolean) {
  const destPath = await save({
    defaultPath: `${server.name}.json`,
    filters: [{ name: 'JSON', extensions: ['json'] }],
  })
  if (!destPath) return
  try {
    await store.exportServer(server.id, destPath, includeSecrets)
    toast.success(t('mcp.list.toast.exported'))
  } catch (e) {
    toastError(e, { summary: t('mcp.list.toast.exportFailed') })
  }
}

// It goes to the Trash with an Undo. Only unsaved edits of the open server ask, and the
// projects / sessions it would be unlinked from (the Undo does not link them again).
async function handleDelete(server: McpServer) {
  if (selectedId.value === server.id && !(await confirmDiscard())) return
  deletingId.value = server.id
  try {
    const outcome = await deleteWithImpact({
      confirmImpact,
      preview: () => store.previewDelete(server.id),
      apply: (fp) => store.deleteServer(server.id, fp),
      opLabel: t('mcp.impact.deleteOp'),
    })
    // The dialog toasts a failure itself.
    if (outcome !== 'deleted') return
    if (selectedId.value === server.id) setSelection(null)
    movedToTrash(server.name, () => store.restoreServer(server.id))
  } catch (e) {
    toastError(e, { summary: t('mcp.list.toast.deleteFailed') })
  } finally {
    deletingId.value = null
  }
}

// A coded refusal (e.g. the name is held by a server in the Trash) reads as its own
// translated sentence, not a summary over the raw code; anything else keeps the summary.
function saveFailedToast(e: unknown, summary: string) {
  const coded = backendErrorMessage(e, t)
  toastError(e, coded ? { fallback: coded } : { summary })
}

// Toggling `enabled` re-uses update. Secret rows are sent as key-only entries
// (value omitted) so the backend keeps the stored VALUEs untouched.
async function handleToggleEnabled(server: FormMcpServer) {
  togglingId.value = server.id
  try {
    if (server.enabled) {
      // Switching off rewrites no project or session choice; the dialog lists who keeps one.
      const r = await confirmImpact({
        preview: () => store.previewDisable(server.id),
        apply: (fp) => store.disableServer(server.id, fp),
        opLabel: t('mcp.impact.disableOp'),
      })
      if (r.status === 'applied') toast.success(t('mcp.list.toast.disabled'))
      if (r.status !== 'empty') return
    }
    await store.updateServer({
      id: server.id,
      name: server.name,
      description: server.description,
      transport: server.transport,
      command: server.command,
      args: server.args,
      url: server.url,
      env: server.env_keys.map(key => ({ key })),
      headers: server.header_keys.map(key => ({ key })),
      enabled: !server.enabled,
    })
    toast.success(server.enabled ? t('mcp.list.toast.disabled') : t('mcp.list.toast.enabled'))
  } catch (e) {
    saveFailedToast(e, t('mcp.list.toast.toggleFailed'))
  } finally {
    togglingId.value = null
  }
}

function handleDuplicate(server: FormMcpServer) {
  const seed = duplicateForm(formFromServer(server), copyName(server.name, store.items.map((s) => s.name)))
  void startNew(seed).then((opened) => {
    if (opened && (server.env_keys.length || server.header_keys.length)) toast.info(t('mcp.detail.duplicated'))
  })
}

const aiAddOpen = ref(false)

// "Add with AI": the picked server opens as a prefilled draft, finished and saved in the pane.
function openPasted(server: PastedServer, byAi: boolean) {
  const seed = formFromPasted(server, store.items.map((s) => s.name))
  void startNew(seed).then((opened) => {
    if (opened) toast.info(t(byAi ? 'mcp.aiAdd.draftByAi' : 'mcp.aiAdd.draftReady'))
  })
}

// One-click add from the catalog: a stub with empty secret values, selected
// right away so the user finishes it in the detail pane.
async function addFromCatalog(item: CatalogEntry) {
  addingName.value = item.name
  try {
    const server = await store.createServer({
      name: item.name,
      description: item.description,
      transport: item.transport,
      command: item.command ?? null,
      args: item.args ?? [],
      url: item.url ?? null,
      env: (item.env ?? []).map(key => ({ key, value: '' })),
      headers: [],
      enabled: true,
    })
    toast.success(t('mcp.list.toast.added', { name: item.name }))
    void select(server.id)
  } catch (e) {
    saveFailedToast(e, t('mcp.list.toast.addFailed'))
  } finally {
    addingName.value = null
  }
}

function openSettings(row: McpRow) {
  const section = builtins.value.find((b) => b.name === row.name)?.section
  if (section) emit('open-section', section)
}

async function handleToggleBuiltin(b: Builtin) {
  togglingId.value = BUILTIN_PREFIX + b.name
  try {
    await store.setBuiltinEnabled(b.name, !b.enabled)
    await appSettings.refresh()
    toast.success(b.enabled ? t('mcp.list.toast.disabled') : t('mcp.list.toast.enabled'))
  } catch (e) {
    toastError(e, { summary: t('mcp.list.toast.toggleFailed') })
  } finally {
    togglingId.value = null
  }
}

/** Narrow: back from a server to the list. */
async function backToList() {
  if (!(await confirmDiscard())) return
  setSelection(null)
}

defineExpose({ mayDiscard: confirmDiscard, hasUnsaved: () => !!detailRef.value?.dirty })

function onSaved(id: string) {
  if (id !== selectedId.value) setSelection(id)
}

/** An imported server is on app-wide and sits in Managed; each project still switches it on. */
function onImported(serverId: string) {
  setSelection(serverId)
  toast.success(t('mcp.suggestions.imported'))
}

/** Status dot of a row: on, off, or a built-in that needs setup. */
function dotClass(row: McpRow): string {
  if (row.tone === 'warning') return 'bg-warning'
  if (row.kind === 'catalog' || row.kind === 'found') return 'bg-transparent border border-muted-foreground/40'
  return row.enabled ? 'bg-success' : 'bg-muted-foreground/40'
}
</script>

<template>
  <div ref="root" class="flex h-full min-h-0" data-settings-id="mcp-servers">
    <ListDetailSidebar
      v-show="!narrow || !showDetail"
      :class="narrow && '!w-full border-r-0'"
      :resizable="!narrow"
      v-model:search="search"
      :groups="groups"
      :selected-id="isNew ? null : selectedId"
      collapse-key="mcp.collapsed"
      :search-placeholder="t('mcp.list.searchPlaceholder')"
      :loading="store.loading"
      :error="store.error"
      :flat-when-single="false"
      :filters="tabOptions"
      :filter="tab"
      @update:filter="switchTab"
      @select="select"
      @retry="refresh"
    >

      <template #toolbar>
        <Button
          variant="outline"
          size="icon"
          class="shrink-0"
          :disabled="importing"
          :title="importing ? t('mcp.list.importing') : t('mcp.list.import')"
          :aria-label="t('mcp.list.import')"
          @click="handleImport"
        >
          <Upload class="h-3.5 w-3.5" />
        </Button>
        <Button
          v-if="canImportTools"
          variant="outline"
          size="icon"
          class="shrink-0"
          :title="t('configImport.title')"
          :aria-label="t('configImport.title')"
          @click="importToolsOpen = true"
        >
          <Import class="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="outline"
          size="icon"
          class="shrink-0"
          :disabled="store.loading"
          :title="t('common.refresh')"
          :aria-label="t('common.refresh')"
          @click="refresh"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': store.loading }" />
        </Button>
      </template>

      <template #controls>
        <AppSelect v-model="typeFilter" :options="typeOptions" :title="t('mcp.list.filterByType')" />
      </template>

      <template #add>
        <McpNewMenu @manual="startNew()" @ai="aiAddOpen = true" />
      </template>

      <template #row="{ row }">
        <span class="flex min-w-0 items-center gap-1.5">
          <span class="h-1.5 w-1.5 shrink-0 rounded-full" :class="dotClass(row)" />
          <span
            class="min-w-0 flex-1 truncate font-mono text-sm font-medium leading-snug"
            :class="((row.kind === 'server' && !row.enabled) || (row.kind === 'builtin' && row.tone === 'neutral')) && 'text-muted-foreground'"
          >
            {{ row.name }}
          </span>
        </span>
        <span class="mt-1 truncate pl-3 font-mono text-2xs text-muted-foreground" :title="row.line">
          {{ row.line || '—' }}
        </span>
        <span
          v-if="(row.transport === 'sse' && defaultIsCodex) || ((row.kind === 'catalog' || row.kind === 'found') && row.transport) || changed.has(row.id) || gone.has(row.id)"
          class="mt-1 flex min-w-0 flex-wrap items-center gap-1 pl-3"
        >
          <span
            v-if="row.transport === 'sse' && defaultIsCodex"
            class="shrink-0 rounded bg-warning/15 px-1 text-2xs font-semibold text-warning"
            :title="t('mcp.list.claudeOnlyTitle')"
          >
            {{ t('mcp.list.claudeOnly') }}
          </span>
          <span
            v-if="changed.has(row.id)"
            class="shrink-0 rounded bg-warning/15 px-1 text-2xs font-semibold text-warning"
            :title="t('mcp.discovery.changedNotice')"
          >
            {{ t('mcp.discovery.state.changed') }}
          </span>
          <span
            v-if="gone.has(row.id)"
            class="shrink-0 rounded bg-warning/15 px-1 text-2xs font-semibold text-warning"
            :title="t('mcp.discovery.goneNotice', { origin: gone.get(row.id)?.originLabel ?? '' })"
          >
            {{ t('mcp.discovery.state.gone') }}
          </span>
          <span
            v-if="(row.kind === 'catalog' || row.kind === 'found') && row.transport"
            class="shrink-0 rounded bg-muted px-1 text-2xs font-semibold uppercase tracking-wide text-muted-foreground"
          >
            {{ row.transport }}
          </span>
        </span>
      </template>
    </ListDetailSidebar>

    <div v-show="!narrow || showDetail" class="flex min-h-0 min-w-0 flex-1 flex-col">
      <div v-if="narrow" class="flex shrink-0 items-center border-b border-border/60 px-3 py-1.5">
        <Button variant="ghost" size="sm" @click="backToList">
          <ChevronLeft class="h-3.5 w-3.5" />
          {{ t('mcp.list.backToList') }}
        </Button>
      </div>
      <McpSyncNotice
        v-if="!isNew && selectedServer && changed.has(selectedServer.id)"
        :server-id="selectedServer.id"
        :dirty="!!detailRef?.dirty"
      />
      <McpServerDetail
        v-if="isNew"
        :key="`new-${draftKey}`"
        ref="detailRef"
        :server="null"
        :seed="draftSeed"
        :default-is-codex="defaultIsCodex"
        :compact="narrow"
        :toggling="false"
        @saved="onSaved"
      />
      <McpFoundDetail
        v-else-if="selectedFound"
        :key="selectedFound.id"
        :row="selectedFound"
        :profiles="discoveryView?.profiles ?? []"
        :project-name="selectedFound.scope === 'project' ? projectName(selectedFound.projectId) : ''"
        @imported="onImported"
      />
      <McpServerDetail
        v-else-if="selectedServer"
        :key="selectedServer.id"
        ref="detailRef"
        :server="selectedServer"
        :default-is-codex="defaultIsCodex"
        :compact="narrow"
        :toggling="togglingId === selectedServer.id"
        @saved="onSaved"
        @toggle-enabled="handleToggleEnabled(selectedServer)"
        @export="handleExport(selectedServer, $event)"
        @duplicate="handleDuplicate(selectedServer)"
        @delete="handleDelete(selectedServer)"
      />
      <McpConnectorDetail
        v-else-if="selectedConnector"
        :key="selectedConnector.id"
        :server="selectedConnector"
        @delete="handleDelete(selectedConnector)"
      />
      <McpInfoDetail
        v-else-if="selectedRow && (selectedRow.kind === 'builtin' || selectedRow.kind === 'catalog')"
        :key="selectedRow.id"
        :row="selectedRow"
        :entry="selectedEntry"
        :status-label="selectedBuiltin?.status ?? ''"
        :enabled="selectedBuiltin?.enabled"
        :toggling="togglingId === selectedRow.id"
        :configurable="!!selectedBuiltin?.section"
        :tool-groups="selectedBuiltin?.toolGroups"
        :purpose="selectedBuiltin?.purpose"
        :adding="addingName === selectedRow.name"
        @add="selectedEntry && addFromCatalog(selectedEntry)"
        @settings="openSettings(selectedRow)"
        @toggle="selectedBuiltin && handleToggleBuiltin(selectedBuiltin)"
      />
      <McpSuggestionsOverview v-else-if="tab === 'suggested'" />
      <DetailEmpty
        v-else
        :icon="Server"
        :text="store.items.length === 0 && !store.loading && !store.error ? t('mcp.list.empty.title') : t('mcp.list.noSelection')"
      >
        <template v-if="store.items.length === 0 && !store.loading && !store.error">
          <p class="mx-auto mt-1 max-w-60 text-2xs text-muted-foreground">{{ t('mcp.list.empty.hint') }}</p>
          <div class="mt-4 flex justify-center">
            <McpNewMenu align="left" @manual="startNew()" @ai="aiAddOpen = true" />
          </div>
        </template>
      </DetailEmpty>

    </div>

    <McpAiAddDialog v-model:open="aiAddOpen" @pick="openPasted" />

    <ConfigImportDialog
      v-if="canImportTools"
      v-model:open="importToolsOpen"
      :dest="{ into: 'mcp' }"
      @imported="refresh"
    />
  </div>
</template>
