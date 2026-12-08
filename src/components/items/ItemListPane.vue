<script setup lang="ts">
// The body of the Notes list — sidebar of notes, detail of the selected one —
// shared by its hosts: the Notes screen (views/NotesView.vue) and the Notes
// window (views/ItemListWindow.vue). A host may drive the project filter;
// windows add their own chrome.
//
//   ┌ sidebar: search · reload,              │ detail header: title /        │
//   │ project filter + New, filters · view,  │ meta · [project][Sessions] |  │
//   │ notes grouped (status by default)      │ ✎ (⧉) ⋯                       │
//   │                                        │ body: markdown, or the inline │
//   │                                        │ editor while editing          │
//   └────────────────────────────────────────┴───────────────────────────────┘
//
// Reading and editing both happen here: ✎ edits inline, ⌘/Ctrl+Enter saves,
// Esc cancels, clicking a note's title renames it. Creating stays in the
// capture window (lib/itemWindow, "+ New").
//
// A window is its own webview with its own store copy: ITEM_CHANGED (from the
// capture window, the backend's link commands, the other windows) refetches; the
// MCP sidecar writes without events, so focusing the window reloads too.
// Sessions live in the main window: opening a linked one or starting a new one
// is a request to it (WINDOW_OPEN_RUN / WINDOW_NEW_SESSION, App.vue).
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { StickyNote } from 'lucide-vue-next'
import { EmptyState } from '@/components/ui'
import ItemSidebar from '@/components/items/ItemSidebar.vue'
import ItemHeader from '@/components/items/ItemHeader.vue'
import ItemBody from '@/components/items/ItemBody.vue'
import ItemFields from '@/components/items/ItemFields.vue'
import FindBar from '@/components/FindBar.vue'
import { NO_PROJECT, noteListRow, type ListRow } from '@/lib/noteListView'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { usePageFind } from '@/composables/usePageFind'
import { useProjectsStore } from '@/stores/projects'
import { useFeaturesStore } from '@/stores/features'
import { useNotesStore, type Note } from '@/stores/notes'
import { errorCode } from '@/stores/slackThreads'
import { ITEM_CHANGED, openItemCreateWindow, type ItemKind } from '@/lib/itemWindow'
import {
  WINDOW_NEW_SESSION,
  WINDOW_OPEN_RUN,
  linkReference,
  linkTargetRun,
  listTargetRuns,
  unlinkTargetRun,
  type SessionLink,
  type WindowNewSession,
  type WindowOpenRun,
} from '@/lib/sessionLinks'
import { firstLine } from '@/lib/itemText'
import { secretNoteFromNote, vaultError } from '@/lib/secretVault'
import { openSecretNotesFromPopout } from '@/lib/secretNotesWindow'

const { t } = useI18n()
const { toast } = useToast()
const { confirm } = useConfirm()
const notes = useNotesStore()
const projects = useProjectsStore()
const features = useFeaturesStore()

const props = defineProps<{
  /** Item to select once loaded. */
  initialId?: string | null
  /** The project the host was opened from: the default filter and "+ New" project. */
  contextProjectId?: string | null
  pinned?: boolean
  /** The main window's Notes screen: no pin button. */
  hidePin?: boolean
}>()

const emit_ = defineEmits<{
  selected: [id: string | null]
  togglePin: []
}>()

/** What this pane lists, for the link commands and ITEM_CHANGED. */
const kind: ItemKind = 'note'
const contextProjectId = ref<string | null>(props.contextProjectId ?? null)
/** "Make secret": into the vault, its own window. */
const canSecret = computed(() => features.allows('note.makeSecret'))

// ── Sidebar: search + project filter; the list (NoteListPanel) filters the rest ──

const search = ref('')
/** '' = all projects, NO_PROJECT = items without one, else a project id. */
const projectFilter = defineModel<string>('project', { default: '' })
if (!projectFilter.value) projectFilter.value = contextProjectId.value ?? ''

const loadError = computed(() => notes.error)

// The store keeps notes in `position` order and reorders them in place on a drag,
// so the index is the rank the Manual sort needs, already updated before a refetch.
const allRows = computed<ListRow[]>(() => notes.notes.map((n, i) => noteListRow({ ...n, position: i })))

const sidebarRef = ref<InstanceType<typeof ItemSidebar> | null>(null)
/** The rows the list shows (filters, search, sort and groups applied), in its order. */
const visibleRows = computed<ListRow[]>(() => sidebarRef.value?.visibleRows ?? allRows.value)

