<script setup lang="ts">
// The detail of a secret note in the Notes screen (components/secretNotes/SecretNotesPane,
// which holds every bit of its state and makes every vault call): the header
// (SecretNoteHeader), then the editor while editing or creating, else the content —
// hidden until revealed, with the countdown to hiding it again. In the editor
// ⌘/Ctrl+Enter saves and Esc cancels (not the Esc that ends an IME composition).
// Neither a note nor a new one: a hint to pick or create one.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Eye, ShieldCheck, Timer } from 'lucide-vue-next'
import { InfoTip, Input, Textarea } from '@/components/ui'
import SecretNoteHeader from '@/components/secretNotes/SecretNoteHeader.vue'
import NoteFieldsSection from '@/components/notes/NoteFieldsSection.vue'
import { REVEAL_SECS, type SecretNoteMeta } from '@/lib/secretVault'
import type { NoteFieldsPatch, NoteWorkFields } from '@/lib/noteWork'

defineProps<{
  /** null while creating, or with nothing selected. */
  note: SecretNoteMeta | null
  creating: boolean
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

const emit = defineEmits<{
  edit: []
  cancelEdit: []
  save: []
  setProject: [projectId: string | null]
  setFields: [patch: NoteFieldsPatch]
  reveal: []
  hide: []
  copy: []
  delete: []
}>()

const { t } = useI18n()

const titleRef = ref<InstanceType<typeof Input> | null>(null)
const contentRef = ref<InstanceType<typeof Textarea> | null>(null)

function onEditorKeydown(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return
  if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
    e.preventDefault()
    emit('save')
  } else if (e.key === 'Escape') {
    e.preventDefault()
    emit('cancelEdit')
  }
}

defineExpose({
  /** Focus the content when the draft has a title, else the title. */
  focusEditor() {
    const el = title.value ? contentRef.value?.$el : titleRef.value?.$el
    ;(el as HTMLElement | undefined)?.focus()
  },
})
</script>

<template>
  <section v-if="creating || note" class="flex min-h-0 min-w-0 flex-1 flex-col">
    <SecretNoteHeader
      :note="note"
      :project-id="projectId"
      :editing="editing"
      :can-save="canSave"
      :saving="saving"
      :revealed="revealed !== null"
      :revealing="revealing"
      @edit="emit('edit')"
      @cancel-edit="emit('cancelEdit')"
      @save="emit('save')"
      @set-project="emit('setProject', $event)"
      @set-fields="emit('setFields', $event)"
      @reveal="emit('reveal')"
      @hide="emit('hide')"
      @copy="emit('copy')"
      @delete="emit('delete')"
    />

    <!-- Editing: the fields fill the pane. -->
    <div v-if="editing" class="flex min-h-0 flex-1 flex-col px-5 py-4" @keydown="onEditorKeydown">
      <Input
        ref="titleRef"
        v-model="title"
        class="mb-2 shrink-0 font-medium"
        autocomplete="off"
        spellcheck="false"
        :placeholder="t('item.titlePlaceholder')"
      />
      <Textarea
        ref="contentRef"
        v-model="body"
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
      <NoteFieldsSection v-if="creating" v-model="fields" class="mt-2 shrink-0" />
    </div>

    <!-- Reading: hidden until revealed. -->
    <div v-else class="min-h-0 flex-1 overflow-y-auto px-5 py-4">
      <template v-if="revealed !== null">
        <p class="mb-2 flex items-center gap-1.5 text-xs text-muted-foreground" aria-live="off">
          <Timer class="h-4 w-4 shrink-0" aria-hidden="true" />
          {{ t('secretNotes.autoHideIn', { n: hideIn }) }}
        </p>
        <pre class="select-text whitespace-pre-wrap break-words font-mono text-sm leading-relaxed">{{ revealed }}</pre>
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
