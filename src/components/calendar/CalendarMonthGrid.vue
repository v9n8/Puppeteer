<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { CalEvent } from '@/stores/googleCalendar'
import { monthGridBounds, addDays, sameDay, parseEventTime } from '@/lib/calendar'
import { WEEKDAY_KEYS, weekdayOrder } from '@/lib/calendarGrid'
import { dayCoverage, moveSlot } from '@/lib/calendarViews'
import { intlLocale } from '@/lib/dateValue'
import { moreShowsDayList, type CalendarOverlayItem } from '@/lib/calendarOverlay'
import { useWeekStart } from '@/composables/useWeekStart'
import { lunarInfo } from '@/lib/lunar'
import { isDeclined } from '@/lib/calendarRsvp'
import { eventKey } from '@/lib/calendarPanel'

const props = defineProps<{
  anchorDate: Date
  events: CalEvent[]
  colorFor: (accountId: string) => string
  showLunar?: boolean
  /** A writable calendar exists: each day's empty area is a quick-create button. */
  canCreate: boolean
  /** Read-only "From Puppeteer" items (schedule runs, note due dates), never events. */
  overlay?: CalendarOverlayItem[]
  /** `eventKey` of the event the right panel shows: outlined. */
  selectedKey?: string | null
}>()

const emit = defineEmits<{
  select: [ev: CalEvent]
  moreClick: [payload: { date: Date; events: CalEvent[] }]
  /** Double-click or Enter on a day's empty area: quick create at 09:00 that day. */
  quickCreate: [payload: { start: Date; anchor: HTMLElement }]
  /** The day number: show the week holding that day. */
  openWeek: [date: Date]
  openOverlay: [item: CalendarOverlayItem]
}>()

const { t, locale } = useI18n()

const weekStart = useWeekStart()
const WEEKDAYS = computed(() => weekdayOrder(weekStart.value).map(d => t(`calendar.month.${WEEKDAY_KEYS[d]}`)))

// 6 rows × 7 days from the week start setting, covering the anchor month plus padding days.
const days = computed(() => {
  const { start } = monthGridBounds(props.anchorDate, weekStart.value)
  return Array.from({ length: 42 }, (_, i) => addDays(start, i))
})

const today = new Date()
const currentMonth = computed(() => props.anchorDate.getMonth())

type Chip = {
  start: Date
  /** All-day, or carried over from an earlier day: no time in front of the title. */
  untimed: boolean
} & ({ ev: CalEvent; ov?: undefined } | { ev?: undefined; ov: CalendarOverlayItem })

// Each day's chips: an event covering several days shows on every one of them.
// Events before "From Puppeteer" items (so those are the ones "+N" hides), then
// untimed chips first, then by start time.
const cells = computed<Chip[][]>(() => {
  const parsed = [
    ...props.events.map(ev => ({ ev, ...parseEventTime(ev) })),
    ...(props.overlay ?? []).map(ov => ({ ov, ...parseEventTime(ov) })),
  ]
  return dayCoverage(parsed, days.value).map((list, i) =>
    list
      .map((p): Chip => ({ ...p, untimed: p.allDay || p.start < days.value[i] }))
      .sort((a, b) => Number(!!a.ov) - Number(!!b.ov) || Number(b.untimed) - Number(a.untimed) || a.start.getTime() - b.start.getTime()),
  )
})

const keyOf = (c: Chip) => (c.ev ? `e:${c.ev.id}${c.ev.calendar_id}` : `o:${c.ov.kind}${c.ov.id}`)
const overlayLabel = (ov: CalendarOverlayItem) =>
  t(ov.kind === 'schedule' ? 'calendarOverlay.schedulePrefix' : 'calendarOverlay.notePrefix', { name: ov.name || t('item.untitled') })
// The tooltip also names a done note's status, so it is not told by the dimming alone.
const overlayTitle = (ov: CalendarOverlayItem) =>
  ov.done ? `${overlayLabel(ov)} · ${t('noteFields.statuses.done')}` : overlayLabel(ov)

/** "+N": the day list (the day's events) when an event is hidden, else the week, which shows every item. */
function onMore(d: Date, cell: Chip[]) {
  if (moreShowsDayList(cell, 3)) emit('moreClick', { date: d, events: cell.flatMap(c => (c.ev ? [c.ev] : [])) })
  else emit('openWeek', d)
}

