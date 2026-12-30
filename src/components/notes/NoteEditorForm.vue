<script setup lang="ts">
// The form of the Notes panel, for every note it writes: a regular note's edit
// (items/ItemBody) and create (notes/RegularNoteCreate), a secret note's edit and
// create (secretNotes/SecretNoteDetail). Title, the host's work fields (slot
// `fields`), one markdown field (notes/MarkdownField), then the footer
// "⌘/Ctrl + Enter · Cancel · Save". The host owns the draft (v-model) and the save.
//
// ⌘/Ctrl+Enter saves and Esc cancels anywhere in the form; a key the markdown field
// or an open menu already handled is left alone, and so is IME's.
import { nextTick, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Banner, Button, Input, Spinner } from '@/components/ui'
import MarkdownField from '@/components/notes/MarkdownField.vue'
import { isImeKey } from '@/lib/imeKey'

withDefaults(
  defineProps<{
    saving: boolean
    canSave: boolean
    saveLabel: string
    contentPlaceholder: string
    /** Secret notes: no spellcheck / autocorrect, nothing cached. */
    sensitive?: boolean
    /** Shown over the footer (a secret note too large). */
    error?: string
    /** Relative file links of the content resolve against this project. */
    projectId?: string | null
  }>(),
  { sensitive: false, error: '', projectId: null },
)

const title = defineModel<string>('title', { required: true })
const content = defineModel<string>('content', { required: true })

const emit = defineEmits<{ save: []; cancel: [] }>()

const { t } = useI18n()

const titleRef = ref<InstanceType<typeof Input> | null>(null)
const contentRef = ref<InstanceType<typeof MarkdownField> | null>(null)

function onKeydown(e: KeyboardEvent) {
  if (e.defaultPrevented || isImeKey(e)) return
  if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
    e.preventDefault()
    emit('save')
  } else if (e.key === 'Escape') {
    e.preventDefault()
    emit('cancel')
  }
}

defineExpose({
  /** With a title already there, the content is where the user wants to land. */
  focus() {
    void nextTick(() => {
      if (title.value) contentRef.value?.focus()
      else (titleRef.value?.$el as HTMLElement | undefined)?.focus()
    })
  },
})
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" @keydown="onKeydown">
    <div class="min-h-0 flex-1 overflow-y-auto">
      <div class="px-5 pt-4">
        <Input
          ref="titleRef"
          v-model="title"
          class="h-9 font-semibold"
          autocomplete="off"
          :spellcheck="sensitive ? 'false' : undefined"
          :placeholder="t('item.noteTitlePlaceholder')"
          :aria-label="t('item.noteTitlePlaceholder')"
        />
      </div>
      <slot name="fields" />
      <div class="px-5 py-3">
        <MarkdownField
          ref="contentRef"
          v-model="content"
          min-height="15rem"
          :placeholder="contentPlaceholder"
          :sensitive="sensitive"
          :project-id="projectId"
          @submit="emit('save')"
          @cancel="emit('cancel')"
        />
        <Banner v-if="error" tone="destructive" live class="mt-2">{{ error }}</Banner>
      </div>
    </div>
    <div class="flex shrink-0 items-center gap-2 border-t border-border bg-card px-3 py-2.5">
      <span class="mr-auto text-2xs text-muted-foreground">⌘/Ctrl + Enter</span>
      <Button variant="outline" size="sm" :disabled="saving" @click="emit('cancel')">
        {{ t('common.cancel') }}
      </Button>
      <Button variant="primary" size="sm" :disabled="!canSave || saving" @click="emit('save')">
        <Spinner v-if="saving" size="sm" />
        {{ saveLabel }}
      </Button>
    </div>
  </div>
</template>