/** Persist a drag in the list: `ids` is every note in its new order. */
async function reorder(ids: string[]) {
  notes.error = null
  await notes.reorderIds(ids)
  if (toastWriteError('item.saveFailed')) return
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
const item = computed<Note | null>(() => {
  const id = selectedId.value
  if (!id) return null
  return notes.notes.find((n) => n.id === id) ?? null
})

/** Sessions linked to the selected item. */
const links = ref<SessionLink[]>([])
let linksSeq = 0
async function loadLinks() {
  const id = selectedId.value
  const seq = ++linksSeq
  if (!id) {
    links.value = []
    return
  }
  try {
    const list = await listTargetRuns({ kind, id })
    if (seq === linksSeq) links.value = list
  } catch {
    /* an extra: keep what is shown */
  }
}

const editing = ref(false)
const renaming = ref(false)
const bodyRef = ref<InstanceType<typeof ItemBody> | null>(null)

// ⌘F searches the item as it reads (not its edit fields); another item or an
// edit re-renders it, which detaches the old matches.
const bodyWrapEl = ref<HTMLElement | null>(null)
const find = usePageFind(computed(() => (editing.value ? null : bodyWrapEl.value)))
const findOpen = find.open
watch([item, editing], () => (editing.value ? find.closeFind() : find.refresh()))

/** Leaving unsaved edits takes a confirm; true = go ahead. */
async function confirmDiscard(): Promise<boolean> {
  if (!editing.value || !bodyRef.value?.dirty) return true
  return confirm({
    title: t('item.confirm.discardTitle'),
    message: t('item.confirm.discardMessage'),
    confirmLabel: t('item.confirm.discard'),
  })
}

async function select(id: string | null) {
  if (id === selectedId.value) return
  if (!(await confirmDiscard())) return
  editing.value = false
  renaming.value = false
  selectedId.value = id
  if (id && !visibleRows.value.some((r) => r.id === id)) revealRow(id)
  links.value = []
  void loadLinks()
  emit_('selected', id)
}

/** Make a row visible under the filters (an item opened from elsewhere). */
function revealRow(id: string) {
  sidebarRef.value?.reveal(id)
}

// The selected item vanished (deleted here, elsewhere or by the AI). An
// unsaved draft is not dropped silently: it goes to the clipboard.
watch(item, (now, before) => {
  if (!now && before && selectedId.value) {
    if (editing.value && bodyRef.value?.dirty) void rescueDraft(bodyRef.value.draftText())
    editing.value = false
    selectedId.value = visibleRows.value[0]?.id ?? null
    void loadLinks()
    emit_('selected', selectedId.value)
  }
})

// A filter or search that hides the selected row clears the detail, so it never shows
// something the list no longer has. An item being edited stays until the edit ends.
// After the render: the list reads search / project from its props, so revealing a row
// (which clears them) is only complete once they have reached it.
watch(visibleRows, (rows) => {
  if (!ready.value || !selectedId.value || editing.value) return
  if (!rows.some((r) => r.id === selectedId.value)) void select(null)
}, { flush: 'post' })

async function rescueDraft(text: string) {
  try {
    await navigator.clipboard.writeText(text)
    toast.info(t('item.deletedNoteDraftCopied'))
  } catch {
    toast.error(t('item.deletedNoteDraftLost'))
  }
}

// ── Writes ──────────────────────────────────────────────────────────────────

/** Tell the other webviews (other windows, the main window's picker / menus). */
function announce() {
  emit(ITEM_CHANGED, { kind }).catch(() => {})
}

function startEdit() {
  if (!item.value) return
  renaming.value = false
  editing.value = true
}

// Esc / Cancel: a stray Esc must not silently drop a hand-written draft.
async function cancelEdit() {
  if (!(await confirmDiscard())) return
  editing.value = false
}

function onSaved() {
  editing.value = false
  announce()
}

function startRename() {
  if (!item.value) return
  renaming.value = true
}

/**
 * The notes store swallows a failed write (rolled back, `error` set). Say so in a
 * toast and clear `error`: the sidebar's banner is for a list that failed to load.
 */
function toastWriteError(key: 'item.saveFailed' | 'item.deleteFailed'): boolean {
  if (!notes.error) return false
  toast.error(t(key, { error: notes.error }))
  notes.error = null
  return true
}

async function commitRename(title: string) {
  renaming.value = false
  const n = item.value
  if (!n || !title || title === n.title) return
  notes.error = null
  // On failure the store has put the old title back.
  await notes.update(n.id, title, n.content)
  if (toastWriteError('item.saveFailed')) return
  announce()
}

async function setProject(next: string | null) {
  const it = item.value
  if (!it || next === it.project_id) return
  await notes.setProject(it.id, next)
  announce()
}

/** Status / priority / deadline from the field row: saved at once, no edit mode. */
async function setFields(patch: Partial<Pick<Note, 'due_date' | 'due_time' | 'priority' | 'status'>>) {
  const it = item.value
  if (!it || !Object.keys(patch).length) return
  notes.error = null
  // On failure the store has put the old values back.
  if (!(await notes.setFields(it.id, patch))) {
    toast.error(t('noteFields.saveFailed', { error: notes.error }))
    notes.error = null
    return
  }
  announce()
}

async function remove() {
  const it = item.value
  if (!it) return
  const ok = await confirm({
    title: t('item.confirm.deleteNoteTitle'),
    message: t('item.confirm.deleteNoteMessage'),
    confirmLabel: t('common.delete'),
  })
  if (!ok) return
  // The next row takes the selection.
  const rows = visibleRows.value
  const i = rows.findIndex((r) => r.id === it.id)
  const next = rows[i + 1]?.id ?? rows[i - 1]?.id ?? null
  editing.value = false
  notes.error = null
  await notes.remove(it.id)
  // The store put the note back: it stays selected.
  if (toastWriteError('item.deleteFailed')) return
  selectedId.value = next
  void loadLinks()
  emit_('selected', next)
  announce()
}

/**
 * Delete a folder as the sidebar shows it: the items of the project (null =
 * "No project") that pass the current filters and search — hidden ones stay.
 */
async function removeGroup(projectId: string | null, label: string) {
  const ids = visibleRows.value.filter((r) => (r.projectId ?? null) === projectId).map((r) => r.id)
  if (!ids.length) return
  const ok = await confirm({
    title: t('item.confirm.deleteNoteFolderTitle'),
    message: t('item.confirm.deleteNoteFolderMessage', { n: ids.length, folder: label }, ids.length),
    confirmLabel: t('common.delete'),
    variant: 'destructive',
  })
  if (!ok) return
  const gone = new Set(ids)
  if (selectedId.value && gone.has(selectedId.value)) {
    // The open item goes too: its unsaved draft is dropped with it (confirmed above).
    editing.value = false
    renaming.value = false
    selectedId.value = visibleRows.value.find((r) => !gone.has(r.id))?.id ?? null
    void loadLinks()
  }
  notes.error = null
  await notes.removeMany(ids)
  if (notes.error) toast.error(t('item.deleteFolderFailed', { error: notes.error }))
  else toast.success(t('item.folderDeleted', { n: ids.length }, ids.length))
  announce()
}

/** Move the selected note into the vault (the vault must be unlocked), then show it there. */
async function makeSecret() {
  const it = item.value
  if (!it) return
  const ok = await confirm({
    title: t('secretNotes.makeSecret.title'),
    message: t('secretNotes.makeSecret.message'),
    confirmLabel: t('secretNotes.makeSecret.confirm'),
  })
  if (!ok) return
  try {
    const moved = await secretNoteFromNote(it.id)
    editing.value = false
    await notes.fetchNotes()
    toast.success(t('secretNotes.makeSecret.done'))
    openSecretNotesFromPopout({ id: moved.id }).catch((err) => console.error('[ItemListPane] cannot open Secret notes', err))
  } catch (e) {
    const { code } = vaultError(e)
    if (code === 'vault_locked' || code === 'vault_missing') {
      openSecretNotesFromPopout({ projectId: it.project_id }).catch((err) => console.error('[ItemListPane] cannot open Secret notes', err))
      toast.info(t(`secretNotes.makeSecret.${code === 'vault_locked' ? 'needUnlock' : 'needVault'}`))
    } else {
      toast.error(code ? t(`secretNotes.errors.${code}`) : String(e))
    }
  }
}

const copiedId = ref(false)
async function copyId() {
  const id = selectedId.value
  if (!id) return
  try {
    await navigator.clipboard.writeText(id)
    copiedId.value = true
    setTimeout(() => (copiedId.value = false), 1500)
    toast.success(t('item.idCopied'))
  } catch {
    toast.error(t('common.copyFailed'))
  }
}

function openCreate() {
  const scoped = projectFilter.value && projectFilter.value !== NO_PROJECT ? projectFilter.value : null
  void openItemCreateWindow({ projectId: scoped ?? contextProjectId.value })
}

// ── Linked sessions ─────────────────────────────────────────────────────────

function openRun(link: SessionLink) {
  emit(WINDOW_OPEN_RUN, { projectId: link.projectId, runId: link.runId } satisfies WindowOpenRun).catch(
    () => {},
  )
}

async function unlinkRun(link: SessionLink) {
  const id = selectedId.value
  if (!id) return
  const snapshot = links.value.slice()
  links.value = links.value.filter((l) => l.runId !== link.runId)
  try {
    await unlinkTargetRun({ kind, id }, link.runId)
  } catch (e) {
    links.value = snapshot
    toast.error(t('sessionLink.unlinkFailed', { error: errorCode(e).detail }))
  }
}

async function linkRun(runId: string) {
  const id = selectedId.value
  if (!id) return
  try {
    await linkTargetRun({ kind, id }, runId, 'manual')
    await loadLinks()
  } catch (e) {
    toast.error(t('sessionLink.linkFailed', { error: errorCode(e).detail }))
  }
}

/**
 * Ask the main window for a new session in the item's project, its composer
 * prefilled with the item's reference; it links the item once the run exists.
 */
function newSession() {
  const it = item.value
  if (!it) return
  if (!it.project_id) {
    toast.info(t('item.needProject'))
    return
  }
  const title = it.title.trim() || firstLine(it.content) || t('item.untitled')
  emit(WINDOW_NEW_SESSION, {
    projectId: it.project_id,
    text: linkReference(kind, it.id, title),
    target: { kind, id: it.id },
  } satisfies WindowNewSession).catch((e) => toast.error(String(e)))
}

// ── Reload / events ─────────────────────────────────────────────────────────

/** The first load is done (until then the sidebar shows placeholders). */
const ready = ref(false)
const reloading = ref(false)
async function refresh() {
  await notes.fetchNotes()
}

async function reloadAll() {
  reloading.value = true
  try {
    await Promise.all([refresh(), loadLinks()])
  } finally {
    reloading.value = false
  }
}

let reloadTimer: ReturnType<typeof setTimeout> | null = null
function scheduleReload() {
  if (reloadTimer) clearTimeout(reloadTimer)
  reloadTimer = setTimeout(() => void reloadAll(), 250)
}

// The host window's title, which doubles as its row in the menu-bar switcher
// (lib/tray.ts): "Notes: <title>" for the open note.
const windowTitle = computed(() => {
  const n = item.value
  const name = n ? n.title.trim() || firstLine(n.content) : ''
  return name ? t('item.notesWindowWith', { name }) : t('item.navNotes')
})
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
        if (focused && !editing.value) void reloadAll()
      }),
    )
  } catch {
    /* running outside the Tauri shell */
  }
  await refresh()
  await nextTick()
  // A stale `id` (deleted since) falls back to the first row.
  const wanted = props.initialId && allRows.value.some((r) => r.id === props.initialId) ? props.initialId : null
  const first = selectedId.value ?? wanted ?? visibleRows.value[0]?.id ?? null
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
  /** An edit with unsaved changes is open. */
  hasUnsavedEdit: () => editing.value && !!bodyRef.value?.dirty,
  windowTitle,
})

