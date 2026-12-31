<script setup lang="ts">
// The detail of one regular note in the Notes panel — header, title, field row,
// the markdown body or the panel's form — with everything done to that note:
// rename, edit, project and work fields, delete, Make secret, Copy ID and the
// linked sessions. Shared by the Notes list (components/items/ItemListPane.vue,
// scope Regular) and the merged list of scope All
// (components/secretNotes/SecretNotesPane.vue), so a regular note reads and edits
// the same in both. The host keys it by note id: another note is a fresh detail.
//
// ✎ edits in the panel, ⌘/Ctrl+Enter saves, Esc cancels, clicking the title
// renames, × closes the panel (`close`: the host asks about unsaved edits).
// Sessions live in the main window: opening a linked one or starting a new one
// is a request to it (WINDOW_OPEN_RUN / WINDOW_NEW_SESSION, App.vue).
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit as emitEvent } from '@tauri-apps/api/event'
import ItemHeader from '@/components/items/ItemHeader.vue'
import ItemBody from '@/components/items/ItemBody.vue'
import ItemFields from '@/components/items/ItemFields.vue'
import FindBar from '@/components/FindBar.vue'
import LinkedSessionsMenu from '@/components/sessions/LinkedSessionsMenu.vue'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { backendErrorText, errorCode } from '@/lib/backendError'
import { saveRescuedDraft } from '@/lib/noteDraftRescue'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useTrashToast } from '@/composables/useTrashToast'
import { usePageFind } from '@/composables/usePageFind'
import { useFeaturesStore } from '@/stores/features'
import { useNotesStore, type Note } from '@/stores/notes'
import { ITEM_CHANGED, type ItemKind } from '@/lib/itemWindow'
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
import { restoreNotes } from '@/lib/noteTrash'
import { secretNoteFromNote, vaultError } from '@/lib/secretVault'
import { invoke } from '@/lib/tauri'
import { logIgnored } from '@/lib/globalErrors'

const props = defineProps<{
  noteId: string
  /** The row that takes the selection once this note is deleted, handed back by `removed`. */
  nextKey: string | null
}>()

const emit = defineEmits<{
  /** Deleted from here; `nextKey` was the host's pick for the next selection. */
  removed: [nextKey: string | null]
  /** Deleted elsewhere (another window, the AI): an unsaved draft went to the clipboard. */
  gone: []
  /** Moved into the vault (`id` = the secret note), or null: the vault is locked or missing. */
  openSecret: [id: string | null]
  /** × in the header. */
  close: []
}>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const trashToast = useTrashToast()
const { confirm } = useConfirm()
const notes = useNotesStore()
const features = useFeaturesStore()

/** What this detail shows, for the link commands and ITEM_CHANGED. */
const kind: ItemKind = 'note'
/** "Make secret": into the vault, then shown there. */
const canSecret = computed(() => features.allows('note.makeSecret'))

const item = computed<Note | null>(() => notes.notes.find((n) => n.id === props.noteId) ?? null)

/** Sessions linked to the note. */
const links = ref<SessionLink[]>([])
let linksSeq = 0
async function loadLinks() {
  const seq = ++linksSeq
  try {
    const list = await listTargetRuns({ kind, id: props.noteId })
    if (seq === linksSeq) links.value = list
  } catch {
    /* an extra: keep what is shown */
  }
}

const editing = ref(false)
const renaming = ref(false)
const bodyRef = ref<InstanceType<typeof ItemBody> | null>(null)

// ⌘F searches the note's markdown as it reads (not its form); an edit re-renders it,
// which detaches the old matches.
const find = usePageFind(computed(() => (editing.value ? null : bodyRef.value?.readEl ?? null)))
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

/** Set while this detail deletes the note: its vanishing is then not "deleted elsewhere". */
let removing = false

// The note vanished (deleted elsewhere or by the AI). An unsaved draft is not
// dropped silently: it goes to the clipboard, else it is kept for the New note form.
watch(item, (now, before) => {
  if (now || !before || removing) return
  if (editing.value && bodyRef.value?.dirty) void rescueDraft(bodyRef.value.draftText(), 'deleted')
  editing.value = false
  emit('gone')
})

async function rescueDraft(text: string, why: 'deleted' | 'locked') {
  const [copied, kept, lost] = why === 'deleted'
    ? ['item.deletedNoteDraftCopied', 'item.deletedNoteDraftKept', 'item.deletedNoteDraftLost']
    : ['notesScope.lockedDraftCopied', 'notesScope.lockedDraftKept', 'notesScope.lockedDraftLost']
  try {
    await navigator.clipboard.writeText(text)
    toast.info(t(copied))
  } catch {
    // The webview refuses the clipboard to a window without focus: keep the text for the New note form.
    toast.error(t(saveRescuedDraft(text, why) ? kept : lost))
  }
}

// ── Writes ──────────────────────────────────────────────────────────────────

/** Tell the other webviews (other windows, the main window's picker / menus). */
function announce() {
  emitEvent(ITEM_CHANGED, { kind }).catch((err) => logIgnored('notes.fieldChanged', err))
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
  toastError(notes.failure, { fallback: t(key, { error: notes.error }) })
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
    toastError(notes.failure, { fallback: t('noteFields.saveFailed', { error: notes.error }) })
    notes.error = null
    return
  }
  announce()
}

/** The name the note shows: its title, else its first line. */
function noteName(it: Note): string {
  return it.title.trim() || firstLine(it.content) || t('item.untitled')
}

