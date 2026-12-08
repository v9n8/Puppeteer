<script setup lang="ts">
// The Notes list's filters: a "Filters" button with a popover (Status and Priority
// pick several, Deadline picks one — Date range adds a range picker —, Linked to a
// session for regular notes) and "Clear filters (n)", which also puts the project
// filter back to All projects (the host's NoteListPanel does that part). Popover as
// PrInboxFiltersPopover: hand-rolled, closed by a click outside or Esc.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { Check, ListFilter } from 'lucide-vue-next'
import { Button, Checkbox, DateRangePicker, DropdownLabel } from '@/components/ui'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import type { DeadlineFilter, ListViewState, PriorityKey, StatusKey } from '@/lib/noteListView'

type StoredFilters = ListViewState['filters']

const props = defineProps<{
  /** Hidden in the Secret scope: only regular notes link to sessions. */
  showLinked: boolean
  /** Active filter groups, project included. */
  count: number
}>()

const filters = defineModel<StoredFilters>('filters', { required: true })

const emit = defineEmits<{ clear: [] }>()

const { t } = useI18n()

const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
// The range picker's calendar is teleported (radix): a click in it is not "outside".
onClickOutside(wrap, () => (open.value = false), { ignore: ['[data-radix-popper-content-wrapper]'] })
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)

const STATUSES: StatusKey[] = ['todo', 'in_progress', 'done', 'none']
const PRIORITIES: PriorityKey[] = [1, 2, 3, 'none']
const DEADLINES: DeadlineFilter[] = ['all', 'overdue', 'today', 'next7', 'none', 'range']

const priorityLabel = (p: PriorityKey) => t(`noteFields.priorities.${p === 'none' ? 'none' : `p${p}`}`)
const deadlineText = (d: DeadlineFilter) => (d === 'all' ? t('item.filterAll') : t(`noteList.deadline.${d}`))

function toggled<T>(list: T[], value: T): T[] {
  return list.includes(value) ? list.filter((v) => v !== value) : [...list, value]
}

function toggleStatus(s: StatusKey) {
  filters.value = { ...filters.value, statuses: toggled(filters.value.statuses, s) }
}

function togglePriority(p: PriorityKey) {
  filters.value = { ...filters.value, priorities: toggled(filters.value.priorities, p) }
}

function setDeadline(d: DeadlineFilter) {
  filters.value = { ...filters.value, deadline: d }
}

const range = computed(() => filters.value.range ?? { from: '', to: '' })

// The picker emits `from` then `to` together; committing once keeps the first end
// (the model only shows the new value after the host re-renders).
let pickedFrom: string | null = null
function pickFrom(from: string) {
  pickedFrom = from
}
function setRangeTo(to: string) {
  filters.value = { ...filters.value, range: { from: pickedFrom ?? range.value.from, to } }
  pickedFrom = null
}

function setLinked(on: boolean) {
  filters.value = { ...filters.value, linked: on }
}

const optionClass =
  'flex w-full cursor-pointer items-center gap-2 rounded-md px-1.5 py-1 text-left text-xs transition-colors hover:bg-accent/60'
</script>

<template>
  <div class="flex min-w-0 items-center gap-1.5">
    <div ref="wrap" class="relative shrink-0">
      <Button
        variant="outline"
        size="xs"
        :class="open ? 'bg-accent text-foreground' : ''"
        aria-haspopup="dialog"
        :aria-expanded="open"
        @click="open = !open"
      >
        <ListFilter class="h-3 w-3" />
        {{ t('noteList.filters') }}
        <span
          v-if="count > 0"
          class="flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-2xs font-medium text-primary-foreground"
        >
          {{ count }}
        </span>
      </Button>

      <div
        v-if="open"
        ref="panel"
        role="dialog"
        :aria-label="t('noteList.filters')"
        class="absolute left-0 top-full z-50 mt-2 max-h-[70vh] w-72 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg border border-border/60 bg-popover p-3 shadow-xl shadow-black/30"
      >
        <section class="mb-3">
          <DropdownLabel class="mb-1.5">{{ t('noteFields.status') }}</DropdownLabel>
          <div class="grid grid-cols-2 gap-x-1" role="group" :aria-label="t('noteFields.status')">
            <label v-for="s in STATUSES" :key="s" :class="optionClass">
              <Checkbox
                :model-value="filters.statuses.includes(s)"
                :label="t(`noteFields.statuses.${s}`)"
                @update:model-value="toggleStatus(s)"
              />
              <span class="min-w-0 flex-1 truncate">{{ t(`noteFields.statuses.${s}`) }}</span>
            </label>
          </div>
        </section>

        <section class="mb-3">
          <DropdownLabel class="mb-1.5">{{ t('noteFields.priority') }}</DropdownLabel>
          <div class="grid grid-cols-2 gap-x-1" role="group" :aria-label="t('noteFields.priority')">
            <label v-for="p in PRIORITIES" :key="p" :class="optionClass">
              <Checkbox
                :model-value="filters.priorities.includes(p)"
                :label="priorityLabel(p)"
                @update:model-value="togglePriority(p)"
              />
              <span class="min-w-0 flex-1 truncate">{{ priorityLabel(p) }}</span>
            </label>
          </div>
        </section>

        <section :class="props.showLinked && 'mb-3'">
          <DropdownLabel class="mb-1.5">{{ t('noteFields.deadline') }}</DropdownLabel>
          <div class="grid grid-cols-2 gap-x-1" role="radiogroup" :aria-label="t('noteFields.deadline')">
            <button
              v-for="d in DEADLINES"
              :key="d"
              type="button"
              role="radio"
              :aria-checked="filters.deadline === d"
              :class="[optionClass, filters.deadline === d ? 'font-medium text-foreground' : 'text-muted-foreground']"
              @click="setDeadline(d)"
            >
              <span class="min-w-0 flex-1 truncate">{{ deadlineText(d) }}</span>
              <Check v-if="filters.deadline === d" class="h-3.5 w-3.5 shrink-0 text-primary" />
            </button>
          </div>
          <DateRangePicker
            v-if="filters.deadline === 'range'"
            :from="range.from"
            :to="range.to"
            size="xs"
            class="mt-1.5 w-full"
            @update:from="pickFrom"
            @update:to="setRangeTo"
          />
        </section>

        <section v-if="showLinked">
          <label :class="optionClass">
            <Checkbox :model-value="filters.linked" :label="t('item.filterLinked')" @update:model-value="setLinked" />
            <span class="min-w-0 flex-1 truncate">{{ t('item.filterLinked') }}</span>
          </label>
        </section>
      </div>
    </div>

    <button
      v-if="count > 0"
      type="button"
      class="min-w-0 cursor-pointer truncate px-0.5 text-2xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
      @click="emit('clear')"
    >
      {{ t('noteList.clearFilters', { n: count }) }}
    </button>
  </div>
</template>
