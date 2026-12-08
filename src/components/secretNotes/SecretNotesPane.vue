<script setup lang="ts">
// The Notes screen in scope Secret or All (components/notes/NotesWorkspace.vue) — the
// vault of notes sealed with a password (backend src-tauri/src/secret_vault.rs) — in
// the Notes window (`mode="window"`) or the main window (`mode="main"`). In All
// (`includeRegular`) the list also holds the regular notes, whose detail is
// components/items/RegularNoteDetail.vue; "+ New" there opens the capture window.
//
//   ┌ sidebar: search · pin (window only) · lock, │ detail header: title / meta · │
//   │ project filter + New,                       │ [project] | 👁 ⧉ ✎ ⋯           │
//   │ notes grouped by project,                   │ body: hidden content (Reveal) │
//   │ auto-lock menu · Change password            │ or the inline editor          │
//   └─────────────────────────────────────────────┴───────────────────────────────┘
//
// No vault → setup (then the recovery key, shown once); locked → unlock with the
// password or the recovery key (which then asks for a new password). Secret notes
// are not in the notes table, so no MCP tool or agent reads them, and the backend
// refuses every other webview (this window and the main window only — and the
// Remote Control bridge, which a paired remote desktop's own Secret notes drives).
//
// A note's content is fetched only on Reveal / Edit and hidden again after
// REVEAL_SECS (a countdown shows what is left) or when the window loses focus;
// Copy happens in the backend (cleared from the clipboard after 30 s). Content never
// goes to localStorage, the URL, toasts or logs. Typing in the editor pushes the
// backend's idle auto-lock back (vaultTouch); when the vault locks anyway, an unsaved
// draft is held in memory only (behind the unlock screen) and reopened once the
// vault is unlocked again.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { Eye, ShieldCheck, Timer } from 'lucide-vue-next'
import { InfoTip, Input, Textarea } from '@/components/ui'
import SecretNotesSidebar from '@/components/secretNotes/SecretNotesSidebar.vue'
import SecretNoteHeader from '@/components/secretNotes/SecretNoteHeader.vue'
import VaultGate from '@/components/secretNotes/VaultGate.vue'
import VaultPasswordDialog from '@/components/secretNotes/VaultPasswordDialog.vue'
import RegularNoteDetail from '@/components/items/RegularNoteDetail.vue'
import NoteFieldsSection from '@/components/notes/NoteFieldsSection.vue'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { useRegularNoteRows } from '@/composables/useRegularNoteRows'
import { setVaultOpenHere } from '@/composables/useVaultOpenGuard'
import { useProjectsStore } from '@/stores/projects'
import type { SecretNotesWindowSelect } from '@/lib/secretNotesWindow'
import { openItemCreateWindow } from '@/lib/itemWindow'
import { parseAutoLockMinutes, revealCountdown } from '@/lib/secretVaultTimers'
import { EMPTY_WORK, patchFor, type NoteFieldsPatch, type NoteKind, type NoteWorkFields } from '@/lib/noteWork'
import {
  MAX_SECRET_CONTENT,
  REVEAL_SECS,
  contentBytes,
  lockOutcome,
  onVaultChanged,
  secretNoteCopy,
  secretNoteCreate,
  secretNoteDelete,
  secretNoteReveal,
  secretNoteSetFields,
  secretNoteSetProject,
  secretNoteUpdate,
  secretNotesList,
  secretNotesReorder,
  vaultError,
  vaultLock,
  vaultMergeOld,
  vaultSetAutoLock,
  vaultStatus,
  vaultTouch,
  type SecretNoteMeta,
  type VaultStatus,
} from '@/lib/secretVault'
import { NO_PROJECT, secretListRow, type ListRow } from '@/lib/noteListView'

const props = defineProps<{
  mode: 'window' | 'main'
  /** The project the screen was opened from: the default filter and "+ New" project. */
  projectId?: string | null
  /** A secret note to select once the vault is open. */
  noteId?: string | null
  /** Window mode: the window is pinned on top (the main window has no pin). */
  pinned?: boolean
  /** Scope All: the regular notes join the list. */
  includeRegular?: boolean
}>()

const emit = defineEmits<{ togglePin: [] }>()

