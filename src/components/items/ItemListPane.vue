<script setup lang="ts">
// The Notes list in scope Regular — the Notes frame (components/notes/NotesBrowser:
// rail, toolbar, list) with the selected note in its panel
// (components/items/RegularNoteDetail.vue, which scope All shares) — inside the
// Notes screen (components/notes/NotesWorkspace.vue), in the main window or its
// own window. The host may drive the project filter.
//
//   ┌ rail: filters,  │ search · project · reload  │ panel (closed until a note   │
//   │ sort & group,   │ chips · shown/total        │ is picked or "+ New note"):  │
//   │ my default      │ notes grouped (status by   │ header · title · fields ·    │
//   │                 │ default); a load error on  │ markdown, or the form        │
//   │                 │ top with Retry             │                              │
//   └─────────────────┴────────────────────────────┴──────────────────────────────┘
//
// Nothing is selected on opening (but `initialId`). The host's "+ New note" opens the
// create form in the panel (notes/RegularNoteCreate); Cancel goes back to the note
// shown before, Save shows the new one. × / Esc close the panel.
//
// A window is its own webview with its own store copy: ITEM_CHANGED (from the
// capture window, the backend's link commands, the other windows) refetches; the
// MCP sidecar writes without events, so focusing the window reloads too.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { RotateCw, StickyNote, Trash2 } from 'lucide-vue-next'
import { Banner, Button, EmptyState } from '@/components/ui'
import NotesBrowser from '@/components/notes/NotesBrowser.vue'
import RegularNoteCreate from '@/components/notes/RegularNoteCreate.vue'
import RegularNoteDetail from '@/components/items/RegularNoteDetail.vue'
import { NO_PROJECT, noteListRow, type ListRow, type RowGroup } from '@/lib/noteListView'
import { pageCount } from '@/lib/pageCount'
import { useNoteStatusChange } from '@/composables/useNoteStatusChange'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useTrashToast } from '@/composables/useTrashToast'
import { restoreNotes } from '@/lib/noteTrash'
import { invoke } from '@/lib/tauri'
import { useProjectsStore } from '@/stores/projects'
import { useNotesStore } from '@/stores/notes'
import { ITEM_CHANGED, type ItemKind } from '@/lib/itemWindow'
import { logIgnored } from '@/lib/globalErrors'

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()
const trashToast = useTrashToast()
const notes = useNotesStore()
const projects = useProjectsStore()
const { changeStatus } = useNoteStatusChange()

const props = defineProps<{
  /** Item to select once loaded. */
  initialId?: string | null
  /** The project the host was opened from: the default filter and "+ New" project. */
  contextProjectId?: string | null
}>()

const emit_ = defineEmits<{
  selected: [id: string | null]
  /** Make secret: show the vault (`id` = the moved note, null = unlock or create it first). */
  openSecret: [id: string | null]
}>()

/** What this pane lists, for ITEM_CHANGED. */
const kind: ItemKind = 'note'
const contextProjectId = ref<string | null>(props.contextProjectId ?? null)

// ── Toolbar: search + project filter; the frame (NotesBrowser) filters the rest ──

const search = ref('')
/** '' = all projects, NO_PROJECT = items without one, else a project id. */
const projectFilter = defineModel<string>('project', { default: '' })
if (!projectFilter.value) projectFilter.value = contextProjectId.value ?? ''

const loadError = computed(() => notes.error)

// The store keeps notes in `position` order and reorders them in place on a drag,
// so the index is the rank the Manual sort needs, already updated before a refetch.
const allRows = computed<ListRow[]>(() => notes.notes.map((n, i) => noteListRow({ ...n, position: i })))

const browserRef = ref<InstanceType<typeof NotesBrowser> | null>(null)
/** The rows the list shows (filters, search, sort and groups applied), in its order. */
const visibleRows = computed<ListRow[]>(() => browserRef.value?.visibleRows ?? allRows.value)

/** Persist a drag in the list: `ids` is every note in its new order. */
async function reorder(ids: string[]) {
  notes.error = null
  await notes.reorderIds(ids)
  if (notes.error) {
    toastError(notes.failure, { fallback: t('item.saveFailed', { error: notes.error }) })
    notes.error = null
    return
  }
  announce()
}

const projectNames = computed<Record<string, string>>(() =>
  Object.fromEntries(projects.projects.map((p) => [p.id, p.name])),
)

const projectOptions = computed(() => {
  const ids = new Set<string>()
  for (const row of allRows.value) if (row.projectId) ids.add(row.projectId)
  if (projectFilter.value && projectFilter.value !== NO_PROJECT) ids.add(projectFilter.value)
  const named = [...ids]
    .map((id) => ({ value: id, label: projectNames.value[id] ?? id }))
    .sort((a, b) => a.label.localeCompare(b.label))
  return [
    { value: '', label: t('item.allProjects') },
    ...named,
    { value: NO_PROJECT, label: t('item.noProject') },
  ]
})

