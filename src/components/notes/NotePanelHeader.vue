<script setup lang="ts">
// Top bar of the Notes panel (items/ItemHeader, secretNotes/SecretNoteHeader,
// notes/RegularNoteCreate): the crumb of a note it shows — 🔒 "Secret ·" for a
// secret note, its project, when it was last updated — or the form's title
// ("New note", "Editing"), then the host's actions (default slot) and ×.
// × closes the panel; Esc does too (notes/NotesBrowser).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { LockKeyhole, X } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { relativeAge } from '@/lib/itemText'

const props = defineProps<{
  /** The note shown: its project's name and its `updated_at`. */
  crumb?: { projectName: string; editedAt: string }
  /** The form's title, instead of a crumb. */
  title?: string
  /** A secret note: the lock and "Secret ·". */
  secret?: boolean
  /** Tooltip of the crumb or title. */
  hint?: string
}>()

const emit = defineEmits<{ close: [] }>()

const { t } = useI18n()

const label = computed(() => {
  if (!props.crumb) return props.title ?? ''
  const parts = [props.crumb.projectName, t('item.metaUpdated', { age: relativeAge(props.crumb.editedAt) })]
  if (props.secret) parts.unshift(t('notesScope.scope.secret'))
  return parts.join(' · ')
})
</script>

<template>
  <div class="flex min-h-[52px] shrink-0 items-center gap-1.5 border-b border-border px-3 py-2">
    <p
      class="flex min-w-0 flex-1 items-center gap-1.5"
      :class="crumb ? 'text-2xs text-muted-foreground' : 'text-sm font-semibold'"
      :title="hint || label"
    >
      <LockKeyhole v-if="secret" class="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <!-- Two lines before it cuts: the crumb shares the row with the actions. -->
      <span class="line-clamp-2 break-words">{{ label }}</span>
    </p>
    <slot />
    <div class="mx-0.5 h-4 w-px shrink-0 bg-border" aria-hidden="true" />
    <Button
      variant="ghost"
      size="icon-sm"
      class="shrink-0"
      :title="t('item.panel.close')"
      :aria-label="t('item.panel.close')"
      @click="emit('close')"
    >
      <X class="h-3.5 w-3.5" />
    </Button>
  </div>
</template>
