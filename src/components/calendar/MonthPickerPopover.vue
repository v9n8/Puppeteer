<script setup lang="ts">
// The header's period label ("Tháng 12, 2026 ▾") and the small month it opens: the
// days on screen are tinted, today stands out, ‹ › page the small month only, and a
// picked day moves the screen to the period holding it (the view stays as it is).
// Its own compact grid rather than ui/CalendarMonth, which adds a year jump, a
// "Today" footer and a picked-day state the drawing does not have. Built like
// CalendarPicker: Esc / outside click close it, focus goes back to the label.
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { ChevronDown, ChevronLeft, ChevronRight } from 'lucide-vue-next'
import { cn } from '@/lib/utils'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { usePopoverFocus } from '@/composables/usePopoverFocus'
import { useWeekStart } from '@/composables/useWeekStart'
import { WEEKDAY_KEYS, monthGrid, shiftMonth, todayYmd, weekdayOrder, type YearMonth } from '@/lib/calendarGrid'
import { fmtLocal } from '@/lib/calendar'
import { dayMonthParams, highlightRange, moveSlot, periodLabel } from '@/lib/calendarViews'
import { intlLocale } from '@/lib/dateValue'
import { useGoogleCalendarStore } from '@/stores/googleCalendar'
import * as s from '@/components/ui/calendarStyles'

const store = useGoogleCalendarStore()
const { t, locale } = useI18n()
const weekStart = useWeekStart()

const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
onClickOutside(wrap, () => { open.value = false })
useEscapeClose(open)
usePopoverFocus(open, wrap, panel)

function monthText(year: number, month: number): string {
  const name = new Date(year, month - 1, 1).toLocaleDateString(intlLocale(locale.value), { month: 'long' })
  return t('calendarViews.periodMonth', { month: name, year })
}

const label = computed(() => {
  const p = periodLabel(store.anchorDate, store.displayMode, weekStart.value)
  if (p.kind === 'month') return monthText(p.year, p.month)
  return t('calendarViews.periodRange', {
    start: t('calendarViews.dayMonth', dayMonthParams(p.start)),
    end: t('calendarViews.dayMonth', dayMonthParams(p.last)),
  })
})

// The small month on show; set to the anchor's month each time it opens.
const month = ref<YearMonth>({ year: 2000, month: 1 })
const cells = computed(() => monthGrid(month.value.year, month.value.month, weekStart.value))
const columns = computed(() => weekdayOrder(weekStart.value))
const heading = computed(() => monthText(month.value.year, month.value.month))
const today = ref(todayYmd())

const tint = computed(() => {
  const { start, end } = highlightRange(store.anchorDate, store.displayMode, weekStart.value)
  return { start: fmtLocal(start), end: fmtLocal(end) }
})
const inTint = (ymd: string) => ymd >= tint.value.start && ymd < tint.value.end

// A day reads as its full date, plus "on screen" for the tinted days (the tint is not the only cue).
const dayFormat = computed(() =>
  new Intl.DateTimeFormat(intlLocale(locale.value), { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' }),
)
function dayLabel(ymd: string): string {
  const [y, m, d] = ymd.split('-').map(Number)
  const date = dayFormat.value.format(new Date(y, m - 1, d))
  return inTint(ymd) ? t('calendarViews.monthPicker.shown', { date }) : date
}

// ── Keyboard: one day is tabbable (the anchor day, else today, else the 1st); arrows move it ──
const grid = ref<HTMLElement | null>(null)
const focusYmd = ref('')
const tabbable = computed(() => {
  const all = cells.value.map(c => c.ymd)
  return [focusYmd.value, fmtLocal(store.anchorDate), today.value].find(d => all.includes(d))
    ?? cells.value.find(c => c.inMonth)!.ymd
})

function focusDay(ymd: string) {
  focusYmd.value = ymd
  void nextTick(() => grid.value?.querySelector<HTMLElement>(`[data-ymd="${ymd}"]`)?.focus())
}

// usePopoverFocus lands on ‹ (the first button); the picker starts on the day instead.
watch(open, (isOpen) => {
  if (!isOpen) return
  const a = store.anchorDate
  month.value = { year: a.getFullYear(), month: a.getMonth() + 1 }
  today.value = todayYmd()
  focusYmd.value = ''
  void nextTick(() => focusDay(tabbable.value))
})

function onGridKey(e: KeyboardEvent, index: number) {
  const next = moveSlot(index, e.key, 7, 6, true)
  if (next === null) return
  e.preventDefault()
  focusDay(cells.value[next].ymd)
}

function pick(ymd: string) {
  const [y, m, d] = ymd.split('-').map(Number)
  store.goToDate(new Date(y, m - 1, d))
  open.value = false
}

function page(months: number) {
  month.value = shiftMonth(month.value, months)
  focusYmd.value = ''
}
</script>

<template>
  <div ref="wrap" class="relative min-w-0">
    <button
      type="button"
      class="inline-flex max-w-full cursor-pointer items-center gap-1 rounded-md px-1.5 py-0.5 text-md font-medium text-foreground transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      :class="open ? 'bg-accent' : ''"
      aria-haspopup="dialog"
      :aria-expanded="open"
      @click="open = !open"
    >
      <span class="inline-block truncate first-letter:uppercase">{{ label }}</span>
      <ChevronDown class="h-3.5 w-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
    </button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      :aria-label="t('calendarViews.monthPicker.label')"
      class="absolute left-0 top-full z-50 mt-2 w-64 rounded-lg border border-popover-border bg-popover p-3 text-popover-foreground shadow-xl shadow-black/30"
    >
      <div :class="s.calendarHeader">
        <span :class="cn(s.calendarHeading, 'normal-case first-letter:uppercase')" aria-live="polite">{{ heading }}</span>
        <div class="flex items-center gap-0.5">
          <button
            type="button"
            :class="s.calendarNav"
            :title="t('dateTimePicker.prevMonth')"
            :aria-label="t('dateTimePicker.prevMonth')"
            @click="page(-1)"
          ><ChevronLeft class="h-4 w-4" /></button>
          <button
            type="button"
            :class="s.calendarNav"
            :title="t('dateTimePicker.nextMonth')"
            :aria-label="t('dateTimePicker.nextMonth')"
            @click="page(1)"
          ><ChevronRight class="h-4 w-4" /></button>
        </div>
      </div>
      <div class="grid grid-cols-7 place-items-center gap-y-0.5">
        <span
          v-for="dow in columns"
          :key="dow"
          :class="cn(s.calendarHeadCell, 'leading-7', dow === 0 && s.sundayHeadCell)"
        >{{ t(`calendar.month.${WEEKDAY_KEYS[dow]}`) }}</span>
      </div>
      <div ref="grid" class="grid grid-cols-7 place-items-center gap-y-0.5">
        <button
          v-for="(c, i) in cells"
          :key="c.ymd"
          type="button"
          :data-ymd="c.ymd"
          :tabindex="c.ymd === tabbable ? 0 : -1"
          :aria-current="c.ymd === today ? 'date' : undefined"
          :aria-label="dayLabel(c.ymd)"
          :class="[
            s.monthDay({ selected: c.ymd === today, today: false, inMonth: c.inMonth }),
            c.ymd !== today && inTint(c.ymd) ? 'bg-primary/15' : '',
          ]"
          @click="pick(c.ymd)"
          @keydown="onGridKey($event, i)"
        >{{ Number(c.ymd.slice(8)) }}</button>
      </div>
    </div>
  </div>
</template>