const { t } = useI18n()
const { toast } = useToast()
const { confirm } = useConfirm()
const projects = useProjectsStore()

const initialId = props.noteId || null
const contextProjectId = ref<string | null>(props.projectId || null)

function errText(e: unknown): string {
  const { code, wait } = vaultError(e)
  return code ? t(`secretNotes.errors.${code}`, { n: wait ?? 0 }) : String(e)
}

// ── Vault state ──────────────────────────────────────────────────────────────

const status = ref<VaultStatus | null>(null)
const notes = ref<SecretNoteMeta[]>([])
const loadError = ref('')
/** Shown once after setup / a password change, until acknowledged. */
const recoveryKey = ref<string | null>(null)

const unlocked = computed(() => !!status.value?.unlocked && !recoveryKey.value)

async function refresh() {
  try {
    status.value = await vaultStatus()
    notes.value = status.value.unlocked ? await secretNotesList() : []
    loadError.value = ''
  } catch (e) {
    loadError.value = errText(e)
  }
  if (!status.value?.unlocked) {
    // All: the gate takes a regular note's detail away too.
    regularRef.value?.rescueLockedEdit()
    forgetOpen()
  } else if (heldDraft) restoreDraft()
  else if (selectedKind.value === 'secret' && selectedId.value && !notes.value.some((n) => n.id === selectedId.value)) {
    dropSelection()
  }
}

/** Drop everything sensitive the window holds (on lock), but an unsaved draft. */
function forgetOpen() {
  if (dirty.value) holdDraft()
  hideContent()
  clearDraft()
  setSelection('secret', null)
  // Not the recovery key: it must survive a lock until acknowledged.
  closePasswordDialog(true)
  mergePassword.value = ''
}

async function lockNow() {
  let lockError: unknown = null
  try {
    await vaultLock()
  } catch (e) {
    lockError = e
  }
  await refresh()
  if (lockError === null) return
  // The status read decides, not the lock result: auto-lock can race the command.
  const outcome = lockOutcome({
    lockFailed: true,
    statusKnown: loadError.value === '',
    unlocked: !!status.value?.unlocked,
  })
  if (outcome === 'locked') return
  toast.error(t(outcome === 'failed-open' ? 'secretNotes.lockFailed' : 'secretNotes.lockFailedUnknown', { error: errText(lockError) }))
}

function onCreated(key: string) {
  recoveryKey.value = key
  void refresh()
}

async function onUnlocked(viaRecovery: boolean) {
  await refresh()
  // Opened with the recovery key: a new password is due before anything else.
  if (viaRecovery) openPasswordDialog(true)
  else if (!selectedId.value && !editing.value) selectFirst()
}

// ── Sidebar: search + project filter ─────────────────────────────────────────

const search = ref('')
/** '' = all projects, NO_PROJECT = notes without one, else a project id. */
const projectFilter = ref<string>(contextProjectId.value ?? '')

const regularRef = ref<InstanceType<typeof RegularNoteDetail> | null>(null)
const regularRows = useRegularNoteRows(
  computed(() => !!props.includeRegular),
  () => !!regularRef.value?.isEditing(),
)

// The vault lists notes in `position` order: the index is the Manual rank, and it
// follows an optimistic reorder before the vault is read again.
const rows = computed<ListRow[]>(() => [
  ...regularRows.value,
  ...notes.value.map((m, i) => secretListRow({ ...m, position: i })),
])

const sidebarRef = ref<InstanceType<typeof SecretNotesSidebar> | null>(null)
/** The rows the list shows (filters, search, sort and groups applied), in its order. */
const visible = computed<ListRow[]>(() => sidebarRef.value?.visibleRows ?? rows.value)

/** Persist a drag in the list: `ids` is every secret note in its new order. */
async function reorder(ids: string[]) {
  const byId = new Map(notes.value.map((n) => [n.id, n]))
  const next = ids.flatMap((id) => byId.get(id) ?? [])
  if (next.length !== notes.value.length) return
  notes.value = next // optimistic
  try {
    await secretNotesReorder(ids)
  } catch (e) {
    toast.error(errText(e))
    await refresh()
  }
}

const projectNames = computed<Record<string, string>>(() =>
  Object.fromEntries(projects.projects.map((p) => [p.id, p.name])),
)