function hhmm(d: Date) {
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

// ── Empty-area slots: double-click / Enter = quick create; one Tab stop, arrows move ──
const gridEl = ref<HTMLElement | null>(null)
const focusSlot = ref<number | null>(null)
const tabSlot = computed(() => {
  if (focusSlot.value !== null) return focusSlot.value
  const i = days.value.findIndex(d => sameDay(d, today))
  return i >= 0 ? i : days.value.findIndex(d => d.getMonth() === currentMonth.value)
})

function at9(d: Date): Date {
  const start = new Date(d)
  start.setHours(9, 0, 0, 0)
  return start
}

const dayFormat = computed(() => new Intl.DateTimeFormat(intlLocale(locale.value), { weekday: 'short', day: 'numeric', month: 'numeric' }))
const slotFormat = computed(() => new Intl.DateTimeFormat(intlLocale(locale.value), {
  weekday: 'short', day: 'numeric', month: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false,
}))

function quickCreateAt(d: Date, e: Event) {
  emit('quickCreate', { start: at9(d), anchor: e.currentTarget as HTMLElement })
}

function onSlotKey(index: number, d: Date, e: KeyboardEvent) {
  if (e.key === 'Enter') {
    e.preventDefault()
    if (!e.repeat) quickCreateAt(d, e)
    return
  }
  const next = moveSlot(index, e.key, 7, 6, true)
  if (next === null) return
  // Taken here, so the window's ←/→ do not also change the month.
  e.preventDefault()
  focusSlot.value = next
  void nextTick(() => gridEl.value?.querySelector<HTMLElement>(`[data-slot="${next}"]`)?.focus())
}
</script>

<template>
  <div class="flex flex-col h-full select-none">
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
    <div ref="gridEl" class="grid grid-cols-7 grid-rows-6 flex-1 min-h-0">
      <div
        v-for="(d, i) in days"
        :key="i"
        class="relative border-b border-r border-border/40 p-1 overflow-hidden flex flex-col min-h-0"
        :class="d.getMonth() !== currentMonth ? 'bg-muted/20' : ''"
      >
        <!-- The cell's empty area, under the number and chips (a single click does nothing);
             absent when nothing is writable, so no control that could not act -->
        <button
          v-if="canCreate"
          type="button"
          :data-slot="i"
          :tabindex="i === tabSlot ? 0 : -1"
          :aria-label="t('calendarViews.slotLabel', { when: slotFormat.format(at9(d)) })"
          class="absolute inset-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
          @dblclick="quickCreateAt(d, $event)"
          @keydown="onSlotKey(i, d, $event)"
          @focus="focusSlot = i"
        />
        <div class="pointer-events-none relative flex items-baseline justify-between px-0.5">
          <!-- Solar day: primary, bolder; opens its week -->
          <button
            type="button"
            class="pointer-events-auto cursor-pointer rounded-full text-sm font-semibold leading-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            :class="[
              d.getMonth() !== currentMonth ? 'text-muted-foreground' : 'text-foreground',
              sameDay(d, today)
                ? 'flex h-5 w-5 items-center justify-center bg-primary text-primary-foreground'
                : 'hover:underline',
            ]"
            :aria-label="t('calendarViews.openWeek', { date: dayFormat.format(d) })"
            :title="t('calendarViews.openWeek', { date: dayFormat.format(d) })"
            @click="emit('openWeek', d)"
          >
            {{ d.getDate() }}
          </button>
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

        <div class="pointer-events-none relative mt-0.5 flex flex-col gap-0.5 overflow-hidden flex-1">
          <template v-for="c in cells[i].slice(0, 3)" :key="keyOf(c)">
            <button
              v-if="c.ev"
              type="button"
              class="pointer-events-auto flex items-center gap-1 rounded px-1 py-0.5 text-left text-2xs leading-tight hover:bg-accent transition-colors"
              :class="[isDeclined(c.ev) && 'opacity-60 line-through', eventKey(c.ev) === selectedKey && 'ring-2 ring-inset ring-primary']"
              :title="c.ev.title || t('calendar.noTitle')"
              @click="emit('select', c.ev)"
            >
              <span
                class="h-1.5 w-1.5 shrink-0 rounded-full"
                :style="{ backgroundColor: colorFor(c.ev.account_id) }"
              />
              <span class="truncate">
                <span v-if="!c.untimed" class="text-muted-foreground">{{ hhmm(c.start) }} </span>{{ c.ev.title || t('calendar.noTitle') }}
              </span>
            </button>
            <!-- "From Puppeteer" item (read-only): dashed warning border; a done note dimmed and struck through -->
            <button
              v-else
              type="button"
              class="pointer-events-auto truncate rounded border border-dashed border-warning bg-warning/10 px-1 py-px text-left text-2xs leading-tight text-foreground hover:bg-warning/20 transition-colors"
              :class="c.ov.done ? 'opacity-50 line-through' : ''"
              :title="overlayTitle(c.ov)"
              @click="emit('openOverlay', c.ov)"
            >
              <span v-if="!c.untimed" class="text-muted-foreground">{{ hhmm(c.start) }} </span>{{ overlayLabel(c.ov) }}
            </button>
          </template>
          <button
            v-if="cells[i].length > 3"
            type="button"
            class="pointer-events-auto rounded px-1 py-0.5 text-left text-2xs font-medium text-muted-foreground hover:bg-accent hover:text-foreground transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            @click="onMore(d, cells[i])"
          >
            {{ t('calendar.month.more', { n: cells[i].length - 3 }) }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
