<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { CalEvent } from '@/stores/googleCalendar'
import { startOfWeek, addDays, sameDay, parseEventTime, readableTextOn } from '@/lib/calendar'
import { isOngoing, nowLineTop } from '@/lib/calendarNow'
import { dayCoverage, moveSlot, timedSegments } from '@/lib/calendarViews'
import { WEEKDAY_KEYS, weekdayOrder } from '@/lib/calendarGrid'
import { intlLocale } from '@/lib/dateValue'
import type { CalendarOverlayItem } from '@/lib/calendarOverlay'
import { useWeekStart } from '@/composables/useWeekStart'
import { useMinuteClock } from '@/composables/useMinuteClock'
import { isDeclined } from '@/lib/calendarRsvp'
import { eventKey } from '@/lib/calendarPanel'

const props = defineProps<{
  anchorDate: Date
  events: CalEvent[]
  colorFor: (accountId: string) => string
  /** A writable calendar exists: the empty hours are quick-create buttons, else plain lines. */
  canCreate: boolean
  /** Read-only "From Puppeteer" items (schedule runs, note due dates), never events. */
  overlay?: CalendarOverlayItem[]
  /** `eventKey` of the event the right panel shows: outlined. */
  selectedKey?: string | null
}>()

const emit = defineEmits<{
  select: [ev: CalEvent]
  /** Double-click or Enter on an empty hour: quick create there, anchored at that slot. */
  quickCreate: [payload: { start: Date; anchor: HTMLElement }]
  openOverlay: [item: CalendarOverlayItem]
}>()

const { t, locale } = useI18n()

const titleOf = (ev: CalEvent) => ev.title || t('calendar.noTitle')
const overlayLabel = (ov: CalendarOverlayItem) =>
  t(ov.kind === 'schedule' ? 'calendarOverlay.schedulePrefix' : 'calendarOverlay.notePrefix', { name: ov.name || t('item.untitled') })
// The tooltip also names a done note's status, so it is not told by the dimming alone.
const overlayTitle = (ov: CalendarOverlayItem) =>
  ov.done ? `${overlayLabel(ov)} · ${t('noteFields.statuses.done')}` : overlayLabel(ov)
// Dashed warning border, no account colour: not a Google event. A done note is dimmed and struck through.
const overlayClass = (ov: CalendarOverlayItem) =>
  ['border border-dashed border-warning bg-warning/10 text-foreground hover:bg-warning/20', ov.done ? 'opacity-50 line-through' : '']

const HOUR_HEIGHT = 44 // px per hour
const HOURS = Array.from({ length: 24 }, (_, i) => i)
const weekStart = useWeekStart()
const WEEKDAYS = computed(() => weekdayOrder(weekStart.value).map(d => t(`calendar.week.${WEEKDAY_KEYS[d]}`)))

const weekDays = computed(() => {
  const start = startOfWeek(props.anchorDate, weekStart.value)
  return Array.from({ length: 7 }, (_, i) => addDays(start, i))
})

// Ticks every minute: moves the now line, flips the "today" column after midnight
// and ends the "ongoing" state of events.
const today = useMinuteClock()

// An event or an overlay item, placed by the same coverage and lane rules so they never overlap.
type Parsed = { start: Date; end: Date; allDay: boolean } &
  ({ ev: CalEvent; ov?: undefined } | { ev?: undefined; ov: CalendarOverlayItem })

const parsed = computed<Parsed[]>(() => [
  ...props.events.map(ev => ({ ev, ...parseEventTime(ev) })),
  ...(props.overlay ?? []).map(ov => ({ ov, ...parseEventTime(ov) })),
])

const keyOf = (p: Parsed) => (p.ev ? `e:${p.ev.id}${p.ev.calendar_id}` : `o:${p.ov.kind}${p.ov.id}`)