const projectOptions = computed(() => {
  const ids = new Set<string>()
  for (const r of rows.value) if (r.projectId) ids.add(r.projectId)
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

// ── Selection ──────────────────────────────────────────────────────────────────

/** In All a row may be a regular note: the selection is a kind and an id. */
const selectedKind = ref<NoteKind>('secret')
const selectedId = ref<string | null>(null)
const selected = computed(() =>
  selectedKind.value === 'secret' ? notes.value.find((n) => n.id === selectedId.value) ?? null : null,
)
/** The regular note whose detail shows (All only). */
const regularId = computed(() =>
  props.includeRegular && selectedKind.value === 'note' && !creatingNew.value ? selectedId.value : null,
)

function setSelection(kind: NoteKind, id: string | null) {
  selectedKind.value = kind
  selectedId.value = id
}

/** Select `row`; none = nothing selected. */
function setSelectionTo(row: Pick<ListRow, 'kind' | 'id'> | undefined) {
  setSelection(row?.kind ?? 'secret', row?.id ?? null)
}

async function select(kind: NoteKind, id: string | null) {
  if (kind === selectedKind.value && id === selectedId.value && !creatingNew.value) return
  if (!(await confirmDiscard())) return
  clearDraft()
  hideContent()
  setSelection(kind, id)
  // A note asked for from elsewhere: make its row visible under the filters.
  if (id) sidebarRef.value?.reveal(`${kind}:${id}`)
}

function selectFirst() {
  const wanted = initialId && notes.value.some((n) => n.id === initialId) ? initialId : null
  setSelectionTo(wanted ? { kind: 'secret', id: wanted } : visible.value[0])
}

/** The selected note vanished (deleted here or on another synced device). */
function dropSelection() {
  if (editing.value && !creatingNew.value) clearDraft()
  hideContent()
  setSelectionTo(visible.value[0])
}

/** The row after the selected one (else before): it takes over when the note is deleted. */
const nextKey = computed(() => {
  const list = visible.value
  const i = list.findIndex((r) => r.kind === selectedKind.value && r.id === selectedId.value)
  if (i < 0) return null
  return (list[i + 1] ?? list[i - 1])?.key ?? null
})

/** Select the row with `key`, else the first one. */
function selectKey(key: string | null) {
  setSelectionTo(visible.value.find((r) => r.key === key) ?? visible.value[0])
}

// Out of All: a selected regular note leaves the list (the host asked about its edit first).
watch(
  () => props.includeRegular,
  (on) => {
    if (!on && selectedKind.value === 'note') setSelectionTo(visible.value.find((r) => r.kind === 'secret'))
  },
)

/** Make secret from a regular note in All: show it in the vault (null: the vault locked meanwhile). */
async function onMadeSecret(id: string | null) {
  await refresh()
  if (id) await select('secret', id)
}

// ── Reveal / copy ──────────────────────────────────────────────────────────────

const content = ref<string | null>(null)
const revealing = ref(false)
let hideTimer: ReturnType<typeof setInterval> | null = null
/** When the content was revealed, and the clock the countdown reads (ticks once a second). */
const revealedAt = ref(0)
const now = ref(Date.now())
const hideIn = computed(() => revealCountdown(revealedAt.value, now.value, REVEAL_SECS))

function hideContent() {
  content.value = null
  if (hideTimer) clearInterval(hideTimer)
  hideTimer = null
}

async function reveal() {
  const id = selectedId.value
  if (!id || revealing.value) return
  revealing.value = true
  try {
    const text = await secretNoteReveal(id)
    if (selectedId.value !== id) return
    content.value = text
    if (hideTimer) clearInterval(hideTimer)
    revealedAt.value = now.value = Date.now()
    // Wall-clock based: a throttled timer in a background window still hides on time.
    hideTimer = setInterval(() => {
      now.value = Date.now()
      if (hideIn.value === 0) hideContent()
    }, 1000)
  } catch (e) {
    toast.error(errText(e))
    await refresh()
  } finally {
    revealing.value = false
  }
}

async function copy() {
  if (!selectedId.value) return
  try {
    const secs = await secretNoteCopy(selectedId.value)
    toast.success(t('secretNotes.copied', { n: secs }))
  } catch (e) {
    toast.error(errText(e))
    await refresh()
  }
}

// ── Edit / create ─────────────────────────────────────────────────────────────

const editing = ref(false)
/** Writing a new note (not yet in the vault). */
const creatingNew = ref(false)
const draftTitle = ref('')
const draftContent = ref('')
/** Project of the new note. */
const draftProject = ref<string | null>(null)
/** Work fields of the new note (the optional section of the create form). */
const draftFields = ref<NoteWorkFields>({ ...EMPTY_WORK })
/** What the editor started from, the yardstick for `dirty`. */
let storedTitle = ''
let storedContent = ''
const saving = ref(false)
const titleRef = ref<InstanceType<typeof Input> | null>(null)
const contentRef = ref<InstanceType<typeof Textarea> | null>(null)

const tooLarge = computed(() => contentBytes(draftContent.value) > MAX_SECRET_CONTENT)
const canSave = computed(
  () => !tooLarge.value && !!(draftTitle.value.trim() || draftContent.value.trim()),
)
const dirty = computed(
  () => editing.value && (draftTitle.value !== storedTitle || draftContent.value !== storedContent),
)

function clearDraft() {
  editing.value = false
  creatingNew.value = false
  draftTitle.value = ''
  draftContent.value = ''
  draftFields.value = { ...EMPTY_WORK }
  storedTitle = ''
  storedContent = ''
}

/** An unsaved draft cut off by a lock. Memory only — never stored anywhere. */
interface HeldDraft {
  /** null = a new note. */
  id: string | null
  title: string
  content: string
  projectId: string | null
  /** The new note's work fields (an edited note keeps its own). */
  fields: NoteWorkFields
  storedTitle: string
  storedContent: string
}
let heldDraft: HeldDraft | null = null

function holdDraft() {
  heldDraft = {
    id: creatingNew.value ? null : selectedId.value,
    title: draftTitle.value,
    content: draftContent.value,
    // The note list is already emptied by the lock: an edited note keeps its own project.
    projectId: creatingNew.value ? draftProject.value : null,
    fields: creatingNew.value ? draftFields.value : { ...EMPTY_WORK },
    storedTitle,
    storedContent,
  }
  toast.info(t('secretNotes.draftHeld'))
}

/** Reopen the held draft after unlock; its note gone (another device), as a new note. */
function restoreDraft() {
  const d = heldDraft
  heldDraft = null
  if (!d) return
  const exists = d.id !== null && notes.value.some((n) => n.id === d.id)
  hideContent()
  creatingNew.value = !exists
  if (exists) setSelection('secret', d.id)
  storedTitle = exists ? d.storedTitle : ''
  storedContent = exists ? d.storedContent : ''
  draftTitle.value = d.title
  draftContent.value = d.content
  draftProject.value = d.projectId
  draftFields.value = exists ? { ...EMPTY_WORK } : d.fields
  editing.value = true
  toast.info(t('secretNotes.draftRestored'))
  focusEditor()
}

/** Leaving unsaved edits takes a confirm; true = go ahead. */
async function confirmDiscard(): Promise<boolean> {
  if (regularRef.value?.hasUnsavedEdit()) return regularRef.value.confirmDiscard()
  if (!dirty.value && !heldDraft) return true
  return confirm({
    title: t('item.confirm.discardTitle'),
    message: t('item.confirm.discardMessage'),
    confirmLabel: t('item.confirm.discard'),
  })
}

function focusEditor() {
  nextTick(() => {
    const el = draftTitle.value ? contentRef.value?.$el : titleRef.value?.$el
    ;(el as HTMLElement | undefined)?.focus()
  })
}

async function startCreate() {
  const scoped = projectFilter.value && projectFilter.value !== NO_PROJECT ? projectFilter.value : null
  // All: "+ New" is a regular note, written in the capture window.
  if (props.includeRegular) {
    void openItemCreateWindow({ projectId: scoped ?? contextProjectId.value })
    return
  }
  if (!(await confirmDiscard())) return
  clearDraft()
  hideContent()
  creatingNew.value = true
  draftProject.value = scoped ?? contextProjectId.value
  editing.value = true
  focusEditor()
}

async function startEdit() {
  const id = selectedId.value
  if (!id || editing.value) return
  try {
    const text = await secretNoteReveal(id)
    if (selectedId.value !== id) return
    hideContent()
    storedTitle = selected.value?.title ?? ''
    storedContent = text
    draftTitle.value = storedTitle
    draftContent.value = storedContent
    creatingNew.value = false
    editing.value = true
    focusEditor()
  } catch (e) {
    toast.error(errText(e))
    await refresh()
  }
}

async function cancelEdit() {
  if (!(await confirmDiscard())) return
  clearDraft()
}

async function save() {
  if (saving.value || !canSave.value) return
  saving.value = true
  try {
    if (creatingNew.value) {
      // Only a section with something set seals fields; untouched = none.
      const fields = Object.keys(patchFor(EMPTY_WORK, draftFields.value)).length ? draftFields.value : null
      const m = await secretNoteCreate(draftTitle.value.trim(), draftContent.value, draftProject.value, fields)
      setSelection('secret', m.id)
    } else if (selectedId.value) {
      await secretNoteUpdate(selectedId.value, draftTitle.value.trim(), draftContent.value)
    }
    clearDraft()
    await refresh()
  } catch (e) {
    toast.error(errText(e))
    if (vaultError(e).code === 'vault_locked') await refresh()
  } finally {
    saving.value = false
  }
}

function onEditorKeydown(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return
  if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
    e.preventDefault()
    void save()
  } else if (e.key === 'Escape') {
    e.preventDefault()
    void cancelEdit()
  }
}

// Typing keeps the vault open: the backend locks after its idle time without calls.
let lastTouch = 0
watch([draftTitle, draftContent], () => {
  if (!editing.value || Date.now() - lastTouch < 30_000) return
  lastTouch = Date.now()
  vaultTouch().catch(() => void refresh())
})

async function setProject(projectId: string | null) {
  if (creatingNew.value) {
    draftProject.value = projectId
    return
  }
  const id = selectedId.value
  if (!id || projectId === (selected.value?.project_id ?? null)) return
  try {
    await secretNoteSetProject(id, projectId)
    await refresh()
  } catch (e) {
    toast.error(errText(e))
  }
}

/** Status / priority / deadline from the header row: no Reveal, the content is never fetched. */
async function setFields(patch: NoteFieldsPatch) {
  const id = selectedId.value
  if (!id || !Object.keys(patch).length) return
  try {
    const m = await secretNoteSetFields(id, patch)
    // Shown at once; the vault's changed event refreshes the list behind it.
    notes.value = notes.value.map((n) => (n.id === m.id ? m : n))
  } catch (e) {
    toast.error(t('noteFields.saveFailed', { error: errText(e) }))
    if (vaultError(e).code === 'vault_locked') await refresh()
  }
}

async function remove() {
  const m = selected.value
  if (!m) return
  const ok = await confirm({
    title: t('secretNotes.delete.title'),
    message: t('secretNotes.delete.message', { title: m.title || t('secretNotes.untitled') }),
    confirmLabel: t('common.delete'),
    variant: 'destructive',
  })
  if (!ok) return
  // The next row takes the selection.
  const next = nextKey.value
  try {
    await secretNoteDelete(m.id)
    hideContent()
    clearDraft()
    selectKey(next)
    await refresh()
  } catch (e) {
    toast.error(errText(e))
  }
}

// ── Merge older vaults ─────────────────────────────────────────────────────────

const mergePassword = ref('')
const merging = ref(false)

async function merge() {
  if (merging.value || !mergePassword.value) return
  merging.value = true
  try {
    const n = await vaultMergeOld(mergePassword.value)
    mergePassword.value = ''
    toast.success(t('secretNotes.merge.done', { n }))
    await refresh()
  } catch (e) {
    toast.error(errText(e))
  } finally {
    merging.value = false
  }
}

// ── Change password (dialog) ───────────────────────────────────────────────────

const passwordDialog = ref(false)
/** Unlocked with the recovery key: a new password is due (no current one, no closing). */
const mustChangePassword = ref(false)

function openPasswordDialog(forced = false) {
  mustChangePassword.value = forced
  passwordDialog.value = true
}

/** `force` also closes a mandatory dialog (the vault locked under it). */
function closePasswordDialog(force = false) {
  if (mustChangePassword.value && !force) return
  passwordDialog.value = false
  mustChangePassword.value = false
}

function onPasswordChanged(key: string) {
  closePasswordDialog(true)
  // A new vault: the old recovery key opens nothing any more.
  recoveryKey.value = key
}

// ── Screen ───────────────────────────────────────────────────────────────────

const autoLockMinutes = computed(() => parseAutoLockMinutes(Math.round((status.value?.auto_lock_secs ?? 0) / 60)))

async function setAutoLock(minutes: number) {
  try {
    await vaultSetAutoLock(minutes)
    await refresh()
  } catch (e) {
    toast.error(errText(e))
  }
}

// While the vault is open in the main window, the selection bar and Translate stay off
// (components/SelectionToolbar via composables/useVaultOpenGuard): the webview also
// renders Session text and other pages.
if (props.mode === 'main') {
  watch(unlocked, (open) => setVaultOpenHere(open), { immediate: true })
}

/** Leaving with unsaved edits asks first; true = go ahead, and the draft is dropped. */
async function confirmLeave(): Promise<boolean> {
  if (!(await confirmDiscard())) return false
  clearDraft()
  heldDraft = null
  return true
}

/** Opened again from the app: re-point the project scope and / or select a note. */
function applySelect(p: SecretNotesWindowSelect) {
  if (p.projectId !== undefined) {
    contextProjectId.value = p.projectId ?? null
    projectFilter.value = p.projectId ?? ''
  }
  if (p.id) void refresh().then(() => select('secret', p.id ?? null))
}

defineExpose({
  /** Unsaved edits, or a draft the lock cut off. */
  hasUnsaved: () => dirty.value || !!heldDraft || !!regularRef.value?.hasUnsavedEdit(),
  confirmDiscard,
  /** Leaving All: an unsaved edit of the selected regular note is asked about. */
  confirmDropRegular: async () => (await regularRef.value?.confirmDiscard()) ?? true,
  confirmLeave,
  hideContent,
  lockNow,
  applySelect,
  unlocked,
})

const unlisten: UnlistenFn[] = []

onMounted(async () => {
  void projects.fetchProjects()
  try {
    unlisten.push(
      await onVaultChanged(() => void refresh()),
      // Revealed content hides as soon as the window loses focus.
      await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (!focused) hideContent()
      }),
    )
  } catch {
    /* running outside the Tauri shell */
  }
  await refresh()
  if (status.value?.unlocked) selectFirst()
})

