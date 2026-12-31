<script setup lang="ts">
// The list a narrow Calendar window shows instead of the grids: the loaded days that
// have events, grouped under "Today · …", "Tomorrow · …" or the weekday and date; each
// row is time · colour dot · title and one short line. Past rows are dimmed, the one
// happening now is shaded, a declined one is dimmed and struck through as on the grids
// (it is not there at all while "hide declined" is on: the view passes the store's filtered list). Grouping and the short line: lib/calendarAgenda.ts.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import type { CalEvent } from '@/stores/googleCalendar'
import { WEEKDAY_KEYS } from '@/lib/calendarGrid'
import { agendaGroups, agendaSubtitle, type AgendaGroup, type AgendaRow, type AgendaSubtitle } from '@/lib/calendarAgenda'
import { dayMonthParams, hhmm } from '@/lib/calendarViews'
import { isDeclined } from '@/lib/calendarRsvp'
import { useMinuteClock } from '@/composables/useMinuteClock'

const props = defineProps<{
  events: CalEvent[]
  bounds: { start: Date; end: Date }
  colorFor: (accountId: string) => string
}>()

const emit = defineEmits<{ select: [ev: CalEvent] }>()

const { t } = useI18n()
// Ticks every minute: "In N min", past and ongoing follow the clock.
const now = useMinuteClock()

const groups = computed(() =>
  agendaGroups(props.events, props.bounds, now.value).map(g => ({
    id: g.day.getTime(),
    label: dayLabel(g),
    rows: g.rows.map(r => ({ r, sub: agendaSubtitle(r.ev, now.value) })),
  })),
)

function dayLabel(g: AgendaGroup<CalEvent>): string {
  const dow = t(`calendar.week.${WEEKDAY_KEYS[g.day.getDay()]}`)
  const date = t('calendarViews.dayMonth', dayMonthParams(g.day))
  if (!g.rel) return t('calendarViews.agenda.dayPlain', { dow, date })
  const rel = t(g.rel === 'today' ? 'calendar.view.reltoday' : 'calendar.view.tomorrow')
  return t('calendarViews.agenda.dayRel', { rel, dow, date })
}

function timeText(r: AgendaRow<CalEvent>): string {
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
  <div class="h-full overflow-y-auto px-3 py-2">
    <section v-for="g in groups" :key="g.id" class="mb-3">
      <h3 class="px-2 py-1 text-xs font-semibold text-muted-foreground">{{ g.label }}</h3>
      <button
        v-for="{ r, sub } in g.rows"
        :key="r.ev.id + r.ev.calendar_id"
        type="button"
        class="flex w-full min-w-0 cursor-pointer items-center gap-3 rounded-md px-2 py-1.5 text-left transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :class="[
          sub.kind === 'past' ? 'opacity-50' : isDeclined(r.ev) ? 'opacity-60' : '',
          isDeclined(r.ev) && 'line-through',
          sub.kind === 'ongoing' ? 'bg-muted' : '',
        ]"
        @click="emit('select', r.ev)"
      >
        <span class="w-24 shrink-0 text-xs tabular-nums text-muted-foreground">{{ timeText(r) }}</span>
        <span class="h-2 w-2 shrink-0 rounded-full" aria-hidden="true" :style="{ backgroundColor: colorFor(r.ev.account_id) }" />
        <span class="flex min-w-0 flex-1 flex-col">
          <span class="truncate text-sm text-foreground">{{ r.ev.title || t('calendar.noTitle') }}</span>
          <span class="truncate text-xs text-muted-foreground">{{ subtitleText(sub) }}</span>
        </span>
      </button>
    </section>
  </div>
</template>
