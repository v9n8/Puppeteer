<script setup lang="ts">
// The Notes screen in scope Secret or All (components/notes/NotesWorkspace.vue) — the
// vault of notes sealed with a password (backend src-tauri/src/secret_vault.rs) — in
// the Notes window or the main window, in the Notes frame (notes/NotesBrowser: the
// vault gate in the list's place while locked, VaultMenu in the toolbar,
// SecretNoteDetail in the panel, closed until a note is picked or a form opens; × / Esc
// close it). In All (`includeRegular`) the list also holds the regular notes (detail:
// items/RegularNoteDetail.vue), and "+ New note" writes a regular note in the panel
// (notes/RegularNoteCreate).
//
// No vault → setup (then the recovery key, shown once); locked → unlock with the
// password or the recovery key (which then asks for a new password). Secret notes
// are not in the notes table, so no MCP tool or agent reads them, and the backend
// refuses every other webview (this window and the main window only).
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
import NotesBrowser from '@/components/notes/NotesBrowser.vue'
import SecretNoteDetail from '@/components/secretNotes/SecretNoteDetail.vue'
import VaultGate from '@/components/secretNotes/VaultGate.vue'
import VaultListNotices from '@/components/secretNotes/VaultListNotices.vue'
import VaultMenu from '@/components/secretNotes/VaultMenu.vue'
import VaultPasswordDialog from '@/components/secretNotes/VaultPasswordDialog.vue'
import RegularNoteDetail from '@/components/items/RegularNoteDetail.vue'
import RegularNoteCreate from '@/components/notes/RegularNoteCreate.vue'
import { useConfirm } from '@/composables/useConfirm'
import { useNoteStatusChange } from '@/composables/useNoteStatusChange'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useRegularNoteRows } from '@/composables/useRegularNoteRows'
import { useProjectsStore } from '@/stores/projects'
import { useNotesStore } from '@/stores/notes'
import type { NotesSelect } from '@/lib/notesScope'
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
  secretNoteIdForReminder,
  secretNoteReveal,
  secretNoteSetFields,
  secretNoteSetProject,
  secretNoteSetPublicReminder,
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
  /** The project the screen was opened from: the default filter and "+ New" project. */
  projectId?: string | null
  /** A secret note to select once the vault is open. */
  noteId?: string | null
  /** Scope All: the regular notes join the list. */
  includeRegular?: boolean
}>()

const emit = defineEmits<{
  /** The list's project filter, for the host's address. */
  projectFilter: [projectId: string]
}>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()
const projects = useProjectsStore()
const regularNotes = useNotesStore()

const initialId = props.noteId || null
const contextProjectId = ref<string | null>(props.projectId || null)

function errText(e: unknown): string {
  const { code, wait } = vaultError(e)
  return code ? t(`secretNotes.errors.${code}`, { n: wait ?? 0 }) : backendErrorText(e, t)
}

// A vault refusal has its own message; any other error gets the translated summary
// with the error as its detail line.
function vaultToast(e: unknown, summaryKey: string) {
  const { code, wait } = vaultError(e)
  if (code) toastError(e, { fallback: t(`secretNotes.errors.${code}`, { n: wait ?? 0 }) })
  else toastError(e, { summary: t(summaryKey) })
}

// ── Vault state ──────────────────────────────────────────────────────────────

const status = ref<VaultStatus | null>(null)
const notes = ref<SecretNoteMeta[]>([])
const { changeStatus } = useNoteStatusChange(notes)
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
    // All: the gate takes a regular note's detail or create form away too.
    regularRef.value?.rescueLockedEdit()
    void regularCreateRef.value?.rescueLocked()
    forgetOpen()
  } else if (heldDraft) restoreDraft()
  else if (selectedKind.value === 'secret' && selectedId.value && !notes.value.some((n) => n.id === selectedId.value)) {
    void resolveSelection(selectedId.value)
  }
}