onBeforeUnmount(() => {
  unlisten.forEach((off) => off())
  forgetOpen()
  if (props.mode === 'main') setVaultOpenHere(false)
})
</script>

<template>
  <div class="flex h-full w-full min-w-0 overflow-hidden bg-background text-foreground">
    <VaultGate
      v-if="!unlocked"
      :status="status"
      :load-error="loadError"
      :recovery-key="recoveryKey"
      @created="onCreated"
      @unlocked="onUnlocked"
      @ack-recovery="recoveryKey = null; selectFirst()"
    />

    <template v-else-if="status">
      <SecretNotesSidebar
        ref="sidebarRef"
        v-model:search="search"
        v-model:project="projectFilter"
        v-model:merge-password="mergePassword"
        :rows="rows"
        :scope="includeRegular ? 'all' : 'secret'"
        :empty-vault="rows.length === 0"
        :selected-key="creatingNew || !selectedId ? null : `${selectedKind}:${selectedId}`"
        :project-options="projectOptions"
        :project-names="projectNames"
        :pinned="!!pinned"
        :legacy-count="status.legacy_count"
        :pending-count="status.pending_count"
        :merging="merging"
        :auto-lock-minutes="autoLockMinutes"
        :show-pin="mode === 'window'"
        @select="select($event.kind, $event.id)"
        @add="startCreate"
        @reorder="reorder"
        @toggle-pin="emit('togglePin')"
        @set-auto-lock="setAutoLock"
        @lock="lockNow"
        @merge="merge"
        @change-password="openPasswordDialog()"
      />

      <RegularNoteDetail
        v-if="regularId"
        ref="regularRef"
        :key="regularId"
        :note-id="regularId"
        :next-key="nextKey"
        @removed="selectKey"
        @gone="selectKey(null)"
        @open-secret="onMadeSecret"
      />

      <section v-else-if="creatingNew || selected" class="flex min-w-0 flex-1 flex-col">
        <SecretNoteHeader
          :note="creatingNew ? null : selected"
          :project-id="creatingNew ? draftProject : selected?.project_id ?? null"
          :editing="editing"
          :can-save="canSave"
          :saving="saving"
          :revealed="content !== null"
          :revealing="revealing"
          @edit="startEdit"
          @cancel-edit="cancelEdit"
          @save="save"
          @set-project="setProject"
          @set-fields="setFields"
          @reveal="reveal"
          @hide="hideContent"
          @copy="copy"
          @delete="remove"
        />

        <!-- Editing: the fields fill the pane. -->
        <div v-if="editing" class="flex min-h-0 flex-1 flex-col px-5 py-4" @keydown="onEditorKeydown">
          <Input
            ref="titleRef"
            v-model="draftTitle"
            class="mb-2 shrink-0 font-medium"
            autocomplete="off"
            spellcheck="false"
            :placeholder="t('item.titlePlaceholder')"
          />
          <Textarea
            ref="contentRef"
            v-model="draftContent"
            class="min-h-[8rem] flex-1 resize-none font-mono leading-relaxed"
            autocomplete="off"
            autocorrect="off"
            autocapitalize="off"
            spellcheck="false"
            :placeholder="t('secretNotes.contentPlaceholder')"
          />
          <p v-if="tooLarge" class="mt-2 shrink-0 text-2xs text-destructive">{{ t('secretNotes.errors.too_large') }}</p>
          <div v-else class="mt-2 flex shrink-0 justify-end">
            <InfoTip :text="t('secretNotes.editHint', { save: '⌘/Ctrl+Enter', esc: 'Esc' })" />
          </div>
          <NoteFieldsSection v-if="creatingNew" v-model="draftFields" class="mt-2 shrink-0" />
        </div>

        <!-- Reading: hidden until revealed. -->
        <div v-else class="min-h-0 flex-1 overflow-y-auto px-5 py-4">
          <template v-if="content !== null">
            <p class="mb-2 flex items-center gap-1.5 text-xs text-muted-foreground" aria-live="off">
              <Timer class="h-4 w-4 shrink-0" aria-hidden="true" />
              {{ t('secretNotes.autoHideIn', { n: hideIn }) }}
            </p>
            <pre class="select-text whitespace-pre-wrap break-words font-mono text-sm leading-relaxed">{{ content }}</pre>
          </template>
          <button
            v-else
            type="button"
            class="flex w-full cursor-pointer flex-col items-center gap-1.5 rounded-md border border-dashed border-border/70 px-4 py-8 text-muted-foreground transition-colors hover:border-primary/50 hover:bg-accent/30 hover:text-foreground"
            :disabled="revealing"
            @click="reveal"
          >
            <Eye class="h-4 w-4" />
            <span class="font-mono text-xs tracking-widest">••••••••••••</span>
            <span class="text-2xs">{{ t('secretNotes.clickToReveal') }}</span>
          </button>
          <p class="mt-3 text-2xs text-muted-foreground">{{ t('secretNotes.revealHint', { n: REVEAL_SECS }) }}</p>
        </div>
      </section>

      <div v-else class="flex min-w-0 flex-1 items-center justify-center p-6">
        <div class="text-center">
          <div class="mx-auto mb-3 flex h-12 w-12 items-center justify-center rounded-xl bg-muted">
            <ShieldCheck class="h-6 w-6 text-muted-foreground" />
          </div>
          <p class="max-w-xs text-xs text-muted-foreground">{{ t('secretNotes.noSelection') }}</p>
        </div>
      </div>
    </template>

    <!-- Change password: re-encrypts the vault under a new key. -->
    <VaultPasswordDialog
      :open="passwordDialog"
      :forced="mustChangePassword"
      @close="closePasswordDialog()"
      @changed="onPasswordChanged"
      @failed="refresh"
    />

  </div>
</template>
