<script setup lang="ts">
// Library (UX-54): the skills, rules, commands and agents the CLIs
// read, straight from the disk (commands/library_disk.rs) — one engine's
// library (Claude or Codex) in Global or in one project, each listing and
// changing only what that engine reads there. Replaces the Skills, Rules, Agents,
// Commands and Import screens; listed, created from a template (V3-50), edited,
// deleted, duplicated from a project to Global, or imported from another AI
// tool as files into the tab's `.claude/` folders (UX-56), or the links
// Puppeteer made into its old library turned into files (UX-58). Each library
// also lists its Memory file (CLAUDE.md / AGENTS.md, UX-55), through memory_*
// because the file may not exist yet: opening it shows an empty editor, a save
// creates it. Hooks and plugins (LH) are what the engine's config files
// declare, listed beside the files and shown read-only (library_config_scan);
// a row's `id` stands in for the path.
//
// The place lives in the URL query (lib/libraryDisk `libraryQuery`), so a link
// can open a library or one file. A response for a library the screen has
// since left (`locationKey`) is dropped.
import { computed, onMounted, ref, watch } from 'vue'
import { useMediaQuery } from '@vueuse/core'
import { useI18n } from 'vue-i18n'
import { onBeforeRouteLeave, useRoute, useRouter } from 'vue-router'
import { AlertCircle, Import, Library, Unlink, RefreshCw } from 'lucide-vue-next'
import { AppSelect, Badge, Button, PageHeader, SegmentedControl } from '@/components/ui'
import ListDetailSidebar from '@/components/listDetail/ListDetailSidebar.vue'
import ListPaneResizer from '@/components/listDetail/ListPaneResizer.vue'
import { useListPaneWidth } from '@/composables/useListPaneWidth'
import { useDebouncedSearch } from '@/composables/useDebouncedSearch'
import DetailEmpty from '@/components/listDetail/DetailEmpty.vue'
import LibraryKindTabs from '@/components/library/LibraryKindTabs.vue'
import LibraryProjectList from '@/components/library/LibraryProjectList.vue'
import LibraryEntryDetail from '@/components/library/LibraryEntryDetail.vue'
import ConfigImportDialog from '@/components/import/ConfigImportDialog.vue'
import LibraryMaterializeDialog from '@/components/library/LibraryMaterializeDialog.vue'
import LibraryNewMenu from '@/components/library/LibraryNewMenu.vue'
import LibraryConfigDetail from '@/components/library/LibraryConfigDetail.vue'
import LibraryConfigRow from '@/components/library/LibraryConfigRow.vue'
import SkillProposals from '@/components/library/SkillProposals.vue'
import { backendErrorText } from '@/lib/backendError'
import { invoke } from '@/lib/tauri'
import { useConfirm } from '@/composables/useConfirm'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useToast } from '@/composables/useToast'
import { useCodexAccountsStore } from '@/stores/codexAccounts'
import { useProjectsStore } from '@/stores/projects'
import { useFeaturesStore } from '@/stores/features'
import { IMPORT_FEATURE, type ImportDest } from '@/lib/configImport'
import { selectedProjectId } from '@/lib/projectList'
import {
  CMD_LIBRARY_DELETE, CMD_LIBRARY_DUPLICATE, CMD_LIBRARY_SCAN, LIBRARY_ENGINES, deletesLink,
  isLibraryExists, libraryPlace, libraryQuery, locationArgs, memoryItem, memoryKindFor, memoryKindOf, rescansAfterSave,
  type DiskItem, type DiskRow, type LibraryEngine, type LibraryItemKind, type LibraryLocation, type LibraryPlace, type LibraryScope,
} from '@/lib/libraryDisk'
import {
  CMD_LIBRARY_CONFIG_SCAN, configRows, configScanErrorRows, isConfigKind, type ConfigItem, type ConfigRow,
} from '@/lib/libraryConfig'
import { LIBRARY_NARROW_QUERY, kindCounts, libraryKinds, pickTab, projectListCollapsed, tabRows } from '@/lib/libraryTabs'
import { CMD_MEMORY_READ, memoryTarget, type MemoryFile, type MemoryTarget } from '@/lib/memoryFiles'

