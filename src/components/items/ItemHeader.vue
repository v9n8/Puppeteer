<script setup lang="ts">
// Header of a regular note in the Notes panel (notes/NotePanelHeader):
//
//   project · updated <age>   [✎ Edit] [🗑] [⋯] | [×]
//   ⋯ = New session from this note · Copy ID · Make secret
//
// The crumb's tooltip has the created / updated dates. While editing it reads
// "Editing" with × only (the form's footer saves or cancels). The title, the
// linked Sessions menu and the fields live in the body (ItemBody, ItemFields): the
// panel is too narrow for them in this row.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, Copy, LockKeyhole, MoreHorizontal, Pencil, Plus, Trash2 } from 'lucide-vue-next'
import { Button, DropdownItem, DropdownMenu } from '@/components/ui'
import NotePanelHeader from '@/components/notes/NotePanelHeader.vue'
import { formatFullDate } from '@/lib/slackThreadUtils'
import type { Note } from '@/stores/notes'
import { useProjectsStore } from '@/stores/projects'

const props = defineProps<{
  item: Note
  editing: boolean
  /** Copy ID just fired: its icon becomes a tick. */
  copiedId: boolean
  /** A note can move into the secret notes vault (local windows only). */
  canMakeSecret?: boolean
}>()

const emit = defineEmits<{
  edit: []
  newSession: []
  copyId: []
  makeSecret: []
  delete: []
  close: []
}>()

const { t } = useI18n()
const projects = useProjectsStore()

const crumb = computed(() => ({
  projectName: projects.projects.find((p) => p.id === props.item.project_id)?.name ?? t('item.noProject'),
  editedAt: props.item.updated_at,
}))

const metaTitle = computed(() => {
  const lines = [t('item.createdAt', { date: formatFullDate(props.item.created_at) })]
  if (props.item.updated_at !== props.item.created_at) {
    lines.push(t('item.updatedAt', { date: formatFullDate(props.item.updated_at) }))
  }
  return lines.join('\n')
})
</script>

<template>
  <NotePanelHeader v-if="editing" :title="t('item.panel.editing')" @close="emit('close')" />
  <NotePanelHeader v-else :crumb="crumb" :hint="metaTitle" @close="emit('close')">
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
    <DropdownMenu align="right" class="shrink-0">
      <template #trigger>
        <Button variant="ghost" size="icon" :title="t('item.moreActions')" :aria-label="t('item.moreActions')">
          <MoreHorizontal class="h-3.5 w-3.5" />
        </Button>
      </template>
      <DropdownItem
        :disabled="!item.project_id"
        :title="item.project_id ? t('item.newSessionHint') : t('item.needProject')"
        @click="emit('newSession')"
      >
        <Plus class="h-3.5 w-3.5" />
        {{ t('item.newSessionNote') }}
      </DropdownItem>
      <!-- Label stays put: the tick and the toast carry the feedback. -->
      <DropdownItem @click="emit('copyId')">
        <component :is="copiedId ? Check : Copy" class="h-3.5 w-3.5" />
        {{ t('item.copyId') }}
      </DropdownItem>
      <DropdownItem v-if="canMakeSecret" @click="emit('makeSecret')">
        <LockKeyhole class="h-3.5 w-3.5" />
        {{ t('secretNotes.makeSecret.action') }}
      </DropdownItem>
    </DropdownMenu>
  </NotePanelHeader>
</template>