/** To the Trash without a confirm (the toast's Undo restores it); an unsaved draft still asks. */
async function remove() {
  const it = item.value
  if (!it || !(await confirmDiscard())) return
  const next = props.nextKey
  editing.value = false
  notes.error = null
  removing = true
  await notes.remove(it.id)
  removing = false
  // The store put the note back: it stays selected.
  if (toastWriteError('item.deleteFailed')) return
  emit('removed', next)
  announce()
  trashToast.movedToTrash(noteName(it), () => restoreNotes(invoke, [it.id]))
}

/** Move the note into the vault (the vault must be unlocked), then show it there. */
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
    removing = true
    await notes.fetchNotes()
    removing = false
    toast.success(t('secretNotes.makeSecret.done'))
    emit('openSecret', moved.id)
  } catch (e) {
    removing = false
    const { code } = vaultError(e)
    if (code === 'vault_locked' || code === 'vault_missing') {
      toast.info(t(`secretNotes.makeSecret.${code === 'vault_locked' ? 'needUnlock' : 'needVault'}`))
      emit('openSecret', null)
    } else if (code) {
      toastError(e, { fallback: t(`secretNotes.errors.${code}`) })
    } else {
      toastError(e, { summary: t('secretNotes.makeSecret.failed') })
    }
  }
}

const copiedId = ref(false)
async function copyId() {
  try {
    await navigator.clipboard.writeText(props.noteId)
    copiedId.value = true
    setTimeout(() => (copiedId.value = false), 1500)
    toast.success(t('item.idCopied'))
  } catch (e) {
    toast.error(t('common.copyFailed'), undefined, undefined, backendErrorText(e, t))
  }
}

// ── Linked sessions ─────────────────────────────────────────────────────────

function openRun(link: SessionLink) {
  emitEvent(WINDOW_OPEN_RUN, { projectId: link.projectId, runId: link.runId } satisfies WindowOpenRun).catch(
    () => {},
  )
}

async function unlinkRun(link: SessionLink) {
  const snapshot = links.value.slice()
  links.value = links.value.filter((l) => l.runId !== link.runId)
  try {
    await unlinkTargetRun({ kind, id: props.noteId }, link.runId)
  } catch (e) {
    links.value = snapshot
    toastError(e, { fallback: t('sessionLink.unlinkFailed', { error: errorCode(e).detail }) })
  }
}

async function linkRun(runId: string) {
  try {
    await linkTargetRun({ kind, id: props.noteId }, runId, 'manual')
    await loadLinks()
  } catch (e) {
    toastError(e, { fallback: t('sessionLink.linkFailed', { error: errorCode(e).detail }) })
  }
}

/**
 * Ask the main window for a new session in the note's project, its composer
 * prefilled with the note's reference; it links the note once the run exists.
 */
function newSession() {
  const it = item.value
  if (!it) return
  if (!it.project_id) {
    toast.info(t('item.needProject'))
    return
  }
  const title = noteName(it)
  emitEvent(WINDOW_NEW_SESSION, {
    projectId: it.project_id,
    text: linkReference(kind, it.id, title),
    target: { kind, id: it.id },
  } satisfies WindowNewSession).catch((e) => toastError(e, { summary: t('item.newSessionFailed') }))
}

onMounted(() => void loadLinks())

defineExpose({
  confirmDiscard,
  /** An edit with unsaved changes is open. */
  hasUnsavedEdit: () => editing.value && !!bodyRef.value?.dirty,
  /** Editing (saved or not): the host holds back reloads and filter changes. */
  isEditing: () => editing.value,
  /** Deleting its note: the row is already gone from the list, but the detail picks what comes next. */
  isRemoving: () => removing,
  loadLinks,
  /** The vault locked under scope All and takes this detail away: an unsaved edit goes to the clipboard. */
  rescueLockedEdit: () => {
    if (editing.value && bodyRef.value?.dirty) void rescueDraft(bodyRef.value.draftText(), 'locked')
  },
})
</script>

<template>
  <section v-if="item" class="flex min-h-0 min-w-0 flex-1 flex-col">
    <ItemHeader
      :item="item"
      :editing="editing"
      :copied-id="copiedId"
      :can-make-secret="canSecret"
      @edit="startEdit"
      @new-session="newSession"
      @copy-id="copyId"
      @make-secret="makeSecret"
      @delete="remove"
      @close="emit('close')"
    />
    <!-- Zero-height anchor: the ⌘F bar floats over the body's top edge. -->
    <div v-if="findOpen" class="relative z-20 h-0 shrink-0">
      <FindBar :find="find" class="absolute top-2 right-4" />
    </div>
    <ItemBody
      ref="bodyRef"
      :item="item"
      :editing="editing"
      :renaming="renaming"
      @saved="onSaved"
      @cancel="cancelEdit"
      @start-rename="startRename"
      @commit-rename="commitRename"
      @cancel-rename="renaming = false"
    >
      <!-- The project (edited in ItemFields, under it) decides what can be linked. -->
      <template #title-aside>
        <LinkedSessionsMenu
          class="shrink-0"
          :project-id="item.project_id"
          :links="links"
          @open-run="openRun"
          @unlink-run="unlinkRun"
          @link="linkRun"
        />
      </template>
      <template #fields>
        <ItemFields :item="item" @set-project="setProject" @set-fields="setFields" />
      </template>
    </ItemBody>
  </section>
</template>