defineOptions({ name: 'LibraryView' })

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const projectsStore = useProjectsStore()
/** A link naming only an item path needs the projects to tell whose item it is. */
const projectsReady = projectsStore.fetchProjects()
const { confirm } = useConfirm()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()

const codexAccounts = useCodexAccountsStore()
const HOST_CODEX = 'host'
const codexAccountId = ref<string | null>(null)
const accountOptions = computed(() => [
  ...codexAccounts.accounts.map((account) => ({ value: account.id, label: account.label, isDefault: account.is_default })),
  { value: HOST_CODEX, label: t('library.codexHost') },
])
const accountPick = computed(() => codexAccountId.value ?? HOST_CODEX)
const scope = ref<LibraryScope>('global')
const engine = ref<LibraryEngine>('claude')
const isCodexGlobal = computed(() => scope.value === 'global' && engine.value === 'codex')
watch(isCodexGlobal, (showing) => {
  if (showing && !codexAccounts.loaded && !codexAccounts.loading) void codexAccounts.fetch()
})
/** The project tab's pick; kept while on Global so coming back returns to it. */
const projectId = ref<string | null>(null)
const selectedPath = ref<string | null>(null)

const visibleProjects = computed(() => projectsStore.projects.filter((p) => !p.hidden))
/** The project whose items are listed: the picked one (a hidden one too, from a link), else the first. */
const activeProjectId = computed(() =>
  scope.value === 'project' ? selectedProjectId(projectsStore.projects, visibleProjects.value, projectId.value) : null,
)

const scopeOptions = computed(() => [
  { value: 'global' as const, label: t('library.tabGlobal') },
  { value: 'project' as const, label: t('library.tabProject') },
])
const engineOptions = computed(() => LIBRARY_ENGINES.map((e) => ({ value: e, label: t(`library.engine.${e}`) })))

/** The library shown: what every command takes with a path. */
const location = computed<LibraryLocation>(() => ({
  scope: scope.value, engine: engine.value, projectId: activeProjectId.value,
  codexAccountId: scope.value === 'global' && engine.value === 'codex' ? accountPick.value : null,
}))
/** Tells a response for the library on screen from one for a library left since. */
function keyOf(loc: LibraryLocation): string {
  return `${loc.engine}|${loc.scope}|${loc.projectId ?? ''}|${loc.codexAccountId ?? ''}`
}
const locationKey = computed(() => keyOf(location.value))

const LIBRARY_LIST_KEY = 'puppeteer.library.collapsed'
const COLLAPSED_KEY = 'puppeteer.library.projectsCollapsed'
const projectsCollapsed = ref(readCollapsed())

function readCollapsed(): boolean {
  try {
    return localStorage.getItem(COLLAPSED_KEY) === '1'
  } catch {
    return false
  }
}

// Under 1100px the column folds by itself; opening it by hand holds until the window crosses the mark.
const narrow = useMediaQuery(LIBRARY_NARROW_QUERY)
const listPane = useListPaneWidth(LIBRARY_LIST_KEY, 224)
const collapseOverride = ref<boolean | null>(null)
watch(narrow, () => (collapseOverride.value = null))
const projectListFolded = computed({
  get: () => projectListCollapsed(projectsCollapsed.value, narrow.value, collapseOverride.value),
  set: (v: boolean) => {
    if (narrow.value) collapseOverride.value = v
    else projectsCollapsed.value = v
  },
})

watch(projectsCollapsed, (v) => {
  try {
    localStorage.setItem(COLLAPSED_KEY, v ? '1' : '0')
  } catch {
    /* storage unavailable */
  }
})

// ── Items ───────────────────────────────────────────────────────────────────

