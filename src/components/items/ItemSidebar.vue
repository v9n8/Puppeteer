<script setup lang="ts">
// Left pane of the Notes window — the sibling of SlackSidebar, same layout:
// search + the window's pin / reload (no custom titlebar), project filter +
// "+ New", then the notes list (notes/NoteListPanel: filters, sort, groups,
// drag to reorder). Grouped by project, a group header's 🗑 deletes the whole
// folder's shown notes — those passing the filters — after the host confirms.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  Folder,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  RotateCw,
  Search,
  StickyNote,
  Trash2,
  X,
} from 'lucide-vue-next'
import { AppSelect, Banner, Button, EmptyState, Input } from '@/components/ui'
import NoteListPanel from '@/components/notes/NoteListPanel.vue'
import type { ListRow, RowGroup } from '@/lib/noteListView'
import { listPaneClass, listPaneHeadClass } from '@/components/listDetail/rowStyles'

const props = defineProps<{
  /** Every note, unfiltered: the list filters, sorts and groups them. */
  rows: ListRow[]
  /** True when there are no items at all (vs. none matching the filters). */
  emptyStore: boolean
  selectedId: string | null
  projectOptions: { value: string; label: string }[]
  /** project id → name, for the chips and group headers. */
  projectNames: Record<string, string>
  error: string | null
  pinned: boolean
  reloading: boolean
  /** The main window's Notes screen: no pin (that belongs to the window). */
  hidePin?: boolean
  /** First load not finished: placeholders instead of the empty notice. */
  loading?: boolean
}>()

const search = defineModel<string>('search', { required: true })
const projectFilter = defineModel<string>('project', { required: true })

const emit = defineEmits<{
  select: [id: string]
  add: []
  /** Delete every item of a folder: a project id, or null for "No project". */
  deleteGroup: [projectId: string | null, label: string]
  /** Drag to reorder: every note's id in the new order. */
  reorder: [ids: string[]]
  togglePin: []
  reload: []
  retry: []
}>()

const { t } = useI18n()

const panel = ref<InstanceType<typeof NoteListPanel> | null>(null)
const selectedKey = computed(() => (props.selectedId ? `note:${props.selectedId}` : null))

const PROJECT_GROUP = 'project:'

/** A project group's 🗑: its project id, null for "No project". */
function deleteFolder(group: RowGroup, label: string) {
  const id = group.key.slice(PROJECT_GROUP.length)
  emit('deleteGroup', id === 'none' ? null : id, label)
}

defineExpose({
  /** The rows the list holds, in its order. */
  visibleRows: computed<ListRow[]>(() => panel.value?.visibleRows ?? []),
  /** Show a note opened from elsewhere (clears what hides it, expands its group). */
  reveal: (id: string) => panel.value?.reveal(`note:${id}`),
})
</script>

<template>
  <aside class="w-[280px]" :class="listPaneClass">
    <!-- Search + pin / reload, filter + new -->
    <div class="space-y-2 px-3 py-3" :class="listPaneHeadClass">
      <div class="flex items-center gap-1.5">
        <div class="relative min-w-0 flex-1">
          <Search
            class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
          />
          <Input v-model="search" class="pl-8 pr-7" :placeholder="t('item.searchPlaceholder')" />
          <button
            v-if="search"
            type="button"
            class="absolute right-2 top-1/2 -translate-y-1/2 cursor-pointer text-muted-foreground hover:text-foreground"
            :title="t('item.clearSearch')"
            @click="search = ''"
          >
            <X class="h-3.5 w-3.5" />
          </button>
        </div>
        <Button
          v-if="!hidePin"
          :variant="pinned ? 'primary' : 'outline'"
          size="icon"
          class="shrink-0"
          :aria-pressed="pinned"
          :title="pinned ? t('item.unpin') : t('item.pin')"
          :aria-label="pinned ? t('item.unpin') : t('item.pin')"
          @click="emit('togglePin')"
        >
          <component :is="pinned ? Pin : PinOff" class="h-3.5 w-3.5" />
        </Button>
        <!-- Reload from the DB (the MCP sidecar writes without events). -->
        <Button
          variant="outline"
          size="icon"
          class="shrink-0"
          :disabled="reloading"
          :title="t('item.reload')"
          :aria-label="t('item.reload')"
          @click="emit('reload')"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': reloading }" />
        </Button>
      </div>
      <div class="flex items-center gap-1.5">
        <div class="min-w-0 flex-1">
          <AppSelect v-model="projectFilter" :options="projectOptions" size="sm">
            <template #leading>
              <Folder class="h-3.5 w-3.5 text-muted-foreground" />
            </template>
          </AppSelect>
        </div>
        <Button size="sm" class="shrink-0" @click="emit('add')">
          <Plus class="h-3.5 w-3.5" />
          {{ t('common.new') }}
        </Button>
      </div>
    </div>

    <NoteListPanel
      ref="panel"
      v-model:search="search"
      v-model:project="projectFilter"
      :rows="rows"
      scope="regular"
      :selected-key="selectedKey"
      :project-names="projectNames"
      :loading="loading && !error"
      :empty-store="emptyStore && !error"
      @select="emit('select', $event.id)"
      @reorder="(_kind, ids) => emit('reorder', ids)"
    >
      <template #before>
        <Banner v-if="error" tone="destructive" class="mb-2">
          {{ error }}
          <template #actions>
            <Button
              variant="ghost"
              size="icon-xs"
              :title="t('item.reload')"
              :aria-label="t('item.reload')"
              @click="emit('retry')"
            >
              <RotateCw class="h-3 w-3" />
            </Button>
          </template>
        </Banner>
      </template>
      <template #empty>
        <EmptyState :icon="StickyNote" :title="t('item.emptyNote')" :hint="t('item.emptyNoteHint')" />
      </template>
      <template #group-actions="{ group, label }">
        <Button
          v-if="group.key.startsWith(PROJECT_GROUP)"
          variant="destructive-ghost"
          size="icon-xs"
          class="opacity-0 transition-opacity focus-visible:opacity-100 group-hover/folder:opacity-100"
          :title="t('item.deleteFolder')"
          :aria-label="t('item.deleteFolder')"
          @click="deleteFolder(group, label)"
        >
          <Trash2 class="h-3 w-3" />
        </Button>
      </template>
    </NoteListPanel>
  </aside>
</template>