onBeforeUnmount(() => {
  if (reloadTimer) clearTimeout(reloadTimer)
  unlisten.forEach((off) => off())
  unlisten = []
})
</script>

<template>
  <div class="flex h-full min-h-0 w-full overflow-hidden bg-background text-foreground">
    <ItemSidebar
      ref="sidebarRef"
      v-model:search="search"
      v-model:project="projectFilter"
      :rows="allRows"
      :empty-store="emptyStore"
      :selected-id="selectedId"
      :project-options="projectOptions"
      :project-names="projectNames"
      :error="loadError"
      :pinned="!!pinned"
      :hide-pin="hidePin"
      :reloading="reloading"
      :loading="!ready"
      @select="select"
      @add="openCreate"
      @delete-group="removeGroup"
      @reorder="reorder"
      @toggle-pin="emit_('togglePin')"
      @reload="reloadAll"
      @retry="reloadAll"
    />
    <section v-if="item" class="flex min-w-0 flex-1 flex-col">
      <ItemHeader
        :item="item"
        :links="links"
        :renaming="renaming"
        :editing="editing"
        :can-save="!!bodyRef?.canSave"
        :saving="!!bodyRef?.saving"
        :copied-id="copiedId"
        :can-make-secret="canSecret"
        @start-rename="startRename"
        @commit-rename="commitRename"
        @cancel-rename="renaming = false"
        @edit="startEdit"
        @cancel-edit="cancelEdit"
        @save="bodyRef?.save()"
        @open-run="openRun"
        @unlink-run="unlinkRun"
        @link-run="linkRun"
        @new-session="newSession"
        @copy-id="copyId"
        @make-secret="makeSecret"
        @delete="remove"
      />
      <ItemFields :item="item" @set-project="setProject" @set-fields="setFields" />
      <!-- Zero-height anchor: the ⌘F bar floats over the body's top edge. -->
      <div v-if="findOpen" class="relative z-20 h-0 shrink-0">
        <FindBar :find="find" class="absolute top-2 right-4" />
      </div>
      <div ref="bodyWrapEl" class="flex min-h-0 flex-1 flex-col">
        <ItemBody
          ref="bodyRef"
          :item="item"
          :editing="editing"
          @saved="onSaved"
          @cancel="cancelEdit"
        />
      </div>
    </section>
    <div v-else class="flex min-w-0 flex-1 items-center justify-center p-6">
      <EmptyState :icon="StickyNote" :hint="t('item.noSelectionNote')" />
    </div>

  </div>
</template>