const items = ref<DiskItem[]>([])
/** Hooks and plugins. */
const configItems = ref<ConfigItem[]>([])
const loading = ref(false)
const error = ref<string | null>(null)
const { typed: search, applied: appliedSearch, flush: applySearch } = useDebouncedSearch()
const kinds = computed(() => libraryKinds(engine.value, scope.value))
const kind = ref<LibraryItemKind>('skill')
/** Every row's kind and id, files and config alike: what the counts and the tab pick go by. */
const allEntries = computed(() => [...items.value, ...configItems.value.map((c) => ({ kind: c.kind, path: c.id }))])
const counts = computed(() => kindCounts(allEntries.value, kinds.value))
const rows = computed<(DiskRow | ConfigRow)[]>(() =>
  isConfigKind(kind.value) ? configRows(configItems.value, kind.value, appliedSearch.value) : tabRows(items.value, kind.value, appliedSearch.value),
)
// The selected file's kind opens first, then the tab in use while it has items (lib/libraryTabs).
watch([allEntries, selectedPath, kinds], () => {
  // Rows cleared for a new library's scan: keep the tab until its rows arrive.
  if (loading.value && allEntries.value.length === 0) return
  kind.value = pickTab(allEntries.value, kinds.value, selectedPath.value, kind.value)
}, { immediate: true })
// None while the first scan runs, so the list shows its skeleton rather than an empty tab.
const groups = computed(() =>
  (loading.value && allEntries.value.length === 0) || rows.value.length === 0
    ? []
    : [{ key: kind.value, label: t(`library.kind.${kind.value}`), rows: rows.value }],
)
const tabEmpty = computed(() => {
  const name = t(`library.kindOne.${kind.value}`)
  if (appliedSearch.value.trim()) return t('library.tabNoMatch', { kind: name, query: appliedSearch.value.trim() })
  return t('library.tabEmpty', { kind: name })
})
const selectedItem = computed(() => items.value.find((i) => i.path === selectedPath.value) ?? null)
const selectedConfig = computed(() => configItems.value.find((c) => c.id === selectedPath.value) ?? null)
const selectedMemory = computed<MemoryTarget | null>(() =>
  selectedItem.value?.kind === 'memory' ? memoryTarget(memoryKindOf(selectedItem.value), activeProjectId.value, locationArgs(location.value).codexAccountId) : null,
)
const detailRef = ref<InstanceType<typeof LibraryEntryDetail> | null>(null)

let scanSeq = 0
async function scan() {
  const seq = ++scanSeq
  const pid = activeProjectId.value
  if (scope.value === 'project' && !pid) {
    items.value = []
    configItems.value = []
    error.value = null
    // A scan still running is now stale and leaves `loading` alone: clear it here, or Refresh stays locked.
    loading.value = false
    return
  }
  loading.value = true
  const loc = location.value
  const args = locationArgs(loc)
  try {
    const [disk, memory, config] = await Promise.all([
      invoke<DiskItem[]>(CMD_LIBRARY_SCAN, args),
      scanMemory(loc),
      // Its failure shows in its own tabs and leaves the files listed.
      invoke<ConfigItem[]>(CMD_LIBRARY_CONFIG_SCAN, args).then(
        (rows) => rows.map((c) => ({ ...c, engine: loc.engine })),
        (e) => configScanErrorRows(backendErrorText(e, t), t(loc.engine === 'codex' ? 'library.config.scanFailedCodex' : 'library.config.scanFailed'), pid ? 'project' : 'user'),
      ),
    ])
    const list = [...disk, memory]
    if (seq !== scanSeq) return
    items.value = list
    configItems.value = config
    error.value = null
    // Gone from the disk (deleted elsewhere, a stale link): drop the selection.
    const ids = [...list.map((i) => i.path), ...config.map((c) => c.id)]
    if (selectedPath.value && !ids.includes(selectedPath.value)) setPlace({ path: null })
  } catch (e) {
    if (seq !== scanSeq) return
    items.value = []
    configItems.value = []
    error.value = backendErrorText(e, t)
  } finally {
    if (seq === scanSeq) loading.value = false
  }
}