const emptyStore = computed(() => allRows.value.length === 0)

// ── Selection ───────────────────────────────────────────────────────────────

const selectedId = ref<string | null>(null)
const detailRef = ref<InstanceType<typeof RegularNoteDetail> | null>(null)

/** The create form is in the panel; the selection stays for its Cancel. */
const creating = ref(false)
const createProject = ref<string | null>(null)
const createRef = ref<InstanceType<typeof RegularNoteCreate> | null>(null)

/** The row after the selected one (else before): it takes over when the note is deleted. */
const nextKey = computed(() => {
  const rows = visibleRows.value
  const i = rows.findIndex((r) => r.id === selectedId.value)
  if (i < 0) return null
  return (rows[i + 1] ?? rows[i - 1])?.key ?? null
})

/** Leaving unsaved edits (or the create form's text) takes a confirm; true = go ahead. */
async function confirmDiscard(): Promise<boolean> {
  if (creating.value) return (await createRef.value?.confirmDiscard()) ?? true
  return (await detailRef.value?.confirmDiscard()) ?? true
}

/** Point the detail at `id`, no questions asked. */
function show(id: string | null) {
  selectedId.value = id
  emit_('selected', id)
}

async function select(id: string | null) {
  if (id === selectedId.value && !creating.value) return
  if (!(await confirmDiscard())) return
  creating.value = false
  show(id)
  if (id && !visibleRows.value.some((r) => r.id === id)) revealRow(id)
}

/** Make a row visible under the filters (an item opened from elsewhere). */
function revealRow(id: string) {
  browserRef.value?.reveal(`note:${id}`)
}

/** The detail deleted its note: the row it was handed while the list shows it, else the panel closes. */
function onRemoved(key: string | null) {
  show(visibleRows.value.find((r) => r.key === key)?.id ?? null)
}

// A filter or search that hides the selected row clears the detail, so it never shows
// something the list no longer has. An item being edited stays until the edit ends, and
// one being deleted stays until the detail hands over the next row (or keeps it on failure).
// After the render: the list reads search / project from its props, so revealing a row
// (which clears them) is only complete once they have reached it.
watch(visibleRows, (rows) => {
  if (!ready.value || !selectedId.value || creating.value || detailRef.value?.isEditing() || detailRef.value?.isRemoving()) return
  if (!rows.some((r) => r.id === selectedId.value)) void select(null)
}, { flush: 'post' })

// ── Writes ──────────────────────────────────────────────────────────────────

/** Tell the other webviews (other windows, the main window's picker / menus). */
function announce() {
  emit(ITEM_CHANGED, { kind }).catch((err) => logIgnored('items.itemChanged', err))
}

/**
 * Move a folder to the Trash as the list shows it: the items of the project (null =
 * "No project") that pass the current filters and search — hidden ones stay. No
 * confirm (the toast's Undo restores them); an unsaved draft of the open item still asks.
 */
async function removeGroup(projectId: string | null) {
  const ids = visibleRows.value.filter((r) => (r.projectId ?? null) === projectId).map((r) => r.id)
  if (!ids.length) return
  const gone = new Set(ids)
  const openGoes = !!selectedId.value && gone.has(selectedId.value)
  if (openGoes && !((await detailRef.value?.confirmDiscard()) ?? true)) return
  if (openGoes) show(visibleRows.value.find((r) => !gone.has(r.id))?.id ?? null)
  notes.error = null
  await notes.removeMany(ids)
  if (notes.error) toastError(notes.failure, { fallback: t('item.deleteFolderFailed', { error: notes.error }) })
  else trashToast.movedToTrashMany(ids.length, () => restoreNotes(invoke, ids))
  announce()
}

const PROJECT_GROUP = 'project:'

/** A project group's 🗑: its project id, null for "No project". */
function deleteFolder(group: RowGroup) {
  const id = group.key.slice(PROJECT_GROUP.length)
  void removeGroup(id === 'none' ? null : id)
}

async function openCreate() {
  if (creating.value || !(await confirmDiscard())) return
  const scoped = projectFilter.value && projectFilter.value !== NO_PROJECT ? projectFilter.value : null
  createProject.value = scoped ?? contextProjectId.value
  creating.value = true
}

/** Cancel: back to the note shown before, if the list still shows it. */
function cancelCreate() {
  creating.value = false
  if (selectedId.value && !visibleRows.value.some((r) => r.id === selectedId.value)) show(null)
}

async function onCreated(id: string) {
  creating.value = false
  await select(id)
}

// ── Reload / events ─────────────────────────────────────────────────────────

/** The first load is done (until then the list shows placeholders). */
const ready = ref(false)
const reloading = ref(false)
async function refresh() {
  await notes.fetchNotes()
}

async function reloadAll() {
  reloading.value = true
  try {
    await Promise.all([refresh(), detailRef.value?.loadLinks()])
  } finally {
    reloading.value = false
  }
}