/** Drop everything sensitive the window holds (on lock), but an unsaved draft. */
function forgetOpen() {
  if (dirty.value) holdDraft()
  hideContent()
  clearDraft()
  creatingRegular.value = false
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

/** The toolbar's Reload: the vault, and in All the regular notes (the MCP sidecar writes without events). */
function reloadAll() {
  void refresh()
  if (props.includeRegular) void regularNotes.fetchNotes()
}

function onCreated(key: string) {
  recoveryKey.value = key
  void refresh()
}

async function onUnlocked(viaRecovery: boolean) {
  await refresh()
  // Opened with the recovery key: a new password is due before anything else.
  if (viaRecovery) openPasswordDialog(true)
  else if (!selectedId.value && !editing.value) void selectFirst()
}

// ── Toolbar: search + project filter ─────────────────────────────────────────

const search = ref('')
/** '' = all projects, NO_PROJECT = notes without one, else a project id. */
const projectFilter = ref<string>(contextProjectId.value ?? '')
watch(projectFilter, (p) => emit('projectFilter', p), { immediate: true })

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

const browserRef = ref<InstanceType<typeof NotesBrowser> | null>(null)
/** The rows the list shows (filters, search, sort and groups applied), in its order. */
const visible = computed<ListRow[]>(() => browserRef.value?.visibleRows ?? rows.value)

/** Persist a drag in the list: `ids` is every secret note in its new order. */
async function reorder(ids: string[]) {
  const byId = new Map(notes.value.map((n) => [n.id, n]))
  const next = ids.flatMap((id) => byId.get(id) ?? [])
  if (next.length !== notes.value.length) return
  notes.value = next // optimistic
  try {
    await secretNotesReorder(ids)
  } catch (e) {
    vaultToast(e, 'errors.secretNotes.reorderFailed')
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
  props.includeRegular && selectedKind.value === 'note' && !creatingNew.value && !creatingRegular.value
    ? selectedId.value
    : null,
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
  if (kind === selectedKind.value && id === selectedId.value && !creatingNew.value && !creatingRegular.value) return
  if (!(await confirmDiscard())) return
  creatingRegular.value = false
  clearDraft()
  hideContent()
  setSelection(kind, id)
  // A note asked for from elsewhere: make its row visible under the filters.
  if (id) browserRef.value?.reveal(`${kind}:${id}`)
}

/**
 * The note `asked` names: itself when listed, else the note a public deadline reminder's handle
 * resolves to once the vault is open (null: none, e.g. deleted). Locked: kept as asked.
 */
async function noteIdFor(asked: string): Promise<string | null> {
  if (notes.value.some((n) => n.id === asked)) return asked
  if (!status.value?.unlocked) return asked
  if (!/^[0-9a-f]{64}$/.test(asked)) return null
  try {
    return await secretNoteIdForReminder(asked)
  } catch (e) {
    console.warn('[SecretNotes] reminder target lookup failed', String(e))
    return null
  }
}

/** The panel opens closed: only the note the screen was opened on is selected. */
async function selectFirst() {
  // The frame stays mounted behind the gate: it holds the unlocked rows only once it re-renders.
  await nextTick()
  if (!initialId) return
  const before = selectedId.value
  const id = await noteIdFor(initialId)
  // A pick made meanwhile wins.
  if (id && selectedId.value === before && notes.value.some((n) => n.id === id)) setSelection('secret', id)
}

/** The selected id is not a listed note: a reminder's handle finds its note, anything else closes the panel. */
async function resolveSelection(asked: string) {
  const id = await noteIdFor(asked)
  if (selectedKind.value !== 'secret' || selectedId.value !== asked) return
  if (id && notes.value.some((n) => n.id === id)) setSelection('secret', id)
  else dropSelection()
}

/** The selected note vanished (deleted here or on another synced device): the panel closes. */
function dropSelection() {
  if (editing.value && !creatingNew.value) clearDraft()
  hideContent()
  setSelection('secret', null)
}

/** The row after the selected one (else before): it takes over when the note is deleted. */
const nextKey = computed(() => {
  const list = visible.value
  const i = list.findIndex((r) => r.kind === selectedKind.value && r.id === selectedId.value)
  if (i < 0) return null
  return (list[i + 1] ?? list[i - 1])?.key ?? null
})

/** Select the row with `key`; none = the panel closes. */
function selectKey(key: string | null) {
  setSelectionTo(visible.value.find((r) => r.key === key))
}

// Out of All: a selected regular note (or its create form) leaves with the list (the
// host asked about its edit first).
watch(
  () => props.includeRegular,
  (on) => {
    if (on) return
    creatingRegular.value = false
    if (selectedKind.value === 'note') setSelection('secret', null)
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
    vaultToast(e, 'errors.secretNotes.revealFailed')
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
    vaultToast(e, 'errors.secretNotes.copyFailed')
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
/** The new note's public deadline reminder. */
const draftPublic = ref(false)
/** What the editor started from, the yardstick for `dirty`. */
let storedTitle = ''
let storedContent = ''
const saving = ref(false)
const detailRef = ref<InstanceType<typeof SecretNoteDetail> | null>(null)
/** All: a regular note is written in the panel; the selection stays for its Cancel. */
const creatingRegular = ref(false)
const regularCreateRef = ref<InstanceType<typeof RegularNoteCreate> | null>(null)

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
  draftPublic.value = false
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
  /** The new note's work fields and public deadline reminder (an edited note keeps its own). */
  fields: NoteWorkFields
  publicReminder: boolean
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
    publicReminder: creatingNew.value && draftPublic.value,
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
  draftPublic.value = !exists && d.publicReminder
  editing.value = true
  toast.info(t('secretNotes.draftRestored'))
  focusEditor()
}

/** Leaving unsaved edits takes a confirm; true = go ahead. */
async function confirmDiscard(): Promise<boolean> {
  if (regularRef.value?.hasUnsavedEdit()) return regularRef.value.confirmDiscard()
  if (creatingRegular.value) return (await regularCreateRef.value?.confirmDiscard()) ?? true
  if (!dirty.value && !heldDraft) return true
  return confirm({
    title: t('item.confirm.discardTitle'),
    message: t('item.confirm.discardMessage'),
    confirmLabel: t('item.confirm.discard'),
  })
}

function focusEditor() {
  nextTick(() => detailRef.value?.focusEditor())
}

/** "+ New note": a regular note in All, else a secret one; Cancel shows the selection again. */
async function startCreate() {
  if (creatingNew.value || creatingRegular.value || !(await confirmDiscard())) return
  const scoped = projectFilter.value && projectFilter.value !== NO_PROJECT ? projectFilter.value : null
  clearDraft()
  hideContent()
  draftProject.value = scoped ?? contextProjectId.value
  if (props.includeRegular) {
    creatingRegular.value = true
    return
  }
  creatingNew.value = true
  editing.value = true
  focusEditor()
}

/** The regular note written in All: show it. */
async function onRegularCreated(id: string) {
  creatingRegular.value = false
  await select('note', id)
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
    vaultToast(e, 'errors.secretNotes.editFailed')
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
      // The switch shows only with a deadline: a cleared deadline does not seal a hidden "on".
      const publicReminder = draftPublic.value && !!draftFields.value.due_date
      const m = await secretNoteCreate(draftTitle.value.trim(), draftContent.value, draftProject.value, fields, publicReminder)
      setSelection('secret', m.id)
    } else if (selectedId.value) {
      await secretNoteUpdate(selectedId.value, draftTitle.value.trim(), draftContent.value)
    }
    clearDraft()
    await refresh()
  } catch (e) {
    vaultToast(e, 'errors.secretNotes.saveFailed')
    if (vaultError(e).code === 'vault_locked') await refresh()
  } finally {
    saving.value = false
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
    vaultToast(e, 'errors.secretNotes.moveFailed')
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
    toastError(e, { fallback: t('noteFields.saveFailed', { error: errText(e) }) })
    if (vaultError(e).code === 'vault_locked') await refresh()
  }
}

/** The public deadline reminder of the selected note: saved at once, like its fields. */
async function setPublicReminder(on: boolean) {
  const id = selectedId.value
  if (!id) return
  try {
    const m = await secretNoteSetPublicReminder(id, on)
    notes.value = notes.value.map((n) => (n.id === m.id ? m : n))
  } catch (e) {
    toastError(e, { fallback: t('noteFields.saveFailed', { error: errText(e) }) })
    if (vaultError(e).code === 'vault_locked') await refresh()
  }
}

async function remove() {
  const m = selected.value
  if (!m) return
  const title = m.title || t('secretNotes.untitled')
  const ok = await confirm({
    title: t('secretNotes.delete.title'),
    message: t('secretNotes.delete.message', { title }),
    confirmLabel: t('common.delete'),
    variant: 'destructive',
  })
  if (!ok) return
  // The next row takes the selection.
  const next = nextKey.value
  try {
    await secretNoteDelete(m.id)
    toast.success(t('secretNotes.delete.done', { title }))
    hideContent()
    clearDraft()
    selectKey(next)
    await refresh()
  } catch (e) {
    vaultToast(e, 'errors.secretNotes.deleteFailed')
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
    vaultToast(e, 'errors.secretNotes.mergeFailed')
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
    vaultToast(e, 'errors.secretNotes.autoLockFailed')
  }
}

/** Leaving with unsaved edits asks first; true = go ahead, and the draft is dropped. */
async function confirmLeave(): Promise<boolean> {
  if (!(await confirmDiscard())) return false
  clearDraft()
  heldDraft = null
  return true
}

/** Opened again from the app: re-point the project scope and / or select a note. */
function applySelect(p: Pick<NotesSelect, 'projectId' | 'id'>) {
  if (p.projectId !== undefined) {
    contextProjectId.value = p.projectId ?? null
    projectFilter.value = p.projectId ?? ''
  }
  const asked = p.id
  // A public deadline reminder names its note by a handle: resolved once the vault is open.
  if (asked) void refresh().then(async () => select('secret', await noteIdFor(asked)))
}

defineExpose({
  /** Unsaved edits, or a draft the lock cut off. */
  hasUnsaved: () =>
    dirty.value || !!heldDraft || !!regularRef.value?.hasUnsavedEdit() || !!regularCreateRef.value?.hasUnsaved(),
  confirmDiscard,
  /** Leaving All: an unsaved edit of the selected regular note (or a new one's text) is asked about. */
  confirmDropRegular: async () => (await (regularRef.value ?? regularCreateRef.value)?.confirmDiscard()) ?? true,
  confirmLeave,
  hideContent,
  lockNow,
  applySelect,
  unlocked,
  /** The host's "+ New note". */
  startCreate,
  /** The scope's note count for the host's header (null while locked). */
  total: computed(() => (unlocked.value ? rows.value.length : null)),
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
  if (status.value?.unlocked) void selectFirst()
})

onBeforeUnmount(() => {
  unlisten.forEach((off) => off())
  forgetOpen()
})
</script>

<template>
  <div class="flex h-full w-full min-w-0 overflow-hidden bg-background text-foreground">
    <NotesBrowser
      ref="browserRef"
      v-model:search="search"
      v-model:project="projectFilter"
      :rows="unlocked ? rows : []"
      :scope="includeRegular ? 'all' : 'secret'"
      :selected-key="creatingNew || creatingRegular || !selectedId ? null : `${selectedKind}:${selectedId}`"
      :project-names="projectNames"
      :project-options="projectOptions"
      :empty-store="rows.length === 0"
      :locked="!unlocked"
      :panel-open="!!(regularId || creatingNew || creatingRegular || selected)"
      :change-status="changeStatus"
      @select="select($event.kind, $event.id)"
      @reorder="(_kind, ids) => reorder(ids)"
      @reload="reloadAll"
      @close-panel="select('secret', null)"
    >
      <template #gate>
        <VaultGate
          :status="status"
          :load-error="loadError"
          :recovery-key="recoveryKey"
          @created="onCreated"
          @unlocked="onUnlocked"
          @ack-recovery="recoveryKey = null; selectFirst()"
        />
      </template>
      <template #toolbar-extra>
        <VaultMenu
          v-if="unlocked"
          :auto-lock-minutes="autoLockMinutes"
          @set-auto-lock="setAutoLock"
          @change-password="openPasswordDialog()"
        />
      </template>
      <template #before>
        <VaultListNotices
          v-if="status"
          v-model:merge-password="mergePassword"
          :legacy-count="status.legacy_count"
          :pending-count="status.pending_count"
          :merging="merging"
          @merge="merge"
        />
      </template>
      <template #empty>
        <div class="px-3 py-8 text-center">
          <p class="text-xs text-muted-foreground">{{ t('secretNotes.empty') }}</p>
          <p class="mt-1 text-2xs text-muted-foreground">{{ t('secretNotes.emptyHint') }}</p>
        </div>
      </template>

      <template #panel>
        <RegularNoteCreate
          v-if="creatingRegular"
          ref="regularCreateRef"
          :project-id="draftProject"
          @created="onRegularCreated"
          @cancel="creatingRegular = false"
          @close="select('secret', null)"
        />
        <RegularNoteDetail
          v-else-if="regularId"
          ref="regularRef"
          :key="regularId"
          :note-id="regularId"
          :next-key="nextKey"
          @removed="selectKey"
          @gone="selectKey(null)"
          @open-secret="onMadeSecret"
          @close="select('secret', null)"
        />

        <SecretNoteDetail
          v-else-if="creatingNew || selected"
          ref="detailRef"
          v-model:title="draftTitle"
          v-model:body="draftContent"
          v-model:fields="draftFields"
          v-model:public-reminder="draftPublic"
          :note="creatingNew ? null : selected"
          :editing="editing"
          :project-id="creatingNew ? draftProject : selected?.project_id ?? null"
          :revealed="content"
          :hide-in="hideIn"
          :revealing="revealing"
          :can-save="canSave"
          :saving="saving"
          :too-large="tooLarge"
          @edit="startEdit"
          @cancel-edit="cancelEdit"
          @save="save"
          @set-project="setProject"
          @set-fields="setFields"
          @set-public-reminder="setPublicReminder"
          @reveal="reveal"
          @hide="hideContent"
          @copy="copy"
          @delete="remove"
          @close="select('secret', null)"
        />
      </template>
    </NotesBrowser>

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