/** The library's memory file, a row there or not (a failed read shows on its row). */
function scanMemory(loc: LibraryLocation): Promise<DiskItem> {
  const kind = memoryKindFor(loc.engine, loc.scope)
  const root = projectsStore.projects.find((p) => p.id === loc.projectId)?.path ?? ''
  const target = memoryTarget(kind, loc.projectId, locationArgs(loc).codexAccountId)
  if (!target) return Promise.resolve(memoryItem(kind, root, t('library.noProjects')))
  return invoke<MemoryFile>(CMD_MEMORY_READ, { target }).then(
    (file) => memoryItem(kind, root, file),
    (e) => memoryItem(kind, root, backendErrorText(e, t)),
  )
}

// Another library: its predecessor's rows go at once, so none can be opened under the new label.
watch(locationKey, () => {
  items.value = []
  configItems.value = []
  void scan()
})

async function refresh() {
  await Promise.all([
    scan(),
    scope.value === 'project' ? projectsStore.fetchProjects() : null,
    isCodexGlobal.value ? codexAccounts.fetch() : null,
  ])
}

onMounted(() => {
  void scan()
})

// ── Place (URL query) ───────────────────────────────────────────────────────

function current(): LibraryPlace {
  return { ...location.value, path: selectedPath.value }
}

function setPlace(next: Partial<LibraryPlace>) {
  if (next.scope !== undefined) scope.value = next.scope
  if (next.engine !== undefined) engine.value = next.engine
  if (next.projectId !== undefined) projectId.value = next.projectId
  if (next.codexAccountId !== undefined) codexAccountId.value = next.codexAccountId
  if (next.path !== undefined) selectedPath.value = next.path
  void router.replace({ query: libraryQuery(current()) })
}

/** Leaving unsaved edits takes a confirm; true = go ahead. */
async function confirmDiscard(): Promise<boolean> {
  if (!detailRef.value?.dirty) return true
  return confirm({
    title: t('library.discardTitle'),
    message: t('library.discardMessage'),
    confirmLabel: t('library.discard'),
  })
}

async function go(next: Partial<LibraryPlace>) {
  if (!(await confirmDiscard())) return
  setPlace(next)
}

function selectScope(next: LibraryScope) {
  if (next !== scope.value) void go({ scope: next, path: null })
}

function selectEngine(next: LibraryEngine) {
  if (next !== engine.value) void go({ engine: next, path: null })
}

function selectCodexAccount(id: string) {
  if (id !== accountPick.value) void go({ codexAccountId: id, path: null })
}

function selectProject(id: string) {
  if (id !== activeProjectId.value) void go({ projectId: id, path: null })
}

function selectItem(path: string) {
  if (path !== selectedPath.value) void go({ path })
}

/** An item of another library than the link selects was dropped: the URL says so too. */
function dropForeignPath(query: Record<string, unknown>, want: LibraryPlace) {
  if (query.path && !want.path) void router.replace({ query: libraryQuery(current()) })
}

// A link (or Back) asks for another place: unsaved edits are confirmed, declining restores the URL.
watch(
  () => route.query,
  async (query) => {
    if (route.path !== '/library') return
    if (typeof query.path === 'string' && query.path) await projectsReady
    const want = libraryPlace(query, projectsStore.projects)
    // A link to a library's Memory file (Settings › AI › Memory): its tab.
    if (query.kind === 'memory') kind.value = 'memory'
    const same =
      want.scope === scope.value &&
      want.engine === engine.value &&
      want.path === selectedPath.value &&
      (want.engine !== 'codex' || want.scope !== 'global' || (want.codexAccountId ?? null) === codexAccountId.value) &&
      (want.scope === 'global' || want.projectId === null || want.projectId === activeProjectId.value)
    if (same) return dropForeignPath(query, want)
    if (!(await confirmDiscard())) {
      void router.replace({ query: libraryQuery(current()) })
      return
    }
    scope.value = want.scope
    engine.value = want.engine
    if (want.engine === 'codex' && want.scope === 'global') codexAccountId.value = want.codexAccountId ?? null
    if (want.projectId) projectId.value = want.projectId
    selectedPath.value = want.path
    dropForeignPath(query, want)
  },
  { immediate: true },
)

