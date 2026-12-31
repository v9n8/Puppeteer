<script setup lang="ts">
// The right panel while no event is picked: "Today · T4 30/12", the "Next" card, then
// today's events (past ones dimmed, the one happening now shaded, a declined one struck
// through as on the grids). A row opens the event's detail; › closes the panel. `events`
// may hold other days too (the grid's period): only today's are listed.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronRight } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useMinuteClock } from '@/composables/useMinuteClock'
import { WEEKDAY_KEYS } from '@/lib/calendarGrid'
import { agendaSubtitle, type AgendaSubtitle } from '@/lib/calendarAgenda'
import { dayMonthParams, hhmm } from '@/lib/calendarViews'
import { isDeclined } from '@/lib/calendarRsvp'
import { todayRows, type TodayRow } from '@/lib/calendarPanel'
import type { CalEvent } from '@/stores/googleCalendar'
import CalendarNextCard from './CalendarNextCard.vue'

const props = defineProps<{
  events: CalEvent[]
  colorFor: (accountId: string) => string
}>()
const emit = defineEmits<{ select: [ev: CalEvent]; close: [] }>()

const { t } = useI18n()
// Ticks every minute: past, ongoing and "In N min" follow the clock, and the day turns at midnight.
const now = useMinuteClock()

const heading = computed(() =>
  t('calendarViews.agenda.dayRel', {
    rel: t('calendar.view.reltoday'),
    dow: t(`calendar.week.${WEEKDAY_KEYS[now.value.getDay()]}`),
    date: t('calendarViews.dayMonth', dayMonthParams(now.value)),
  }),
)

const rows = computed(() =>
  todayRows(props.events, now.value).map(r => ({ r, sub: agendaSubtitle(r.event, now.value) })),
)

function timeText(r: TodayRow<CalEvent>): string {
  return r.allDay ? t('calendar.view.allDay') : `${hhmm(r.start)} – ${hhmm(r.end)}`
}

function subtitleText(sub: AgendaSubtitle): string {
  switch (sub.kind) {
    case 'past': return t('calendarViews.agenda.past')
    case 'ongoing': return t('calendar.view.ongoing')
    case 'startsIn': return t('calendarViews.agenda.startsIn', { n: sub.minutes })
    case 'recurring': return t('calendarViews.agenda.recurring')
    default: return sub.text
  }
}
</script>

<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="flex shrink-0 items-center gap-2 px-4 pt-2.5">
      <h2 data-panel-heading tabindex="-1" class="min-w-0 flex-1 truncate text-sm font-semibold text-foreground outline-none">
        {{ heading }}
      </h2>
      <Button
        variant="ghost"
        size="icon-sm"
        :aria-label="t('calendarPanel.close')"
        :title="t('calendarPanel.close')"
        @click="emit('close')"
      >
        <ChevronRight class="h-4 w-4" aria-hidden="true" />
      </Button>
    </div>

    <div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-3 py-3">
      <CalendarNextCard :events="events" @select="ev => emit('select', ev)" />
      <p v-if="!rows.length" class="px-1 text-sm text-muted-foreground">{{ t('calendarPanel.emptyToday') }}</p>
      <div v-else class="flex flex-col">
        <button
          v-for="{ r, sub } in rows"
          :key="r.event.account_id + r.event.calendar_id + r.event.id"
          type="button"
          class="flex w-full min-w-0 cursor-pointer items-center gap-3 rounded-md px-2 py-1.5 text-left transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :class="[
            r.past ? 'opacity-50' : isDeclined(r.event) ? 'opacity-60' : '',
            isDeclined(r.event) && 'line-through',
            r.ongoing ? 'bg-muted' : '',
          ]"
          @click="emit('select', r.event)"
        >
          <span class="w-20 shrink-0 text-xs tabular-nums text-muted-foreground">{{ timeText(r) }}</span>
          <span class="h-2 w-2 shrink-0 rounded-full" aria-hidden="true" :style="{ backgroundColor: colorFor(r.event.account_id) }" />
          <span class="flex min-w-0 flex-1 flex-col">
            <span class="truncate text-sm text-foreground">{{ r.event.title || t('calendar.noTitle') }}</span>
            <span class="truncate text-xs text-muted-foreground">{{ subtitleText(sub) }}</span>
          </span>
        </button>
      </div>
    </div>
  </div>
</template>
