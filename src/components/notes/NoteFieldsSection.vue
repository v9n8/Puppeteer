<script setup lang="ts">
// The optional task part of a "new note" form (quick capture, the secret note create
// form): a collapsed disclosure that opens onto the work-field row. It edits a draft
// (v-model) — the host saves the fields together with the note.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronRight } from 'lucide-vue-next'
import NoteFieldRow from '@/components/notes/NoteFieldRow.vue'
import type { NoteFieldsPatch, NoteWorkFields } from '@/lib/noteWork'

const fields = defineModel<NoteWorkFields>({ required: true })

withDefaults(defineProps<{ disabled?: boolean }>(), { disabled: false })

const { t } = useI18n()

const open = ref(false)

function apply(patch: NoteFieldsPatch) {
  fields.value = { ...fields.value, ...patch }
}
</script>

<template>
  <div class="space-y-2">
    <button
      type="button"
      class="inline-flex cursor-pointer items-center gap-1 rounded text-2xs font-medium text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      :aria-expanded="open"
      @click="open = !open"
    >
      <ChevronRight class="h-3.5 w-3.5 shrink-0 transition-transform" :class="open && 'rotate-90'" />
      {{ t('noteFields.taskSection') }}
    </button>
    <NoteFieldRow v-if="open" :fields="fields" :disabled="disabled" @patch="apply" />
  </div>
</template>