onBeforeRouteLeave(() => confirmDiscard())

// ── Actions ─────────────────────────────────────────────────────────────────

const deleting = ref(false)
const duplicating = ref(false)

function onSaved(file: { path: string; hash: string | null }) {
  const it = items.value.find((i) => i.path === file.path)
  if (!it) return
  it.hash = file.hash
  // A memory file was just created.
  it.missing = false
  // The selection stays: a save keeps the path.
  if (rescansAfterSave(it)) void scan()
}

/** Whether the screen still shows the library `key` named when an action started. */
function stillAt(key: string): boolean {
  return key === locationKey.value
}

async function remove(item: DiskItem) {
  const key = locationKey.value
  const args = locationArgs(location.value)
  const link = deletesLink(item)
  const message = link
    ? t('library.deleteLinkMessage', { path: item.entry, target: item.link_target ?? '' })
    : t(item.kind === 'skill' ? 'library.deleteSkillMessage' : 'library.deleteFileMessage', { path: item.entry })
  const ok = await confirm({
    title: t('library.deleteTitle', { name: item.name }),
    message,
    confirmLabel: link ? t('library.removeLink') : t('library.moveToTrash'),
  })
  if (!ok) return
  deleting.value = true
  try {
    await invoke(CMD_LIBRARY_DELETE, { ...args, path: item.path })
    toast.success(link ? t('library.linkRemoved') : t('library.movedToTrash'))
    if (!stillAt(key)) return
    // Its unsaved edits go with it: the delete was confirmed.
    setPlace({ path: null })
    await scan()
  } catch (e) {
    toastError(e, { summary: t('library.deleteFailed') })
  } finally {
    deleting.value = false
  }
}

async function duplicate(item: DiskItem) {
  const args = locationArgs(location.value)
  const run = (overwrite: boolean) => invoke<DiskItem>(CMD_LIBRARY_DUPLICATE, { ...args, path: item.path, overwrite })
  duplicating.value = true
  try {
    let copy: DiskItem
    try {
      copy = await run(false)
    } catch (e) {
      if (!isLibraryExists(e)) throw e
      const ok = await confirm({
        title: t('library.duplicateExistsTitle'),
        message: t('library.duplicateExistsMessage', { name: item.name }),
        confirmLabel: t('library.overwrite'),
      })
      if (!ok) return
      copy = await run(true)
    }
    toast.success(t('library.duplicated', { path: copy.path }))
  } catch (e) {
    toastError(e, { summary: t('library.duplicateFailed') })
  } finally {
    duplicating.value = false
  }
}

// ── New item (V3-50) ────────────────────────────────────────────────────────

const canCreate = computed(() => scope.value === 'global' || !!activeProjectId.value)
const activeProject = computed(() => projectsStore.projects.find((p) => p.id === activeProjectId.value) ?? null)
/** "Global", or the selected project's name. */
const placeLabel = computed(() => (scope.value === 'global' ? t('library.tabGlobal') : (activeProject.value?.name ?? '')))
const newPlace = computed(() => t('library.context', { engine: t(`library.engine.${engine.value}`), place: placeLabel.value }))
/** The item just created: its pane opens in the Editor. */
const createdPath = ref<string | null>(null)

async function onCreated(created: DiskItem, at: LibraryLocation) {
  if (!stillAt(keyOf(at))) return
  await scan()
  createdPath.value = created.path
  await go({ path: created.path })
}

// ── Import (UX-56) ──────────────────────────────────────────────────────────

