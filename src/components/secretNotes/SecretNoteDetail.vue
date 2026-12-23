<script setup lang="ts">
// A secret note in the Notes panel (components/secretNotes/SecretNotesPane, which
// holds every bit of its state and makes every vault call): the header
// (SecretNoteHeader), then the panel's form (notes/NoteEditorForm) while editing or
// creating, else the note as it reads — title (click → edit), its fields, then the
// content: hidden until revealed, then rendered markdown with the countdown to
// hiding it again. The fields of a saved note save at once (no Reveal needed); a
// new note's are a draft sealed with it. So does the Public deadline reminder under
// the Deadline (PublicReminderToggle), shown only while the note has a deadline.
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Eye, Timer } from 'lucide-vue-next'
import ProjectSelect from '@/components/ProjectSelect.vue'
import NoteEditorForm from '@/components/notes/NoteEditorForm.vue'
import NoteFieldRow from '@/components/notes/NoteFieldRow.vue'
import PublicReminderToggle from '@/components/secretNotes/PublicReminderToggle.vue'
import SecretNoteHeader from '@/components/secretNotes/SecretNoteHeader.vue'
import { useMarkdown } from '@/lib/markdown'
import { useNoteLinks } from '@/composables/useNoteLinks'
import { REVEAL_SECS, type SecretNoteMeta } from '@/lib/secretVault'
import { workFields, type NoteFieldsPatch, type NoteWorkFields } from '@/lib/noteWork'

const props = defineProps<{
  /** null while creating. */
  note: SecretNoteMeta | null
  editing: boolean
  projectId: string | null
  /** The revealed content; null while hidden. */
  revealed: string | null
  /** Seconds left before the revealed content hides. */
  hideIn: number
  revealing: boolean
  canSave: boolean
  saving: boolean
  tooLarge: boolean
}>()

/** The editor's draft. */
const title = defineModel<string>('title', { required: true })
const body = defineModel<string>('body', { required: true })
/** Work fields of a new note. */
const fields = defineModel<NoteWorkFields>('fields', { required: true })
/** A new note's public deadline reminder. */
const publicReminder = defineModel<boolean>('publicReminder', { default: false })

const emit = defineEmits<{
  edit: []
  cancelEdit: []
  save: []
  setProject: [projectId: string | null]
  setFields: [patch: NoteFieldsPatch]
  setPublicReminder: [on: boolean]
  reveal: []
  hide: []
  copy: []
  delete: []
  close: []
}>()

const { t } = useI18n()
// The revealed text is rendered without the renderer's cache: it is not kept once hidden.
const { renderText, loadMarkdown } = useMarkdown({ taskLists: true })
onMounted(loadMarkdown)
const { openLink } = useNoteLinks(() => props.projectId)

const formRef = ref<InstanceType<typeof NoteEditorForm> | null>(null)

/** A saved note's fields, else the new note's draft. */
const shownFields = computed(() => (props.note ? workFields(props.note) : fields.value))

function patchFields(patch: NoteFieldsPatch) {
  if (props.note) emit('setFields', patch)
  else fields.value = { ...fields.value, ...patch }
}

/** A saved note's flag, else the new note's draft. */
const shownPublic = computed(() => (props.note ? props.note.public_reminder : publicReminder.value))

function togglePublic() {
  if (props.note) emit('setPublicReminder', !props.note.public_reminder)
  else publicReminder.value = !publicReminder.value
}

defineExpose({
  /** Focus the content when the draft has a title, else the title. */
  focusEditor: () => formRef.value?.focus(),
})
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col">
    <SecretNoteHeader
      :note="note"
      :editing="editing"
      :revealed="revealed !== null"
      :revealing="revealing"
      @edit="emit('edit')"
      @reveal="emit('reveal')"
      @hide="emit('hide')"
      @copy="emit('copy')"
      @delete="emit('delete')"
      @close="emit('close')"
    />

    <NoteEditorForm
      v-if="editing"
      ref="formRef"
      v-model:title="title"
      v-model:content="body"
      sensitive
      :saving="saving"
      :can-save="canSave"
      :save-label="note ? t('common.save') : t('item.saveNote')"
      :content-placeholder="t('secretNotes.contentPlaceholder')"
      :error="tooLarge ? t('secretNotes.errors.too_large') : ''"
      :project-id="projectId"
      @save="emit('save')"
      @cancel="emit('cancelEdit')"
    >
      <template #fields>
        <div class="border-b border-border/60 px-5 py-3">
          <NoteFieldRow :fields="shownFields" @patch="patchFields">
            <template #project>
              <label class="block text-2xs font-medium text-muted-foreground">{{ t('item.fieldProject') }}</label>
              <ProjectSelect :model-value="projectId" @update:model-value="emit('setProject', $event)" />
            </template>
            <template #deadline-extra>
              <PublicReminderToggle v-if="shownFields.due_date" :checked="shownPublic" @toggle="togglePublic" />
            </template>
          </NoteFieldRow>
        </div>
      </template>
    </NoteEditorForm>

    <div v-else-if="note" class="min-h-0 flex-1 overflow-y-auto">
      <div class="px-5 pt-4">
        <h2
          class="cursor-text break-words rounded text-base font-semibold leading-snug transition-colors hover:bg-accent/50"
          :title="t('item.editTitle')"
          @click="emit('edit')"
        >
          {{ note.title.trim() || t('secretNotes.untitled') }}
        </h2>
      </div>
      <div class="border-b border-border/60 px-5 py-3">
        <NoteFieldRow :fields="shownFields" @patch="patchFields">
          <template #project>
            <label class="block text-2xs font-medium text-muted-foreground">{{ t('item.fieldProject') }}</label>
            <ProjectSelect :model-value="projectId" @update:model-value="emit('setProject', $event)" />
          </template>
          <template #deadline-extra>
            <PublicReminderToggle v-if="shownFields.due_date" :checked="shownPublic" @toggle="togglePublic" />
          </template>
        </NoteFieldRow>
      </div>

      <div class="px-5 py-4">
        <template v-if="revealed !== null">
          <p class="mb-2 flex items-center gap-1.5 text-xs text-muted-foreground" aria-live="off">
            <Timer class="h-4 w-4 shrink-0" aria-hidden="true" />
            {{ t('secretNotes.autoHideIn', { n: hideIn }) }}
          </p>
          <div
            v-if="revealed.trim()"
            class="markdown-output select-text text-sm"
            @click="openLink"
            v-html="renderText(revealed, true)"
          />
          <p v-else class="text-sm italic text-muted-foreground">{{ t('item.empty') }}</p>
        </template>
        <button
          v-else
          type="button"
          class="flex w-full cursor-pointer flex-col items-center gap-1.5 rounded-md border border-dashed border-border/70 px-4 py-8 text-muted-foreground transition-colors hover:border-primary/50 hover:bg-accent/30 hover:text-foreground"
          :disabled="revealing"
          @click="emit('reveal')"
        >
          <Eye class="h-4 w-4" />
          <span class="font-mono text-xs tracking-widest">••••••••••••</span>
          <span class="text-2xs">{{ t('secretNotes.clickToReveal') }}</span>
        </button>
        <p class="mt-3 text-2xs text-muted-foreground">{{ t('secretNotes.revealHint', { n: REVEAL_SECS }) }}</p>
      </div>
    </div>
  </section>
</template>
