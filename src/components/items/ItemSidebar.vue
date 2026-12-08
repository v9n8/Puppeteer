<script setup lang="ts">
// Left pane of the Notes window — the sibling of SlackSidebar, same layout:
// search + the window's pin / reload (no custom titlebar), project filter +
// "+ New", a segmented filter (All | Linked to a session), then the notes
// grouped by project (each header collapsible, remembered in localStorage; its
// 🗑 deletes the whole folder's shown notes — those passing the filters — after
// the host confirms).
//
// A row: title, a one-line preview, its age and a link mark with the
// linked-session count.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  ChevronDown,
  ChevronRight,
  Folder,
  Link2,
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
import { AppSelect, Banner, Button, EmptyState, Input, SegmentedControl, Skeleton } from '@/components/ui'
import { relativeAge } from '@/lib/itemText'
import { formatFullDate } from '@/lib/slackThreadUtils'
import type { ItemRow } from './itemRow'
import {
  groupClass,
  groupHeaderClass,
  listPaneClass,
  listPaneHeadClass,
  rowClass,
  rowListClass,
  noteRowSubClass,
  noteRowTitleClass,
} from '@/components/listDetail/rowStyles'

const props = defineProps<{
  /** Already filtered. */
  rows: ItemRow[]
  /** True when there are no items at all (vs. none matching the filters). */
  emptyStore: boolean
  selectedId: string | null
  projectOptions: { value: string; label: string }[]
  /** project id → name, for the group headers. */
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
/** '' | 'linked'. */
const filter = defineModel<string>('filter', { required: true })

const emit = defineEmits<{
  select: [id: string]
  add: []
  /** Delete every item of a folder: a project id, or null for "No project". */
  deleteGroup: [projectId: string | null, label: string]
  togglePin: []
  reload: []
  retry: []
}>()

const { t } = useI18n()

const FILTERS = computed(() => [
  { value: '', label: t('item.filterAll') },
  { value: 'linked', label: t('item.filterLinked') },
])

const COLLAPSED_KEY = 'items.note.collapsed'

function loadCollapsed(): Set<string> {
  try {
    const raw = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? '[]')
    return new Set(Array.isArray(raw) ? raw.filter((x) => typeof x === 'string') : [])
  } catch {
    return new Set()
  }
}

const collapsed = ref<Set<string>>(loadCollapsed())

function toggle(key: string) {
  const next = new Set(collapsed.value)
  if (next.has(key)) next.delete(key)
  else next.add(key)
  collapsed.value = next
  try {
    localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...next]))
  } catch {
    /* storage unavailable */
  }
}

const NONE = '__none__'

/** Rows by project (A–Z), "No project" last; list order kept inside a group. */
const groups = computed(() => {
  const map = new Map<string, ItemRow[]>()
  for (const row of props.rows) {
    const key = row.projectId ?? NONE
    const list = map.get(key)
    if (list) list.push(row)
    else map.set(key, [row])
  }
  return [...map.entries()]
    .map(([key, rows]) => ({
      key,
      label: key === NONE ? t('item.noProject') : props.projectNames[key] ?? key,
      rows,
    }))
    .sort((a, b) => (a.key === NONE ? 1 : b.key === NONE ? -1 : a.label.localeCompare(b.label)))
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
      <SegmentedControl
        v-model="filter"
        :options="FILTERS"
        :aria-label="t('item.filterLinkedTitle')"
      />
    </div>

    <!-- Groups -->
    <div class="min-h-0 flex-1 overflow-y-auto px-2 py-2">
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
      <div v-if="loading && !error" class="space-y-2 px-1 py-2">
        <Skeleton v-for="i in 6" :key="i" class="h-8 w-full rounded" />
      </div>
      <EmptyState
        v-else-if="emptyStore && !error"
        :icon="StickyNote"
        :title="t('item.emptyNote')"
        :hint="t('item.emptyNoteHint')"
      />
      <p v-else-if="rows.length === 0" class="px-3 py-8 text-center text-2xs text-muted-foreground">
        {{ t('item.noResults') }}
      </p>

      <div v-for="g in groups" v-else :key="g.key" :class="groupClass">
        <div :class="groupHeaderClass">
          <button
            type="button"
            class="flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 text-left text-xs font-semibold text-foreground"
            :aria-expanded="!collapsed.has(g.key)"
            @click="toggle(g.key)"
          >
            <component
              :is="collapsed.has(g.key) ? ChevronRight : ChevronDown"
              class="h-3.5 w-3.5 shrink-0 text-muted-foreground"
            />
            <Folder class="h-3 w-3 shrink-0 text-muted-foreground" />
            <span class="min-w-0 flex-1 truncate">{{ g.label }}</span>
            <span class="shrink-0 text-2xs font-normal tabular-nums text-muted-foreground/80">
              {{ g.rows.length }}
            </span>
          </button>
          <Button
            variant="destructive-ghost"
            size="icon-xs"
            class="opacity-0 transition-opacity focus-visible:opacity-100 group-hover/folder:opacity-100"
            :title="t('item.deleteFolder')"
            :aria-label="t('item.deleteFolder')"
            @click="emit('deleteGroup', g.key === NONE ? null : g.key, g.label)"
          >
            <Trash2 class="h-3 w-3" />
          </Button>
        </div>

        <ul v-if="!collapsed.has(g.key)" :class="rowListClass">
          <li v-for="row in g.rows" :key="row.id">
            <div class="pl-6" :class="rowClass(row.id === selectedId, true)">
              <button
                type="button"
                class="flex min-w-0 flex-1 cursor-pointer flex-col text-left"
                :title="row.title"
                @click="emit('select', row.id)"
              >
                <span class="flex w-full min-w-0 items-center gap-1.5">
                  <span class="min-w-0 flex-1 truncate" :class="noteRowTitleClass">
                    {{ row.title || t('item.untitled') }}
                  </span>
                  <span
                    v-if="row.linkedRunCount > 0"
                    class="flex shrink-0 items-center gap-0.5 text-2xs tabular-nums text-muted-foreground"
                    :title="t('sessionLink.linkedCount', row.linkedRunCount)"
                  >
                    <Link2 class="h-3 w-3" />
                    <template v-if="row.linkedRunCount > 1">{{ row.linkedRunCount }}</template>
                  </span>
                  <span class="shrink-0 text-2xs tabular-nums text-muted-foreground/80" :title="formatFullDate(row.at)">
                    {{ relativeAge(row.at) }}
                  </span>
                </span>
                <span v-if="row.preview" class="block w-full" :class="noteRowSubClass">
                  {{ row.preview }}
                </span>
              </button>
            </div>
          </li>
        </ul>
      </div>
    </div>
  </aside>
</template>
