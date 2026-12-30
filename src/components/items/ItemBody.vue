<script setup lang="ts">
// Body of a regular note in the Notes panel: the note as it reads — title (click →
// inline rename) with the host's `title-aside` (the linked Sessions menu), the host's
// fields (slot `fields`: ItemFields), the markdown — or,
// while `editing`, the panel's form (notes/NoteEditorForm) on a draft of title +
// body, plus the save itself. The fields save at once in both modes.
//
// The host drives it through `editing` / `renaming` and the exposed `save()` /
// `reset()` / `focus()`. Markdown links never navigate the webview
// (composables/useNoteLinks).
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import InlineRenameInput from '@/components/InlineRenameInput.vue'
import NoteEditorForm from '@/components/notes/NoteEditorForm.vue'
import { useMarkdown } from '@/lib/markdown'
import { firstLine } from '@/lib/itemText'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useNoteLinks } from '@/composables/useNoteLinks'
import { useSelectionSurface } from '@/composables/useSelectionSurface'
import { SCREEN_SELECTION } from '@/lib/selectionScreens'
import { useNotesStore, type Note } from '@/stores/notes'

const props = defineProps<{
  item: Note
  /** false renders the item as it reads; true renders the form. */
  editing: boolean
  /** The title is an inline rename field. */
  renaming: boolean
}>()

const emit = defineEmits<{
  /** Written to the DB; the host leaves editing and broadcasts. */
  saved: []
  /** Cancel / Esc in the form. */
  cancel: []
  startRename: []
  commitRename: [title: string]
  cancelRename: []
}>()

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()
const notes = useNotesStore()
const { renderText, loadMarkdown } = useMarkdown({ taskLists: true })
const { openLink } = useNoteLinks(() => props.item.project_id)

// What is stored — the yardstick for `dirty` and `reset`.
const storedTitle = computed(() => props.item.title)
const storedContent = computed(() => props.item.content)

const heading = computed(() => storedTitle.value.trim() || firstLine(storedContent.value) || t('item.untitled'))

// Selected text of the item as it reads can be translated, or copied as
// markdown mapped back onto what is stored. ⌘F searches it too (the host).
const readEl = ref<HTMLElement | null>(null)
useSelectionSurface({ el: readEl, allow: SCREEN_SELECTION.item, markdownSource: () => [storedContent.value] })

// Draft fields: the note's title and body.
const title = ref('')
const content = ref('')
const saving = ref(false)
const formRef = ref<InstanceType<typeof NoteEditorForm> | null>(null)

const dirty = computed(
  () => title.value !== storedTitle.value || content.value !== storedContent.value,
)

// A note may lose its title or its body, but not both.
const canSave = computed(() => !!(title.value.trim() || content.value.trim()))

/** Reload the fields from what is stored, dropping unsaved edits. */
function reset() {
  title.value = storedTitle.value
  content.value = storedContent.value
}

function focus() {
  void nextTick(() => formRef.value?.focus())
}

async function save() {
  if (!canSave.value || saving.value) return
  if (!dirty.value) {
    emit('saved')
    return
  }
  saving.value = true
  // The store swallows write errors (rolled back + `error` set): clear it first
  // so a failed save keeps the fields open instead of dropping the draft.
  notes.error = null
  try {
    await notes.update(props.item.id, title.value, content.value)
    if (notes.error) {
      toastError(notes.failure, { fallback: t('item.saveFailed', { error: notes.error }) })
      return
    }
    emit('saved')
  } finally {
    saving.value = false
  }
}

// Another item starts clean; entering the fields starts from what is stored.
watch(() => props.item.id, reset, { immediate: true })
watch(
  () => props.editing,
  (on) => {
    if (on) {
      reset()
      focus()
    }
  },
)

onMounted(loadMarkdown)

/** The unsaved fields as markdown (a note's title as its heading). */
function draftText(): string {
  return title.value.trim() ? `# ${title.value.trim()}\n\n${content.value}` : content.value
}

defineExpose({ canSave, dirty, saving, save, reset, focus, draftText, readEl })
</script>

<template>
  <!-- Editing: the panel's form. -->
  <NoteEditorForm
    v-if="editing"
    ref="formRef"
    v-model:title="title"
    v-model:content="content"
    :saving="saving"
    :can-save="canSave"
    :save-label="t('common.save')"
    :content-placeholder="t('item.notePlaceholder')"
    :project-id="item.project_id"
    @save="save"
    @cancel="emit('cancel')"
  >
    <template #fields><slot name="fields" /></template>
  </NoteEditorForm>

  <!-- Reading: title, fields, the markdown. -->
  <div v-else class="min-h-0 flex-1 overflow-y-auto">
    <div class="flex items-start gap-2 px-5 pt-4">
      <InlineRenameInput
        v-if="renaming"
        class="min-w-0 flex-1 text-base font-semibold leading-snug"
        :value="item.title"
        :placeholder="t('item.titlePlaceholder')"
        :aria-label="t('item.rename')"
        @commit="emit('commitRename', $event)"
        @cancel="emit('cancelRename')"
      />
      <h2
        v-else
        class="min-w-0 flex-1 cursor-text break-words rounded text-base font-semibold leading-snug transition-colors hover:bg-accent/50"
        :title="t('item.renameHint')"
        @click="emit('startRename')"
      >
        {{ heading }}
      </h2>
      <slot name="title-aside" />
    </div>
    <slot name="fields" />
    <div class="px-5 py-4">
      <div
        v-if="storedContent.trim()"
        ref="readEl"
        class="markdown-output text-sm"
        @click="openLink"
        v-html="renderText(storedContent)"
      />
      <p v-else class="text-sm italic text-muted-foreground">{{ t('item.empty') }}</p>
    </div>
  </div>
</template>
