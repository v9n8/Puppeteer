<script setup lang="ts" generic="T extends { id: string }">
// Left pane of the list-detail screens (Servers, Rules, Skills, MCP): search
// (+ toolbar slot for icon buttons), "+ New" beside the search box (or, with a controls row, next
// to those controls on the row below), an optional
// segmented filter, then the rows in collapsible groups (remembered in
// localStorage under `collapseKey`).
//
// The host filters and groups the rows itself (see lib/listGroups.ts) and
// renders each row's content through the `row` slot; the sidebar owns the
// row's selection chrome and the folder headers.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronDown, ChevronRight, Folder, Plus, RotateCw, Search, X } from 'lucide-vue-next'
import { Banner, Button, Input, SegmentedControl, Skeleton } from '@/components/ui'
import { useListPaneWidth } from '@/composables/useListPaneWidth'
import { LIST_PANE_DEFAULT } from '@/lib/listPaneWidth'
import ListPaneResizer from './ListPaneResizer.vue'
import { parseCollapsed, type RowGroup } from '@/lib/listGroups'
import { enterUnlessIme } from '@/lib/imeKey'
import { groupClass, groupHeaderClass, listPaneClass, listPaneHeadClass, rowClass, rowListClass } from './rowStyles'

const props = withDefaults(
  defineProps<{
    /** Already filtered + grouped. */
    groups: RowGroup<T>[]
    selectedId: string | null
    /** localStorage key of the collapsed-group set. */
    collapseKey: string
    /** Defaults to "New" — every list-detail screen uses the same label. */
    newLabel?: string
    searchPlaceholder?: string
    /** Segmented filter options; none → no filter row. */
    filters?: { value: string; label: string }[]
    loading?: boolean
    error?: string | null
    /** True when there are no items at all (vs. none matching the filters). */
    emptyStore?: boolean
    emptyTitle?: string
    emptyHint?: string
    /** Hide the folder headers when there is a single group. */
    flatWhenSingle?: boolean
    /** False drops "+ New" (Library: the files are made elsewhere). */
    addable?: boolean
    /** False when the host owns the width (Library) or the pane is full width. */
    resizable?: boolean
    /** Width until the user drags it; remembered under `<collapseKey>.width`. */
    defaultWidth?: number
  }>(),
  {
    newLabel: '',
    searchPlaceholder: '',
    filters: () => [],
    loading: false,
    error: null,
    emptyStore: false,
    emptyTitle: '',
    emptyHint: '',
    flatWhenSingle: true,
    addable: true,
    resizable: true,
    defaultWidth: LIST_PANE_DEFAULT,
  },
)

const search = defineModel<string>('search', { required: true })
const filter = defineModel<string>('filter', { default: '' })

const emit = defineEmits<{
  select: [id: string]
  add: []
  retry: []
  /** Enter in the search box; a parent that debounces its search applies it now. */
  submit: []
}>()

defineSlots<{
  /** Icon buttons next to the search box. */
  toolbar?: () => unknown
  /** Left of "+ New" (e.g. a group/tag select). */
  controls?: () => unknown
  /** Replaces the "+ New" button (e.g. a menu of ways to add). */
  add?: () => unknown
  /** A row's content (inside the clickable, selectable area). */
  row: (p: { row: T; selected: boolean }) => unknown
  /** Hover actions at the end of a row (outside the click area). */
  'row-actions'?: (p: { row: T }) => unknown
  /** Pinned above the list, outside the groups (e.g. an entry that opens an overview). */
  pinned?: () => unknown
  /** Pinned under the list (e.g. a legend). */
  footer?: () => unknown
  /** Hover actions on a folder header. */
  'group-actions'?: (p: { group: RowGroup<T> }) => unknown
}>()

const { t } = useI18n()
const pane = useListPaneWidth(props.collapseKey, props.defaultWidth)

const collapsed = ref<Set<string>>(parseCollapsed(readStorage()))

function readStorage(): string | null {
  try {
    return localStorage.getItem(props.collapseKey)
  } catch {
    return null
  }
}

function toggle(key: string) {
  const next = new Set(collapsed.value)
  if (next.has(key)) next.delete(key)
  else next.add(key)
  collapsed.value = next
  try {
    localStorage.setItem(props.collapseKey, JSON.stringify([...next]))
  } catch {
    /* storage unavailable */
  }
}

function showHeaders(): boolean {
  return !(props.flatWhenSingle && props.groups.length === 1)
}
</script>

