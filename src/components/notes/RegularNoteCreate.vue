<script setup lang="ts">
// "+ New note" in the Notes panel for a regular note (scope Regular: items/ItemListPane;
// scope All: secretNotes/SecretNotesPane): title, project and work fields, one markdown
// field (notes/NoteEditorForm). Save writes the note, then its fields, as the capture
// window does (QuickCaptureForm), tells the other windows and hands the id back.
// Cancel and Esc: asked first when there is text to lose. × closes the panel (`close`:
// the host asks the same through `confirmDiscard`). Text kept after a refused clipboard
// copy (lib/noteDraftRescue) is offered back at the top: Restore or Discard.
import { onMounted, ref, computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit as emitEvent } from '@tauri-apps/api/event'
import ProjectSelect from '@/components/ProjectSelect.vue'
import NoteEditorForm from '@/components/notes/NoteEditorForm.vue'
import NoteFieldRow from '@/components/notes/NoteFieldRow.vue'
import NotePanelHeader from '@/components/notes/NotePanelHeader.vue'
import { Banner, Button, FormField } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useNotesStore } from '@/stores/notes'
import { backendErrorText } from '@/lib/backendError'
import { formatDateTime } from '@/lib/dateFormat'
import { ITEM_CHANGED } from '@/lib/itemWindow'
import { clearRescuedDraft, readRescuedDraft, saveRescuedDraft, splitDraftText } from '@/lib/noteDraftRescue'
import { EMPTY_WORK, patchFor, type NoteWorkFields } from '@/lib/noteWork'
import { logIgnored } from '@/lib/globalErrors'

const props = defineProps<{
  /** The project the note starts in (the list's project filter, else the screen's). */
  projectId: string | null
}>()

const emit = defineEmits<{
  created: [id: string]
  /** Cancelled (already asked about any text). */
  cancel: []
  /** × in the header. */
  close: []
}>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()
const notes = useNotesStore()

const title = ref('')
const content = ref('')
const project = ref<string | null>(props.projectId)
const fields = ref<NoteWorkFields>({ ...EMPTY_WORK })
const saving = ref(false)
const formRef = ref<InstanceType<typeof NoteEditorForm> | null>(null)
/** Text kept after a refused clipboard copy, read once when the form opens. */
const rescued = ref(readRescuedDraft())

/** A note may lose its title or its body, but not both; only text counts as unsaved. */
const hasText = computed(() => !!(title.value.trim() || content.value.trim()))

async function save() {
  if (!hasText.value || saving.value) return
  saving.value = true
  try {
    const note = await notes.add(title.value, content.value, project.value)
    if (!note) return
    const patch = patchFor(EMPTY_WORK, fields.value)
    // The note is saved either way: a failed field write is reported.
    if (Object.keys(patch).length && !(await notes.setFields(note.id, patch))) {
      toastError(notes.failure, { fallback: t('noteFields.saveFailed', { error: notes.error }) })
    }
    notes.error = null
    toast.success(t('item.noteSaved'))
    emitEvent(ITEM_CHANGED, { kind: 'note' }).catch((err) => logIgnored('notes.created', err))
    emit('created', note.id)
  } catch (e) {
    // The store rethrows a failed add and keeps `error` set: the form stays, the toast says why.
    toastError(e, { fallback: t('item.saveFailed', { error: backendErrorText(e, t) }) })
    notes.error = null
  } finally {
    saving.value = false
  }
}

/** Dropping the form loses its text: true = go ahead. */
async function confirmDiscard(): Promise<boolean> {
  if (!hasText.value) return true
  return confirm({
    message: t('item.capture.discardPrompt'),
    cancelLabel: t('item.capture.keepWriting'),
    confirmLabel: t('item.confirm.discard'),
  })
}

async function cancel() {
  if (saving.value || !(await confirmDiscard())) return
  emit('cancel')
}

/** The draft as markdown (the title as its heading). */
function draftText(): string {
  return title.value.trim() ? `# ${title.value.trim()}\n\n${content.value}` : content.value
}

/** The vault locked under scope All and takes the panel away: the text goes to the clipboard. */
async function rescueLocked() {
  if (!hasText.value) return
  try {
    await navigator.clipboard.writeText(draftText())
    toast.info(t('notesScope.lockedDraftCopied'))
  } catch {
    // The webview refuses the clipboard to a window without focus: keep the text for the next New note form.
    toast.error(t(saveRescuedDraft(draftText(), 'locked') ? 'notesScope.lockedDraftKept' : 'notesScope.lockedDraftLost'))
  }
}

function restoreRescued() {
  if (!rescued.value) return
  const split = splitDraftText(rescued.value.text)
  title.value = split.title
  content.value = split.content
  discardRescued()
  formRef.value?.focus()
}

function discardRescued() {
  clearRescuedDraft()
  rescued.value = null
}

onMounted(() => formRef.value?.focus())

defineExpose({ hasUnsaved: () => hasText.value, confirmDiscard, rescueLocked })
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col">
    <NotePanelHeader :title="t('item.newNote')" @close="emit('close')" />
    <!-- Restore replaces title and body, so the offer hides while there is text. -->
    <div v-if="rescued && !hasText" class="px-5 pt-3">
      <Banner tone="info">
        {{ t('item.rescuedDraft.message', { time: formatDateTime(rescued.at) }) }}
        <template #actions>
          <Button variant="outline" size="xs" @click="restoreRescued">{{ t('item.rescuedDraft.restore') }}</Button>
          <Button variant="ghost" size="xs" @click="discardRescued">{{ t('item.confirm.discard') }}</Button>
        </template>
      </Banner>
    </div>
    <NoteEditorForm
      ref="formRef"
      v-model:title="title"
      v-model:content="content"
      :saving="saving"
      :can-save="hasText"
      :save-label="t('item.saveNote')"
      :content-placeholder="t('item.notePlaceholder')"
      :project-id="project"
      @save="save"
      @cancel="cancel"
    >
      <template #fields>
        <div class="border-b border-border/60 px-5 py-3">
          <NoteFieldRow :fields="fields" @patch="fields = { ...fields, ...$event }">
            <template #project>
              <FormField :label="t('item.fieldProject')">
                <ProjectSelect v-model="project" variant="outline" size="sm" />
              </FormField>
            </template>
          </NoteFieldRow>
        </div>
      </template>
    </NoteEditorForm>
  </section>
</template>