// Every event on each day it covers: all-day ones in the header strip, timed ones as
// one block per day (an event past midnight shows on both days).
const coverage = computed(() => dayCoverage(parsed.value, weekDays.value))
const allDayCells = computed(() => coverage.value.map(list => list.filter(p => p.allDay)))

// ── Timed events: positioned blocks with overlap-aware lane packing ──
interface Block {
  it: Parsed
  start: Date
  top: number
  height: number
  leftPct: number
  widthPct: number
}

interface Piece {
  it: Parsed
  startMin: number
  endMin: number
}

function timedBlocks(dayIndex: number): Block[] {
  const day = weekDays.value[dayIndex]
  const items: Piece[] = coverage.value[dayIndex]
    .filter(p => !p.allDay)
    .map(it => ({ it, ...timedSegments(it, day) }))
    .sort((a, b) => a.startMin - b.startMin)
  if (!items.length) return []

  // Split into clusters of transitively-overlapping pieces (minutes of this day).
  const blocks: Block[] = []
  let cluster: Piece[] = []
  let clusterEnd = 0

  const flush = () => {
    if (!cluster.length) return
    // Assign each piece to the first free lane.
    const laneEnds: number[] = []
    const laneOf = new Map<Piece, number>()
    for (const pc of cluster) {
      let lane = laneEnds.findIndex(end => end <= pc.startMin)
      if (lane === -1) {
        lane = laneEnds.length
        laneEnds.push(0)
      }
      laneEnds[lane] = pc.endMin
      laneOf.set(pc, lane)
    }
    const lanes = laneEnds.length
    for (const pc of cluster) {
      const lane = laneOf.get(pc)!
      blocks.push({
        it: pc.it,
        // The label keeps the real start, also on the day after midnight.
        start: pc.it.start,
        top: (pc.startMin / 60) * HOUR_HEIGHT,
        height: Math.max(14, ((pc.endMin - pc.startMin) / 60) * HOUR_HEIGHT),
        leftPct: (lane / lanes) * 100,
        widthPct: 100 / lanes,
      })
    }
    cluster = []
    clusterEnd = 0
  }

  for (const pc of items) {
    if (cluster.length && pc.startMin >= clusterEnd) flush()
    cluster.push(pc)
    clusterEnd = Math.max(clusterEnd, pc.endMin)
  }
  flush()
  return blocks
}

// ── Empty hour slots: double-click / Enter = quick create; one Tab stop, arrows move ──
// Slot index = hour * 7 + day column, so ↑/↓ change the hour and ←/→ the day.
const slotsEl = ref<HTMLElement | null>(null)
const focusSlot = ref<number | null>(null)
const tabSlot = computed(() => {
  if (focusSlot.value !== null) return focusSlot.value
  const todayCol = weekDays.value.findIndex(d => sameDay(d, today.value))
  return 9 * 7 + Math.max(0, todayCol)
})

function slotStart(day: Date, hour: number): Date {
  const start = new Date(day)
  start.setHours(hour, 0, 0, 0)
  return start
}

// One formatter for the 168 slot names (they re-render with the minute clock).
const slotFormat = computed(() => new Intl.DateTimeFormat(intlLocale(locale.value), {
  weekday: 'short', day: 'numeric', month: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false,
}))

function slotLabel(day: Date, hour: number): string {
  return t('calendarViews.slotLabel', { when: slotFormat.value.format(slotStart(day, hour)) })
}

function quickCreateAt(day: Date, hour: number, e: Event) {
  emit('quickCreate', { start: slotStart(day, hour), anchor: e.currentTarget as HTMLElement })
}

function onSlotKey(index: number, day: Date, hour: number, e: KeyboardEvent) {
  if (e.key === 'Enter') {
    e.preventDefault()
    if (!e.repeat) quickCreateAt(day, hour, e)
    return
  }
  const next = moveSlot(index, e.key, 7, 24, false)
  if (next === null) return
  // Taken here, so the window's ←/→ do not also change the week.
  e.preventDefault()
  focusSlot.value = next
  void nextTick(() => slotsEl.value?.querySelector<HTMLElement>(`[data-slot="${next}"]`)?.focus())
}

