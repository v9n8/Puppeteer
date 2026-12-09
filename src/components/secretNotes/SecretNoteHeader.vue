<script setup lang="ts">
// Header of a secret note in the Notes panel (notes/NotePanelHeader), the sibling of
// items/ItemHeader:
//
//   🔒 Secret · project · updated <age>   [👁 Reveal / Hide] [⧉ Copy] [✎ Edit] [🗑] | [×]
//
// The crumb's tooltip has the dates and that the note is encrypted. While editing it
// reads 🔒 "Editing", while writing a new note 🔒 "New secret note", with × only (the
// form's footer saves or cancels). The title and the fields live in the body
// (SecretNoteDetail).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Copy, Eye, EyeOff, Pencil, Trash2 } from 'lucide-vue-next'
import { Button, Spinner } from '@/components/ui'
import NotePanelHeader from '@/components/notes/NotePanelHeader.vue'
import { formatFullDate } from '@/lib/slackThreadUtils'
import type { SecretNoteMeta } from '@/lib/secretVault'
import { useProjectsStore } from '@/stores/projects'

const props = defineProps<{
  /** The selected note; null while writing a new one. */
  note: SecretNoteMeta | null
  editing: boolean
  /** The content is on screen. */
  revealed: boolean
  revealing: boolean
}>()

const emit = defineEmits<{
  edit: []
  reveal: []
  hide: []
  copy: []
  delete: []
  close: []
}>()

const { t } = useI18n()
const projects = useProjectsStore()

const crumb = computed(() =>
  props.note
    ? {
        projectName: projects.projects.find((p) => p.id === props.note?.project_id)?.name ?? t('item.noProject'),
        editedAt: props.note.updated_at,
      }
    : undefined,
)

const metaTitle = computed(() => {
  const n = props.note
  if (!n) return t('secretNotes.newMeta')
  const lines = [t('item.createdAt', { date: formatFullDate(n.created_at) })]
  if (n.updated_at !== n.created_at) lines.push(t('item.updatedAt', { date: formatFullDate(n.updated_at) }))
  lines.push(t('secretNotes.metaEncrypted'))
  return lines.join('\n')
})
</script>

<template>
  <NotePanelHeader
    v-if="!note || editing"
    secret
    :title="note ? t('item.panel.editing') : t('secretNotes.newTitle')"
    :hint="metaTitle"
    @close="emit('close')"
  />
  <NotePanelHeader v-else secret :crumb="crumb" :hint="metaTitle" @close="emit('close')">
    <Button
      :variant="revealed ? 'primary' : 'outline'"
      size="icon"
      class="shrink-0"
      :aria-pressed="revealed"
      :disabled="revealing"
      :title="revealed ? t('secretNotes.hide') : t('secretNotes.reveal')"
      :aria-label="revealed ? t('secretNotes.hide') : t('secretNotes.reveal')"
      @click="revealed ? emit('hide') : emit('reveal')"
    >
      <Spinner v-if="revealing" size="sm" />
      <component :is="revealed ? EyeOff : Eye" v-else class="h-3.5 w-3.5" />
    </Button>
    <Button
      variant="outline"
      size="icon"
      class="shrink-0"
      :title="t('secretNotes.copy')"
      :aria-label="t('secretNotes.copy')"
      @click="emit('copy')"
    >
      <Copy class="h-3.5 w-3.5" />
    </Button>
    <Button variant="outline" size="sm" class="shrink-0" :title="t('item.editTitle')" @click="emit('edit')">
      <Pencil class="h-3.5 w-3.5" />
      {{ t('item.edit') }}
    </Button>
    <Button
      variant="destructive-ghost"
      size="icon"
      class="shrink-0"
      :title="t('common.delete')"
      :aria-label="t('common.delete')"
      @click="emit('delete')"
    >
      <Trash2 class="h-3.5 w-3.5" />
    </Button>
  </NotePanelHeader>
</template>
