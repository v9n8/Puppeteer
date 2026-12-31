<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import type { CalEvent } from '@/stores/googleCalendar'
import { monthGridBounds, addDays, sameDay, parseEventTime } from '@/lib/calendar'
import { WEEKDAY_KEYS, weekdayOrder } from '@/lib/calendarGrid'
import { useWeekStart } from '@/composables/useWeekStart'
import { lunarInfo } from '@/lib/lunar'
import { isDeclined } from '@/lib/calendarRsvp'

const props = defineProps<{
  anchorDate: Date
  events: CalEvent[]
  colorFor: (accountId: string) => string
  showLunar?: boolean
}>()

const emit = defineEmits<{
  select: [ev: CalEvent]
  moreClick: [payload: { date: Date; events: CalEvent[] }]
  createAt: [date: Date]
}>()

const { t } = useI18n()

/** Clicking a cell's empty area → create an all-day-ish event at 9am that day. */
function onCellClick(d: Date) {
  const start = new Date(d)
  start.setHours(9, 0, 0, 0)
  emit('createAt', start)
}

const weekStart = useWeekStart()
const WEEKDAYS = computed(() => weekdayOrder(weekStart.value).map(d => t(`calendar.month.${WEEKDAY_KEYS[d]}`)))

// 6 rows × 7 days from the week start setting, covering the anchor month plus padding days.
const days = computed(() => {
  const { start } = monthGridBounds(props.anchorDate, weekStart.value)
  return Array.from({ length: 42 }, (_, i) => addDays(start, i))
})

const today = new Date()
const currentMonth = computed(() => props.anchorDate.getMonth())

// Events grouped by local day key (YYYY-M-D), sorted by start time.
const eventsByDay = computed(() => {
  const map = new Map<string, { ev: CalEvent; start: Date; allDay: boolean }[]>()
  for (const ev of props.events) {
    const { start, allDay } = parseEventTime(ev)
    const key = `${start.getFullYear()}-${start.getMonth()}-${start.getDate()}`
    if (!map.has(key)) map.set(key, [])
    map.get(key)!.push({ ev, start, allDay })
  }
  for (const list of map.values()) {
    list.sort((a, b) => Number(a.allDay) - Number(b.allDay) || a.start.getTime() - b.start.getTime())
  }
  return map
})

function eventsFor(d: Date) {
  return eventsByDay.value.get(`${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`) ?? []
}

function allEventsFor(d: Date): CalEvent[] {
  return eventsFor(d).map(x => x.ev)
}

function hhmm(d: Date) {
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}
</script>

<template>
  <div class="flex flex-col h-full">
    <!-- Weekday header -->
    <div class="grid grid-cols-7 border-b border-border/60 shrink-0">
      <div
        v-for="w in WEEKDAYS"
        :key="w"
        class="px-2 py-1.5 text-2xs font-medium text-muted-foreground text-center"
      >
        {{ w }}
      </div>
    </div>

    <!-- Day grid -->
    <div class="grid grid-cols-7 grid-rows-6 flex-1 min-h-0">
      <div
        v-for="(d, i) in days"
        :key="i"
        class="border-b border-r border-border/40 p-1 overflow-hidden flex flex-col min-h-0 cursor-pointer"
        :class="d.getMonth() !== currentMonth ? 'bg-muted/20' : ''"
        @click.self="onCellClick(d)"
      >
        <div class="flex items-baseline justify-between px-0.5">
          <!-- Solar day: primary, bolder -->
          <span
            class="text-sm font-semibold leading-none"
            :class="[
              d.getMonth() !== currentMonth ? 'text-muted-foreground' : 'text-foreground',
              sameDay(d, today)
                ? 'flex h-5 w-5 items-center justify-center rounded-full bg-primary text-primary-foreground'
                : '',
            ]"
          >
            {{ d.getDate() }}
          </span>
          <!-- Lunar day: smaller, lighter; mùng 1 & rằm in bold red -->
          <span
            v-if="showLunar"
            class="text-2xs leading-none tabular-nums"
            :class="lunarInfo(d).highlight
              ? 'font-bold text-destructive'
              : 'font-normal text-muted-foreground'"
          >
            {{ lunarInfo(d).label }}
          </span>
        </div>

        <div class="mt-0.5 flex flex-col gap-0.5 overflow-hidden flex-1" @click.self="onCellClick(d)">
          <button
            v-for="{ ev, start, allDay } in eventsFor(d).slice(0, 3)"
            :key="ev.id + ev.calendar_id"
            type="button"
            class="flex items-center gap-1 rounded px-1 py-0.5 text-left text-2xs leading-tight hover:bg-accent transition-colors"
            :class="isDeclined(ev) && 'opacity-60 line-through'"
            :title="ev.title || t('calendar.noTitle')"
            @click="emit('select', ev)"
          >
            <span
              class="h-1.5 w-1.5 shrink-0 rounded-full"
              :style="{ backgroundColor: colorFor(ev.account_id) }"
            />
            <span class="truncate">
              <span v-if="!allDay" class="text-muted-foreground">{{ hhmm(start) }} </span>{{ ev.title || t('calendar.noTitle') }}
            </span>
          </button>
          <button
            v-if="eventsFor(d).length > 3"
            type="button"
            class="rounded px-1 py-0.5 text-left text-2xs font-medium text-muted-foreground hover:bg-accent hover:text-foreground transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            @click="emit('moreClick', { date: d, events: allEventsFor(d) })"
          >
            {{ t('calendar.month.more', { n: eventsFor(d).length - 3 }) }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