const features = useFeaturesStore()
// Reads this machine's tool configs and writes files.
const canImport = computed(() => features.isOn(IMPORT_FEATURE))
const importOpen = ref(false)
const importDest = computed<ImportDest>(() => ({
  into: 'library', scope: scope.value, project_id: activeProjectId.value, engine: engine.value,
  codex_account_id: scope.value === 'global' && engine.value === 'codex' && accountPick.value !== HOST_CODEX ? accountPick.value : null,
}))
const importDestLabel = computed(() => {
  const root = scope.value === 'global' ? '~' : (activeProject.value?.path ?? '')
  if (scope.value === 'global' && engine.value === 'codex') {
    const label = accountOptions.value.find((account) => account.value === accountPick.value)?.label ?? accountPick.value ?? ''
    return `${t('library.engine.codex')} · ${placeLabel.value} · ${label}`
  }
  const folder = engine.value === 'codex' ? '.agents/skills/' : '.claude/'
  return `${t(`library.engine.${engine.value}`)} · ${placeLabel.value} · ${root}/${folder}`
})

// ── Links into the old library → files (UX-58) ─────────────────────────────

// Changes files in HOME and every project.
const materializeOpen = ref(false)

const emptyTitle = computed(() => {
  if (scope.value === 'project' && !activeProjectId.value) return t('library.noProjects')
  return allEntries.value.length === 0 ? t('library.emptyTitle') : tabEmpty.value
})
</script>

