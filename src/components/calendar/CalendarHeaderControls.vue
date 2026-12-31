<script setup lang="ts">
// Calendar header controls on the right: Week / Month · refresh · [slot] · Create
// event (‹ Today › is CalendarNavControls, after the title). The default slot puts
// more icon buttons between refresh and Create, in the header's order. Every button
// drives the store directly; the keys named in the tooltips are wired by
// useCalendarKeys in CalendarView.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Plus } from 'lucide-vue-next'
import { Button, SegmentedControl } from '@/components/ui'
import { useGoogleCalendarStore, type ViewMode } from '@/stores/googleCalendar'
import CalendarSyncStatus from '@/components/calendar/CalendarSyncStatus.vue'

defineProps<{ canCreate: boolean }>()
const emit = defineEmits<{ create: [] }>()

const { t } = useI18n()
const store = useGoogleCalendarStore()

const viewModeOptions = computed<{ value: ViewMode, label: string, title: string }[]>(() => [
  { value: 'week', label: t('calendar.view.week'), title: t('calendar.view.weekKey') },
  { value: 'month', label: t('calendar.view.month'), title: t('calendar.view.monthKey') },
])

// The grids create on a double-click, said here instead of on the grid; the narrow list has no slots.
const createTitle = computed(() =>
  store.narrow ? t('calendar.view.createKey') : `${t('calendar.view.createKey')} · ${t('calendarViews.quickCreateHint')}`,
)
</script>

<template>
  <!-- A narrow window always shows the list: no Week / Month there -->
  <SegmentedControl
    v-if="!store.narrow"
    :model-value="store.viewMode"
    :options="viewModeOptions"
    :stretch="false"
    :aria-label="t('calendar.view.viewMode')"
    @update:model-value="store.setViewMode"
  />

  <CalendarSyncStatus />
  <slot />

  <Button
    v-if="canCreate"
    variant="primary"
    size="sm"
    :aria-label="t('calendar.createEvent')"
    :title="createTitle"
    @click="emit('create')"
  >
    <Plus class="h-3.5 w-3.5" />
    <span class="max-[1000px]:hidden">{{ t('calendar.createEvent') }}</span>
  </Button>
</template>
