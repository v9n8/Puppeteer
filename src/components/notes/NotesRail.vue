<script setup lang="ts">
// The left rail of the Notes frame (components/notes/NotesBrowser), the same for every
// scope: Filters (Status, Priority, Deadline, Other) and Sort & group (Sort by, Group by,
// Status order), each option with the number of notes it would show. Every change
// applies at once. The foot resets the values to the default in force or keeps them as
// the user's own default (the frame does both, lib/noteRail). Which sections are
// collapsed is remembered in localStorage.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowDownUp, ListFilter, Pin, RotateCcw } from 'lucide-vue-next'
import { Button, Checkbox } from '@/components/ui'
import DateRangePicker from '@/components/ui/DateRangePicker.vue'
import RailSection from '@/components/notes/RailSection.vue'
import RailStatusOrder from '@/components/notes/RailStatusOrder.vue'
import { viewStorage } from '@/composables/useNoteListView'
import { railFilterGroupCount, readRailCollapsed, writeRailCollapsed, type OptionCounts, type RailFilters } from '@/lib/noteRail'
import type { DeadlineFilter, GroupKey, PriorityKey, SortKey, StatusKey } from '@/lib/noteListView'
import type { NotesScope } from '@/lib/noteWork'

const props = defineProps<{
  counts: OptionCounts
  scope: NotesScope
  /** Drag to reorder is on (Manual sort, one kind, no groups). */
  canDrag: boolean
  buttons: { canReset: boolean; canSave: boolean; canForget: boolean }
}>()

const filters = defineModel<RailFilters>('filters', { required: true })
const sort = defineModel<SortKey>('sort', { required: true })
const group = defineModel<GroupKey>('group', { required: true })
const statusOrder = defineModel<StatusKey[]>('statusOrder', { required: true })

const emit = defineEmits<{ reset: []; saveDefault: []; forgetDefault: [] }>()

const { t } = useI18n()

const STATUSES: StatusKey[] = ['none', 'todo', 'in_progress', 'done']
const PRIORITIES: PriorityKey[] = [1, 2, 3, 'none']
const DEADLINES: DeadlineFilter[] = ['all', 'overdue', 'today', 'next7', 'none', 'range']
const SORTS: SortKey[] = ['deadline', 'priority', 'status', 'updated', 'created', 'manual']
const GROUPS: GroupKey[] = ['status', 'project', 'deadline', 'none']
const PRIORITY_DOT: Record<string, string> = {
  1: 'bg-destructive',
  2: 'bg-warning',
  3: 'bg-muted-foreground/60',
  none: 'border border-dashed border-muted-foreground',
}

/** Secret notes never link to sessions: the Linked box shows there, off. */
const linkedOff = computed(() => props.scope === 'secret')
const linked = computed(() => !linkedOff.value && filters.value.linked)
const badge = computed(() => railFilterGroupCount({ ...filters.value, linked: linked.value, project: '' }))

const priorityLabel = (p: PriorityKey) => t(`noteFields.priorities.${p === 'none' ? 'none' : `p${p}`}`)
const deadlineText = (d: DeadlineFilter) => (d === 'all' ? t('item.filterAll') : t(`noteList.deadline.${d}`))

// ── Collapsed sections ───────────────────────────────────────────────────────

const collapsed = ref(readRailCollapsed(viewStorage()))
watch(collapsed, (ids) => writeRailCollapsed(viewStorage(), ids))
const isOpen = (id: string) => !collapsed.value.includes(id)
function setOpen(id: string, open: boolean) {
  collapsed.value = open ? collapsed.value.filter((k) => k !== id) : [...collapsed.value, id]
}

// ── Filters ──────────────────────────────────────────────────────────────────

function toggled<T>(list: T[], value: T): T[] {
  return list.includes(value) ? list.filter((v) => v !== value) : [...list, value]
}

function patch(part: Partial<RailFilters>) {
  filters.value = { ...filters.value, ...part }
}