<template>
  <aside class="relative" :class="listPaneClass" :style="{ width: `${pane.width.value}px` }">
    <div class="space-y-2 px-3 py-3" :class="listPaneHeadClass">
      <div class="flex items-center gap-1.5">
        <div class="relative min-w-0 flex-1">
          <Search
            class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
          />
          <Input
            v-model="search"
            leading-icon
            trailing-action
            :placeholder="searchPlaceholder || t('common.search')"
            :aria-label="t('common.search')"
            @keydown.enter="enterUnlessIme($event, () => emit('submit'))"
          />
          <button
            v-if="search"
            type="button"
            class="absolute right-2 top-1/2 -translate-y-1/2 cursor-pointer text-muted-foreground hover:text-foreground"
            :title="t('common.clear')"
            :aria-label="t('common.clear')"
            @click="search = ''"
          >
            <X class="h-3.5 w-3.5" />
          </button>
        </div>
        <slot name="toolbar" />
        <!-- Without a controls row, "New" sits next to the search box instead of alone on a row. -->
        <slot v-if="addable && !$slots.controls" name="add">
          <Button size="sm" class="shrink-0" @click="emit('add')">
            <Plus class="h-3.5 w-3.5" />
            {{ newLabel || t('common.new') }}
          </Button>
        </slot>
      </div>
      <div v-if="$slots.controls" class="flex items-center gap-1.5">
        <div class="min-w-0 flex-1 [&>*]:w-full">
          <slot name="controls" />
        </div>
        <slot v-if="addable" name="add">
          <Button size="sm" class="shrink-0" @click="emit('add')">
            <Plus class="h-3.5 w-3.5" />
            {{ newLabel || t('common.new') }}
          </Button>
        </slot>
      </div>
      <SegmentedControl v-if="filters.length > 0" v-model="filter" :options="filters" />
    </div>

    <div v-if="$slots.pinned" class="shrink-0 border-b border-border px-2 py-2">
      <slot name="pinned" />
    </div>

    <div class="min-h-0 flex-1 overflow-y-auto px-2 py-2">
      <Banner v-if="error" tone="destructive" class="mb-2">
        {{ error }}
        <template #actions>
          <Button variant="ghost" size="xs" @click="emit('retry')">
            <RotateCw class="h-3 w-3" />
            {{ t('common.retry') }}
          </Button>
        </template>
      </Banner>

      <div v-if="loading && groups.length === 0" class="space-y-1 px-1">
        <Skeleton v-for="i in 5" :key="i" class="h-10" />
      </div>
      <div v-else-if="emptyStore && !error" class="px-3 py-8 text-center">
        <p class="text-xs text-muted-foreground">{{ emptyTitle }}</p>
        <p v-if="emptyHint" class="mt-1 text-2xs text-muted-foreground">{{ emptyHint }}</p>
      </div>
      <p v-else-if="groups.length === 0 && !error" class="px-3 py-8 text-center text-2xs text-muted-foreground">
        {{ t('common.noResults') }}
      </p>

      <div v-for="g in groups" v-else :key="g.key" :class="groupClass">
        <div v-if="showHeaders()" :class="groupHeaderClass">
          <button
            type="button"
            class="flex min-h-7 min-w-0 flex-1 cursor-pointer items-center gap-1.5 text-left text-xs font-semibold text-foreground"
            :aria-expanded="!collapsed.has(g.key)"
            @click="toggle(g.key)"
          >
            <component
              :is="collapsed.has(g.key) ? ChevronRight : ChevronDown"
              class="h-3.5 w-3.5 shrink-0 text-muted-foreground"
            />
            <Folder class="h-3 w-3 shrink-0 text-muted-foreground" />
            <span class="min-w-0 flex-1 truncate">{{ g.label }}</span>
            <span class="shrink-0 text-2xs font-normal tabular-nums text-muted-foreground">
              {{ g.rows.length }}
            </span>
          </button>
          <div class="flex shrink-0 items-center opacity-0 transition-opacity focus-within:opacity-100 group-hover/folder:opacity-100">
            <slot name="group-actions" :group="g" />
          </div>
        </div>

        <ul v-if="!showHeaders() || !collapsed.has(g.key)" :class="rowListClass">
          <li v-for="row in g.rows" :key="row.id">
            <div class="group/row" :class="rowClass(row.id === selectedId)">
              <button
                type="button"
                class="flex min-w-0 flex-1 cursor-pointer flex-col text-left"
                @click="emit('select', row.id)"
              >
                <slot name="row" :row="row" :selected="row.id === selectedId" />
              </button>
              <div
                v-if="$slots['row-actions']"
                class="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity focus-within:opacity-100 group-hover/row:opacity-100"
              >
                <slot name="row-actions" :row="row" />
              </div>
            </div>
          </li>
        </ul>
      </div>
    </div>

    <div v-if="$slots.footer" class="shrink-0 border-t border-border px-3 py-2">
      <slot name="footer" />
    </div>

    <ListPaneResizer
      v-if="resizable"
      :width="pane.width.value"
      @drag="pane.drag"
      @commit="pane.commit"
      @reset="pane.reset"
    />
  </aside>
</template>