function nowLabel() {
  return hhmm(today.value)
}

function hhmm(d: Date) {
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

// Scroll the time grid to ~7am on first render.
const scrollBody = ref<HTMLDivElement | null>(null)
onMounted(() => {
  if (scrollBody.value) scrollBody.value.scrollTop = 7 * HOUR_HEIGHT
})
</script>

<template>
  <div class="flex flex-col h-full select-none">
    <!-- Day header + all-day strip -->
    <div class="flex shrink-0 border-b border-border">
      <div class="w-14 shrink-0" />
      <div class="grid grid-cols-7 flex-1">
        <div
          v-for="(d, i) in weekDays"
          :key="i"
          class="flex flex-col items-center gap-0.5 border-l border-border px-1 py-1.5"
        >
          <span class="text-xs leading-none text-muted-foreground">{{ WEEKDAYS[i] }}</span>
          <span
            class="inline-grid h-[26px] min-w-[26px] place-items-center rounded-full text-md font-semibold"
            :class="sameDay(d, today) ? 'bg-primary text-primary-foreground' : ''"
          >{{ d.getDate() }}</span>
        </div>
      </div>
    </div>
    <!-- All-day row -->
    <div class="flex min-h-[30px] shrink-0 border-b border-border">
      <div class="flex w-14 shrink-0 items-center justify-end whitespace-nowrap pr-1.5 text-xs text-muted-foreground">{{ t('calendar.view.allDay') }}</div>
      <div class="grid grid-cols-7 flex-1">
        <div
          v-for="(cell, i) in allDayCells"
          :key="i"
          class="flex min-w-0 flex-col gap-0.5 border-l border-border px-0.5 py-[3px]"
        >
          <template v-for="p in cell" :key="keyOf(p)">
            <button
              v-if="p.ev"
              type="button"
              class="truncate rounded px-1 py-0.5 text-left text-2xs"
              :class="[isDeclined(p.ev) && 'opacity-60 line-through', eventKey(p.ev) === selectedKey && 'ring-2 ring-primary']"
              :style="{ backgroundColor: colorFor(p.ev.account_id), color: readableTextOn(colorFor(p.ev.account_id)) }"
              :title="titleOf(p.ev)"
              @click="emit('select', p.ev)"
            >{{ titleOf(p.ev) }}</button>
            <button
              v-else
              type="button"
              class="truncate rounded px-1 py-0.5 text-left text-2xs"
              :class="overlayClass(p.ov)"
              :title="overlayTitle(p.ov)"
              @click="emit('openOverlay', p.ov)"
            >{{ overlayLabel(p.ov) }}</button>
          </template>
        </div>
      </div>
    </div>

    <!-- Scrollable time grid -->
    <div ref="scrollBody" class="flex-1 overflow-y-auto min-h-0">
      <div class="flex" :style="{ height: `${24 * HOUR_HEIGHT}px` }">
        <!-- Hour labels -->
        <div class="relative w-14 shrink-0">
          <!-- "Now" time sits in the gutter, so it never covers an event -->
          <span
            v-if="weekDays.some((d) => sameDay(d, today))"
            class="pointer-events-none absolute right-1.5 z-10 -translate-y-1/2 rounded bg-primary px-1 text-2xs leading-tight text-primary-foreground tabular-nums"
            :style="{ top: `${nowLineTop(today, 0, HOUR_HEIGHT)}px` }"
          >{{ nowLabel() }}</span>
          <div
            v-for="h in HOURS"
            :key="h"
            class="relative border-b border-border/30"
            :style="{ height: `${HOUR_HEIGHT}px` }"
          >
            <span class="absolute -top-1.5 right-1 text-2xs text-muted-foreground">
              {{ h > 0 ? String(h).padStart(2, '0') + ':00' : '' }}
            </span>
          </div>
        </div>

        <!-- Day columns -->
        <div ref="slotsEl" class="grid grid-cols-7 flex-1">
          <div
            v-for="(d, i) in weekDays"
            :key="i"
            class="relative border-l border-border"
          >
            <!-- hour slots (a single click does nothing: no event made by mistake) -->
            <template v-if="canCreate">
              <button
                v-for="h in HOURS"
                :key="h"
                type="button"
                :data-slot="h * 7 + i"
                :tabindex="h * 7 + i === tabSlot ? 0 : -1"
                :aria-label="slotLabel(d, h)"
                class="block w-full border-b border-border/30 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
                :style="{ height: `${HOUR_HEIGHT}px` }"
                @dblclick="quickCreateAt(d, h, $event)"
                @keydown="onSlotKey(h * 7 + i, d, h, $event)"
                @focus="focusSlot = h * 7 + i"
              />
            </template>
            <!-- Nothing writable: hour lines only, no control that could not act -->
            <template v-else>
              <div
                v-for="h in HOURS"
                :key="h"
                class="border-b border-border/30"
                :style="{ height: `${HOUR_HEIGHT}px` }"
              />
            </template>
            <!-- now line -->
            <div
              v-if="sameDay(d, today)"
              class="pointer-events-none absolute inset-x-0 z-10 h-0.5 bg-primary"
              :style="{ top: `${nowLineTop(today, 0, HOUR_HEIGHT)}px` }"
              :title="t('calendar.view.nowAt', { time: nowLabel() })"
            >
              <span class="absolute -left-[5px] -top-1 h-2.5 w-2.5 rounded-full bg-primary" />
            </div>
            <!-- event blocks -->
            <template v-for="b in timedBlocks(i)" :key="keyOf(b.it)">
              <button
                v-if="b.it.ev"
                type="button"
                class="absolute overflow-hidden rounded px-1 py-0.5 text-left text-2xs leading-tight hover:brightness-110 transition"
                :class="[
                  eventKey(b.it.ev) === selectedKey ? 'ring-2 ring-primary' : isOngoing(b.it.ev, today) ? 'ring-[1.5px] ring-info' : 'ring-1 ring-black/10',
                  isDeclined(b.it.ev) && 'opacity-60 line-through',
                ]"
                :style="{
                  top: `${b.top}px`,
                  height: `${b.height}px`,
                  left: `calc(${b.leftPct}% + 1px)`,
                  width: `calc(${b.widthPct}% - 2px)`,
                  backgroundColor: colorFor(b.it.ev.account_id),
                  color: readableTextOn(colorFor(b.it.ev.account_id)),
                }"
                :title="titleOf(b.it.ev)"
                @click.stop="emit('select', b.it.ev)"
              >
                <div class="font-medium truncate">{{ titleOf(b.it.ev) }}</div>
                <div class="truncate">
                  {{ hhmm(b.start) }}<span v-if="isOngoing(b.it.ev, today)" class="font-medium"> · {{ t('calendar.view.ongoing') }}</span>
                </div>
              </button>
              <!-- "From Puppeteer" item (read-only) -->
              <button
                v-else-if="b.it.ov"
                type="button"
                class="absolute overflow-hidden rounded px-1 py-0.5 text-left text-2xs leading-tight transition"
                :class="overlayClass(b.it.ov)"
                :style="{
                  top: `${b.top}px`,
                  height: `${b.height}px`,
                  left: `calc(${b.leftPct}% + 1px)`,
                  width: `calc(${b.widthPct}% - 2px)`,
                }"
                :title="overlayTitle(b.it.ov)"
                @click.stop="emit('openOverlay', b.it.ov)"
              >
                <div class="font-medium truncate">{{ overlayLabel(b.it.ov) }}</div>
                <div class="truncate">{{ hhmm(b.start) }}</div>
              </button>
            </template>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