const range = computed(() => filters.value.range ?? { from: '', to: '' })
/** A Date range with neither end set filters nothing. */
const deadlineOn = computed(() => filters.value.deadline !== 'all' && (filters.value.deadline !== 'range' || !!range.value.from || !!range.value.to))

// The picker emits `from` then `to` together; committing once keeps the first end
// (the model only shows the new value after the host re-renders).
let pickedFrom: string | null = null
function pickFrom(from: string) {
  pickedFrom = from
}
function setRangeTo(to: string) {
  patch({ range: { from: pickedFrom ?? range.value.from, to } })
  pickedFrom = null
}

const optionClass = 'flex w-full cursor-pointer items-center gap-2 rounded-sm px-1.5 py-1 text-left text-xs transition-colors hover:bg-accent'
const stateClass = (on: boolean) => (on ? 'font-medium text-foreground' : 'text-muted-foreground hover:text-foreground')
const countClass = 'ml-auto shrink-0 pl-1 text-2xs font-normal tabular-nums text-muted-foreground'
</script>

<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="min-h-0 flex-1 overflow-y-auto p-2.5">
      <RailSection
        :level="1"
        :label="t('noteList.filters')"
        :icon="ListFilter"
        :badge="badge"
        :open="isOpen('filter')"
        @update:open="setOpen('filter', $event)"
      >
        <RailSection
          :level="2"
          :label="t('noteFields.status')"
          :pill="filters.statuses.length"
          :open="isOpen('status')"
          @update:open="setOpen('status', $event)"
        >
          <label v-for="s in STATUSES" :key="s" :class="[optionClass, stateClass(filters.statuses.includes(s))]">
            <Checkbox
              :model-value="filters.statuses.includes(s)"
              :label="t(`noteFields.statuses.${s}`)"
              @update:model-value="patch({ statuses: toggled(filters.statuses, s) })"
            />
            <span class="min-w-0 flex-1 truncate" aria-hidden="true">{{ t(`noteFields.statuses.${s}`) }}</span>
            <span :class="countClass">{{ counts.statuses[s] }}</span>
          </label>
        </RailSection>

        <RailSection
          :level="2"
          :label="t('noteFields.priority')"
          :pill="filters.priorities.length"
          :open="isOpen('priority')"
          @update:open="setOpen('priority', $event)"
        >
          <label v-for="p in PRIORITIES" :key="p" :class="[optionClass, stateClass(filters.priorities.includes(p))]">
            <Checkbox
              :model-value="filters.priorities.includes(p)"
              :label="priorityLabel(p)"
              @update:model-value="patch({ priorities: toggled(filters.priorities, p) })"
            />
            <span class="h-2 w-2 shrink-0 rounded-full" :class="PRIORITY_DOT[p]" aria-hidden="true" />
            <span class="min-w-0 flex-1 truncate" aria-hidden="true">{{ priorityLabel(p) }}</span>
            <span :class="countClass">{{ counts.priorities[String(p)] }}</span>
          </label>
        </RailSection>

        <RailSection
          :level="2"
          :label="t('noteFields.deadline')"
          :pill="deadlineOn ? 1 : 0"
          :open="isOpen('deadline')"
          @update:open="setOpen('deadline', $event)"
        >
          <div class="flex flex-col gap-px" role="radiogroup" :aria-label="t('noteFields.deadline')">
            <button
              v-for="d in DEADLINES"
              :key="d"
              type="button"
              role="radio"
              :aria-checked="filters.deadline === d"
              :class="[optionClass, stateClass(filters.deadline === d)]"
              @click="patch({ deadline: d })"
            >
              <Checkbox indicator round :model-value="filters.deadline === d" />
              <span class="min-w-0 flex-1 truncate">{{ deadlineText(d) }}</span>
              <span v-if="d !== 'range'" :class="countClass">{{ counts.deadline[d] }}</span>
            </button>
          </div>
          <DateRangePicker
            v-if="filters.deadline === 'range'"
            :from="range.from"
            :to="range.to"
            size="xs"
            class="mt-1 w-full"
            :aria-label="t('noteFields.deadline')"
            @update:from="pickFrom"
            @update:to="setRangeTo"
          />
        </RailSection>

        <RailSection
          :level="2"
          :label="t('noteList.rail.other')"
          :pill="linked ? 1 : 0"
          :open="isOpen('other')"
          @update:open="setOpen('other', $event)"
        >
          <label
            :class="[optionClass, stateClass(linked), linkedOff && 'cursor-not-allowed opacity-50 hover:bg-transparent']"
            :title="linkedOff ? t('noteList.rail.linkedSecret') : undefined"
          >
            <Checkbox
              :model-value="linked"
              :disabled="linkedOff"
              :label="linkedOff ? t('noteList.rail.linkedSecret') : t('item.filterLinked')"
              @update:model-value="patch({ linked: $event })"
            />
            <span class="min-w-0 flex-1 truncate">{{ t('item.filterLinked') }}</span>
            <span v-if="!linkedOff" :class="countClass">{{ counts.linked }}</span>
          </label>
        </RailSection>
      </RailSection>

      <RailSection
        :level="1"
        :label="t('noteList.rail.sortGroup')"
        :icon="ArrowDownUp"
        class="mt-2.5 border-t border-border pt-2.5"
        :open="isOpen('sort')"
        @update:open="setOpen('sort', $event)"
      >
        <RailSection :level="2" :label="t('noteList.sortBy')" :open="isOpen('sortBy')" @update:open="setOpen('sortBy', $event)">
          <div class="flex flex-col gap-px" role="radiogroup" :aria-label="t('noteList.sortBy')">
            <button
              v-for="s in SORTS"
              :key="s"
              type="button"
              role="radio"
              :aria-checked="sort === s"
              :class="[optionClass, stateClass(sort === s)]"
              @click="sort = s"
            >
              <Checkbox indicator round :model-value="sort === s" />
              <span class="min-w-0 flex-1 truncate">{{ t(`noteList.sort.${s}`) }}</span>
            </button>
          </div>
          <p v-if="sort === 'manual' && !canDrag" class="px-1.5 pt-1 text-2xs text-muted-foreground">
            {{ t('noteList.dragOff') }}
          </p>
        </RailSection>

        <RailSection :level="2" :label="t('noteList.groupBy')" :open="isOpen('groupBy')" @update:open="setOpen('groupBy', $event)">
          <div class="flex flex-col gap-px" role="radiogroup" :aria-label="t('noteList.groupBy')">
            <button
              v-for="g in GROUPS"
              :key="g"
              type="button"
              role="radio"
              :aria-checked="group === g"
              :class="[optionClass, stateClass(group === g)]"
              @click="group = g"
            >
              <Checkbox indicator round :model-value="group === g" />
              <span class="min-w-0 flex-1 truncate">{{ t(`noteList.group.${g}`) }}</span>
            </button>
          </div>
        </RailSection>

        <RailSection :level="2" :label="t('noteList.statusOrder')" :open="isOpen('order')" @update:open="setOpen('order', $event)">
          <RailStatusOrder v-model="statusOrder" />
        </RailSection>
      </RailSection>
    </div>

    <div class="flex shrink-0 flex-col gap-1.5 border-t border-border bg-background p-2.5">
      <div class="grid grid-cols-2 gap-1.5">
        <Button variant="outline" size="xs" :disabled="!buttons.canReset" @click="emit('reset')">
          <RotateCcw class="h-3 w-3" />
          {{ t('noteList.rail.reset') }}
        </Button>
        <Button variant="outline" size="xs" :disabled="!buttons.canSave" @click="emit('saveDefault')">
          <Pin class="h-3 w-3" />
          {{ t('noteList.rail.setDefault') }}
        </Button>
      </div>
      <button
        v-if="buttons.canForget"
        type="button"
        class="cursor-pointer self-start text-left text-2xs text-muted-foreground underline underline-offset-2 hover:text-foreground"
        @click="emit('forgetDefault')"
      >
        {{ t('noteList.rail.forget') }}
      </button>
    </div>
  </div>
</template>
