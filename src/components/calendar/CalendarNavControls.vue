<script setup lang="ts">
// Calendar header navigation: ‹ Today ›, right after the title (only "Today" in a narrow
// window's short header). Every button drives the store directly; the keys named in the
// tooltips are wired by useCalendarKeys in CalendarView.
import { useI18n } from 'vue-i18n'
import { ChevronLeft, ChevronRight } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useGoogleCalendarStore } from '@/stores/googleCalendar'

defineProps<{ compact?: boolean }>()

const { t } = useI18n()
const store = useGoogleCalendarStore()
</script>

<template>
  <div class="flex items-center gap-1">
    <Button
      v-if="!compact"
      variant="outline"
      size="icon-sm"
      :aria-label="t('calendar.view.previousKey')"
      :title="t('calendar.view.previousKey')"
      @click="store.step(-1)"
    >
      <ChevronLeft class="h-3.5 w-3.5" />
    </Button>
    <Button variant="outline" size="xs" :title="t('calendar.view.todayKey')" @click="store.today()">
      {{ t('calendar.view.today') }}
    </Button>
    <Button
      v-if="!compact"
      variant="outline"
      size="icon-sm"
      :aria-label="t('calendar.view.nextKey')"
      :title="t('calendar.view.nextKey')"
      @click="store.step(1)"
    >
      <ChevronRight class="h-3.5 w-3.5" />
    </Button>
  </div>
</template>
