<script setup lang="ts">
// The "new Note" fields — deliberately UI-shell-free, hosted by ItemWindow's
// create mode (the standalone always-on-top window where notes are written).
//
// The draft it edits lives in useQuickCapture, not here, so re-rendering
// doesn't discard a half-written capture. Saving writes straight to the shared
// SQLite DB via the store and emits `saved` so the host can announce the change
// to the main window. Project and the optional task fields sit in one inline
// grid (NoteFieldRow); the task fields go in a second write after the note
// exists (add_note stays as it is). The content is the Notes panel's markdown field
// (notes/MarkdownField): rendered at rest, styled markdown while typed in.
import { computed, nextTick, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Input, AppSelect } from '@/components/ui'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useToast } from '@/composables/useToast'
import { useNotesStore } from '@/stores/notes'
import { useProjectsStore } from '@/stores/projects'
import { useQuickCapture } from '@/composables/useQuickCapture'
import { isImeKey } from '@/lib/imeKey'
import { EMPTY_WORK, patchFor, type NoteFieldsPatch, type NoteWorkFields } from '@/lib/noteWork'
import NoteFieldRow from '@/components/notes/NoteFieldRow.vue'
import MarkdownField from '@/components/notes/MarkdownField.vue'

const props = withDefaults(defineProps<{ autofocus?: boolean }>(), { autofocus: true })

const emit = defineEmits<{
  saved: []
  /** Fired on Esc so the host can dismiss itself. */
  dismiss: []
}>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const notes = useNotesStore()
const projects = useProjectsStore()
const { noteTitle, noteContent, projectId, contextProjectId, runId, clearDraft } = useQuickCapture()

const NO_PROJECT = ''

const saving = ref(false)
const fields = ref<NoteWorkFields>({ ...EMPTY_WORK })
const titleRef = ref<InstanceType<typeof Input> | null>(null)
const noteBodyRef = ref<InstanceType<typeof MarkdownField> | null>(null)

const projectOptions = computed(() => [
  { value: NO_PROJECT, label: t('item.noProject') },
  ...projects.projects.map((p) => ({ value: p.id, label: p.name })),
])

// The run backlink only survives while the capture stays on the project it came
// from — re-pointing it at another project would make the link nonsense.
const effectiveRunId = computed(() =>
  runId.value && projectId.value && projectId.value === contextProjectId.value
    ? runId.value
    : null,
)

const canSubmit = computed(() => noteTitle.value.trim().length > 0 || noteContent.value.trim().length > 0)

function applyFields(patch: NoteFieldsPatch) {
  fields.value = { ...fields.value, ...patch }
}

function focusFirstField() {
  if (!props.autofocus) return
  nextTick(() => {
    // With a title already filled in (e.g. a captured selection) the body is
    // where the user actually wants to land.
    if (noteTitle.value) noteBodyRef.value?.focus()
    else (titleRef.value?.$el as HTMLElement | undefined)?.focus()
  })
}

async function submit() {
  if (!canSubmit.value || saving.value) return
  saving.value = true
  const project = projectId.value || null
  try {
    const note = await notes.add(noteTitle.value, noteContent.value, project, effectiveRunId.value)
    const patch = patchFor(EMPTY_WORK, fields.value)
    // The note is saved either way: a failed field write is reported, and the draft
    // still clears so a retry can't create the note twice.
    if (note && Object.keys(patch).length && !(await notes.setFields(note.id, patch))) {
      toastError(notes.failure, { fallback: t('noteFields.saveFailed', { error: notes.error }) })
      notes.error = null
    }
    toast.success(t('item.noteSaved'))
    clearDraft()
    fields.value = { ...EMPTY_WORK }
    // No refocus: the host closes the window once `saved` is announced.
    emit('saved')
  } catch (e) {
    toastError(e, { summary: t('item.noteSaveFailed') })
  } finally {
    saving.value = false
  }
}

// ⌘/Ctrl+Enter saves; Esc asks the host to dismiss. Plain Enter stays a newline
// (markdown checklists and multi-line notes are the common case). The markdown
// field handles both keys itself (submit / cancel) and marks them handled.
function onKeydown(e: KeyboardEvent) {
  if (e.defaultPrevented || isImeKey(e)) return // the Esc that cancels IME text must not dismiss the form
  if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && !e.isComposing) {
    e.preventDefault()
    submit()
  } else if (e.key === 'Escape') {
    e.preventDefault()
    emit('dismiss')
  }
}

onMounted(() => {
  projects.fetchProjects()
  focusFirstField()
})

defineExpose({ submit, canSubmit, saving, focus: focusFirstField })
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col space-y-2.5" @keydown="onKeydown">
    <Input ref="titleRef" v-model="noteTitle" :placeholder="t('item.noteTitlePlaceholder')" />
    <MarkdownField
      ref="noteBodyRef"
      v-model="noteContent"
      class="flex-1"
      min-height="10rem"
      :placeholder="t('item.notePlaceholder')"
      :project-id="projectId || null"
      @submit="submit"
      @cancel="emit('dismiss')"
    />

    <NoteFieldRow :fields="fields" class="shrink-0" @patch="applyFields">
      <!-- Project link (pre-selected from the capture context) -->
      <template #project>
        <label class="block text-2xs font-medium text-muted-foreground">
          {{ t('item.projectLabel') }}
        </label>
        <AppSelect
          v-model="projectId"
          :options="projectOptions"
          variant="outline"
          size="sm"
          :placeholder="t('item.noProject')"
        />
        <p v-if="effectiveRunId" class="text-2xs text-muted-foreground">
          {{ t('item.runLinked') }}
        </p>
      </template>
    </NoteFieldRow>
  </div>
</template>
