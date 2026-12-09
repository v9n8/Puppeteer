<script setup lang="ts">
// One chip per filter in force, under the Notes toolbar (components/notes/NotesBrowser):
// its × drops that filter only (lib/noteRail). There is no "Clear filters": the rail's
// Reset puts every filter back to the default.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { X } from 'lucide-vue-next'
import { activeChips, dropChip, type FilterChip, type RailFilters } from '@/lib/noteRail'

const props = defineProps<{
  /** The Linked filter applies in this scope (not in Secret). */
  linkedOn: boolean
}>()

const filters = defineModel<RailFilters>('filters', { required: true })

const { t } = useI18n()

function label(c: FilterChip): string {
  switch (c.group) {
    case 'statuses':
      return `${t('noteFields.status')}: ${t(`noteFields.statuses.${c.value}`)}`
    case 'priorities':
      return `${t('noteFields.priority')}: ${t(`noteFields.priorities.${c.value === 'none' ? 'none' : `p${c.value}`}`)}`
    case 'deadline':
      return `${t('noteFields.deadline')}: ${t(`noteList.deadline.${c.value}`)}`
    case 'linked':
      return t('item.filterLinked')
  }
}

const chips = computed(() =>
  activeChips(filters.value, props.linkedOn).map((c) => ({ chip: c, key: `${c.group}:${c.value}`, label: label(c) })),
)
</script>

<template>
  <div v-if="chips.length" class="flex min-w-0 flex-wrap items-center gap-1">
    <button
      v-for="c in chips"
      :key="c.key"
      type="button"
      class="inline-flex h-5 max-w-full cursor-pointer items-center gap-1 rounded-full bg-accent px-2 text-2xs text-foreground transition-colors hover:bg-border focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      :title="t('noteList.chips.remove')"
      :aria-label="`${c.label} — ${t('noteList.chips.remove')}`"
      @click="filters = dropChip(filters, c.chip)"
    >
      <span class="min-w-0 truncate">{{ c.label }}</span>
      <X class="h-3 w-3 shrink-0" aria-hidden="true" />
    </button>
  </div>
</template>