let reloadTimer: ReturnType<typeof setTimeout> | null = null
function scheduleReload() {
  if (reloadTimer) clearTimeout(reloadTimer)
  reloadTimer = setTimeout(() => void reloadAll(), 250)
}

let unlisten: UnlistenFn[] = []

/**
 * Select an item asked for from elsewhere: one created a moment ago may not be
 * in this window's store yet, so refetch first.
 */
async function selectFresh(id: string) {
  if (!allRows.value.some((r) => r.id === id)) await refresh()
  await select(id)
}

onMounted(async () => {
  void projects.fetchProjects()
  try {
    unlisten.push(
      // A write elsewhere (capture window, link commands, other windows).
      await listen<{ kind?: string }>(ITEM_CHANGED, (e) => {
        if (!e.payload?.kind || e.payload.kind === kind) scheduleReload()
      }),
    )
    // MCP sidecar writes (notes_*) emit no Tauri event.
    unlisten.push(
      await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (focused && !detailRef.value?.isEditing()) void reloadAll()
      }),
    )
  } catch {
    /* running outside the Tauri shell */
  }
  await refresh()
  await nextTick()
  // A stale `id` (deleted since) opens nothing: the panel stays closed.
  const wanted = props.initialId && allRows.value.some((r) => r.id === props.initialId) ? props.initialId : null
  const first = selectedId.value ?? wanted
  if (first) await select(first)
  ready.value = true
})

/** Point the pane at a project (null = leave the scope alone) and / or an item, as the host is re-opened. */
function setScope(projectId: string | null | undefined) {
  if (projectId === undefined) return
  contextProjectId.value = projectId ?? null
  projectFilter.value = projectId ?? ''
}

defineExpose({
  select,
  selectFresh,
  setScope,
  confirmDiscard,
  /** The host's "+ New note": the create form in the panel. */
  startCreate: openCreate,
  /** The scope's note count for the host's header (null until loaded). */
  total: computed(() => pageCount(notes.loaded, notes.error, notes.notes.length)),
  /** An edit with unsaved changes, or the create form with text, is open. */
  hasUnsavedEdit: () => !!detailRef.value?.hasUnsavedEdit() || !!createRef.value?.hasUnsaved(),
})

onBeforeUnmount(() => {
  if (reloadTimer) clearTimeout(reloadTimer)
  unlisten.forEach((off) => off())
  unlisten = []
})
</script>

<template>
  <NotesBrowser
    ref="browserRef"
    v-model:search="search"
    v-model:project="projectFilter"
    :rows="allRows"
    scope="regular"
    :selected-key="selectedId && !creating ? `note:${selectedId}` : null"
    :project-names="projectNames"
    :project-options="projectOptions"
    :loading="!ready && !loadError"
    :empty-store="emptyStore && !loadError"
    :reloading="reloading"
    :panel-open="!!selectedId || creating"
    :change-status="changeStatus"
    @select="select($event.id)"
    @reorder="(_kind, ids) => reorder(ids)"
    @reload="reloadAll"
    @close-panel="select(null)"
  >
    <template #before>
      <Banner v-if="loadError" tone="destructive" class="mb-2">
        {{ loadError }}
        <template #actions>
          <Button
            variant="ghost"
            size="icon-xs"
            :title="t('item.reload')"
            :aria-label="t('item.reload')"
            @click="reloadAll"
          >
            <RotateCw class="h-3 w-3" />
          </Button>
        </template>
      </Banner>
    </template>
    <template #empty>
      <EmptyState :icon="StickyNote" :title="t('item.emptyNote')" :hint="t('item.emptyNoteHint')" />
    </template>
    <template #group-actions="{ group }">
      <Button
        v-if="group.key.startsWith(PROJECT_GROUP)"
        variant="destructive-ghost"
        size="icon-xs"
        class="opacity-0 transition-opacity focus-visible:opacity-100 group-hover/folder:opacity-100"
        :title="t('item.deleteFolder')"
        :aria-label="t('item.deleteFolder')"
        @click="deleteFolder(group)"
      >
        <Trash2 class="h-3 w-3" />
      </Button>
    </template>
    <template #panel>
      <RegularNoteCreate
        v-if="creating"
        ref="createRef"
        :project-id="createProject"
        @created="onCreated"
        @cancel="cancelCreate"
        @close="select(null)"
      />
      <!-- Keyed by note: another note is a fresh detail. It stays while its note
           vanishes, to rescue an unsaved draft, then the panel closes. -->
      <RegularNoteDetail
        v-else-if="selectedId"
        ref="detailRef"
        :key="selectedId"
        :note-id="selectedId"
        :next-key="nextKey"
        @removed="onRemoved"
        @gone="show(null)"
        @open-secret="emit_('openSecret', $event)"
        @close="select(null)"
      />
    </template>
  </NotesBrowser>
</template>