<template>
  <div class="flex h-full flex-col overflow-hidden">
    <PageHeader :title="t('library.title')">
      <template #actions>
        <SegmentedControl
          :model-value="engine"
          :options="engineOptions"
          :stretch="false"
          :aria-label="t('library.engineSelect')"
          data-testid="library-engine"
          @update:model-value="selectEngine"
        />
        <SegmentedControl :model-value="scope" :options="scopeOptions" :stretch="false" data-testid="library-scope" @update:model-value="selectScope" />
        <AppSelect
          v-if="scope === 'global' && engine === 'codex'"
          :model-value="accountPick"
          :options="accountOptions"
          :aria-label="t('library.codexAccount')"
          class="w-36"
          @update:model-value="selectCodexAccount"
        />
        <Button
          v-if="canImport"
          variant="ghost"
          size="xs"
          :disabled="scope === 'project' && !activeProjectId"
          :title="t('configImport.title')"
          @click="importOpen = true"
        >
          <Import class="h-3.5 w-3.5" />
          {{ t('library.import') }}
        </Button>
        <Button
          variant="ghost"
          size="xs"
          :title="t('library.materialize.openHint')"
          @click="materializeOpen = true"
        >
          <Unlink class="h-3.5 w-3.5" />
          {{ t('library.materialize.open') }}
        </Button>
        <Button
          variant="ghost"
          size="icon"
          :disabled="loading"
          :title="t('common.refresh')"
          :aria-label="t('common.refresh')"
          @click="refresh"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="loading && 'animate-spin'" />
        </Button>
      </template>
    </PageHeader>

    <div class="flex min-h-0 flex-1 overflow-hidden">
      <LibraryProjectList
        v-if="scope === 'project'"
        v-model:collapsed="projectListFolded"
        :projects="visibleProjects"
        :selected-id="activeProjectId"
        :loading="projectsStore.loading"
        @select="selectProject"
      />

      <div
        class="relative flex shrink-0 flex-col border-r border-border/60 bg-sidebar"
        :style="{ width: `${listPane.width.value}px` }"
      >
        <div v-if="scope === 'global' || activeProjectId" class="shrink-0 px-4">
          <p class="truncate pt-2 text-xs text-muted-foreground" data-testid="library-context" :title="newPlace">
            {{ newPlace }}
          </p>
          <LibraryKindTabs v-model="kind" :kinds="kinds" :counts="counts" />
          <SkillProposals v-if="kind === 'skill' || (kind === 'rule' && engine === 'claude')" :kind="kind" @applied="refresh" />
        </div>
        <ListDetailSidebar
          v-model:search="search"
          class="min-h-0 flex-1 !w-full !border-r-0"
          @submit="applySearch"
          :resizable="false"
          :groups="groups"
          :selected-id="selectedPath"
          :collapse-key="LIBRARY_LIST_KEY"
          :search-placeholder="t('library.searchPlaceholder')"
          :loading="loading"
          :error="error || (isCodexGlobal ? codexAccounts.error : null)"
          :empty-store="!loading && !error && (allEntries.length === 0 || rows.length === 0)"
          :empty-title="emptyTitle"
          :empty-hint="allEntries.length === 0 && (activeProjectId || scope === 'global') ? t('library.emptyHint') : ''"
          :addable="canCreate"
          @select="selectItem"
          @retry="refresh"
        >
          <template #add>
            <LibraryNewMenu
              :location="location"
              :place="newPlace"
              @created="onCreated"
            />
          </template>
          <template #row="{ row, selected }">
            <LibraryConfigRow v-if="'config' in row" :item="row.config" :selected="selected" />
            <template v-else>
              <span class="flex min-w-0 items-center gap-1.5">
                <span
                  class="min-w-0 flex-1 truncate font-mono text-sm font-medium leading-snug"
                  :class="selected && 'text-foreground'"
                  :title="row.item.name"
                >
                  {{ row.item.name }}
                </span>
                <span v-if="row.item.error" class="shrink-0 text-destructive" :title="row.item.error">
                  <AlertCircle class="h-3.5 w-3.5" />
                </span>
                <span v-else-if="row.item.warning" class="shrink-0 text-warning" :title="row.item.warning" data-testid="library-row-warning">
                  <AlertCircle class="h-3.5 w-3.5" />
                </span>
              </span>
              <span
                v-if="row.item.description"
                class="mt-1 truncate text-2xs text-muted-foreground/70"
                :title="row.item.description"
              >
                {{ row.item.description }}
              </span>
              <span class="mt-1 flex min-w-0 flex-wrap items-center gap-1">
                <Badge v-if="row.item.missing" size="xs" class="shrink-0" :title="t('library.missingHint')">
                  {{ t('library.missing') }}
                </Badge>
                <Badge
                  v-if="row.item.status !== 'file'"
                  size="xs"
                  :tone="row.item.status === 'puppeteer_link' ? 'warning' : 'neutral'"
                  class="shrink-0"
                  :title="t(`library.statusHint.${row.item.status}`)"
                >
                  {{ t(`library.status.${row.item.status}`) }}
                </Badge>
                <Badge
                  v-if="row.item.model_off"
                  size="xs"
                  tone="warning"
                  class="shrink-0"
                  :title="t('library.modelOffHint', { model: row.item.model })"
                  data-testid="library-row-model-off"
                >
                  {{ t('library.modelOff') }}
                </Badge>
                <Badge size="xs" class="shrink-0">{{ t(`library.engine.${row.item.engine}`) }}</Badge>
              </span>
            </template>
          </template>
        </ListDetailSidebar>
        <ListPaneResizer
          :width="listPane.width.value"
          @drag="listPane.drag"
          @commit="listPane.commit"
          @reset="listPane.reset"
        />
      </div>

      <LibraryConfigDetail v-if="selectedConfig" :key="`${locationKey}|${selectedConfig.id}`" :item="selectedConfig" />
      <LibraryEntryDetail
        v-else-if="selectedItem"
        ref="detailRef"
        :key="`${locationKey}|${selectedItem.path}`"
        :item="selectedItem"
        :location="location"
        :memory="selectedMemory"
        :can-duplicate="scope === 'project'"
        :deleting="deleting"
        :duplicating="duplicating"
        :edit-on-open="selectedPath === createdPath"
        @saved="onSaved"
        @delete="selectedItem && remove(selectedItem)"
        @duplicate="selectedItem && duplicate(selectedItem)"
      />
      <DetailEmpty v-else :icon="Library" :text="t('library.noSelection')" />
    </div>

    <ConfigImportDialog
      v-if="canImport"
      v-model:open="importOpen"
      :dest="importDest"
      :dest-label="importDestLabel"
      @imported="scan"
    />

    <LibraryMaterializeDialog v-model:open="materializeOpen" @changed="scan" />
  </div>
</template>
