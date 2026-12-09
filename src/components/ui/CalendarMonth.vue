<script setup lang="ts">
// DatePicker's popover body: «‹ month ›», the weekday row and a fixed 6×7 grid.
// Our own grid (not radix's Calendar) so the first column follows the week start in
// every locale. Arrow keys move a roving focus; PageUp / PageDown change the month.
import { computed, nextTick, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronLeft, ChevronRight, ChevronsLeft, ChevronsRight } from 'lucide-vue-next'
import { cn } from '@/lib/utils'
import {
  WEEKDAY_KEYS, addDays, monthGrid, monthOf, shiftMonth, todayYmd, weekdayOrder, type YearMonth,
} from '@/lib/calendarGrid'
import { clampYmd, inYmdRange } from '@/lib/datePickerInput'
import { formatDate, ymdToDate } from '@/lib/dateValue'
import type { WeekStart } from '@/lib/weekStart'
import * as s from './calendarStyles'

const props = defineProps<{
  month: YearMonth
  /** `YYYY-MM-DD` or ''. */
  selected: string
  min?: string
  max?: string
  weekStart: WeekStart
}>()

const emit = defineEmits<{
  'update:month': [value: YearMonth]
  pick: [ymd: string]
  today: []
}>()

const { t, locale } = useI18n()

const today = todayYmd()
const columns = computed(() => weekdayOrder(props.weekStart))
const cells = computed(() => monthGrid(props.month.year, props.month.month, props.weekStart))
const todayDisabled = computed(() => !inYmdRange(today, props.min, props.max))

const title = computed(() => {
  const first = ymdToDate(`${String(props.month.year).padStart(4, '0')}-${String(props.month.month).padStart(2, '0')}-01`)
  return first ? formatDate(first, locale.value, { month: 'long', year: 'numeric' }) : ''
})

const navs = computed(() => [
  { months: -12, label: t('dateTimePicker.prevYear'), icon: ChevronsLeft },
  { months: -1, label: t('dateTimePicker.prevMonth'), icon: ChevronLeft },
  { months: 1, label: t('dateTimePicker.nextMonth'), icon: ChevronRight },
  { months: 12, label: t('dateTimePicker.nextYear'), icon: ChevronsRight },
])

function go(months: number) {
  emit('update:month', shiftMonth(props.month, months))
}

// ── Keyboard: one cell is tabbable; arrows move it ──────────────────────────
const grid = ref<HTMLElement | null>(null)
const focusYmd = ref('')

// Always an enabled day: a disabled button can't take focus, so a tabindex on it
// would leave the grid with no Tab stop. A month wholly out of range has none; its
// nearest allowed day is where ArrowDown from the field goes.
const tabbable = computed(() => {
  const inMonth = cells.value.filter((c) => c.inMonth).map((c) => c.ymd)
  const enabled = inMonth.filter((d) => inYmdRange(d, props.min, props.max))
  return [focusYmd.value, props.selected, today].find((d) => enabled.includes(d))
    ?? enabled[0] ?? clampYmd(inMonth[0], props.min, props.max)
})

function focusCell(day: string) {
  const ymd = clampYmd(day, props.min, props.max)
  focusYmd.value = ymd
  const target = monthOf(ymd)
  if (target.year !== props.month.year || target.month !== props.month.month) emit('update:month', target)
  void nextTick(() => grid.value?.querySelector<HTMLElement>(`[data-ymd="${ymd}"]`)?.focus())
}

const STEP: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -7, ArrowDown: 7 }

function onGridKey(e: KeyboardEvent) {
  const from = (e.target as HTMLElement).dataset.ymd
  if (!from) return
  if (e.key in STEP) focusCell(addDays(from, STEP[e.key]))
  else if (e.key === 'PageUp' || e.key === 'PageDown') {
    const ym = shiftMonth(monthOf(from), e.key === 'PageUp' ? -1 : 1)
    const day = Math.min(Number(from.slice(8)), 28)
    focusCell(`${String(ym.year).padStart(4, '0')}-${String(ym.month).padStart(2, '0')}-${String(day).padStart(2, '0')}`)
  } else return
  e.preventDefault()
}

/** Called by DatePicker on ArrowDown from the field. */
function focusGrid() {
  focusCell(tabbable.value)
}

defineExpose({ focusGrid })
</script>

<template>
  <div class="w-60">
    <div :class="cn(s.calendarHeader, 'gap-0.5')">
      <button
        v-for="nav in navs.slice(0, 2)"
        :key="nav.months"
        type="button"
        :class="s.calendarNav"
        :title="nav.label"
        :aria-label="nav.label"
        @click="go(nav.months)"
      ><component :is="nav.icon" class="h-4 w-4" /></button>
      <span :class="cn(s.calendarHeading, 'flex-1 text-center normal-case first-letter:uppercase')" aria-live="polite">{{ title }}</span>
      <button
        v-for="nav in navs.slice(2)"
        :key="nav.months"
        type="button"
        :class="s.calendarNav"
        :title="nav.label"
        :aria-label="nav.label"
        @click="go(nav.months)"
      ><component :is="nav.icon" class="h-4 w-4" /></button>
    </div>
    <div class="grid grid-cols-7 place-items-center gap-y-0.5">
      <span
        v-for="dow in columns"
        :key="dow"
        :class="cn(s.calendarHeadCell, 'leading-7', dow === 0 && s.sundayHeadCell)"
      >{{ t(`dateTimePicker.weekdays.${WEEKDAY_KEYS[dow]}`) }}</span>
    </div>
    <div ref="grid" class="grid grid-cols-7 place-items-center gap-y-0.5" @keydown="onGridKey">
      <button
        v-for="c in cells"
        :key="c.ymd"
        type="button"
        :data-ymd="c.ymd"
        :tabindex="c.ymd === tabbable ? 0 : -1"
        :disabled="!inYmdRange(c.ymd, min, max)"
        :aria-pressed="c.ymd === selected"
        :aria-current="c.ymd === today ? 'date' : undefined"
        :class="s.monthDay({ selected: c.ymd === selected, today: c.ymd === today, inMonth: c.inMonth })"
        @click="emit('pick', c.ymd)"
      >{{ Number(c.ymd.slice(8)) }}</button>
    </div>
    <div class="mt-2 flex justify-center border-t border-border/60 pt-2">
      <button
        type="button"
        :disabled="todayDisabled"
        class="rounded-md px-2 py-1 text-xs text-primary transition-colors cursor-pointer hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:opacity-40 disabled:pointer-events-none"
        @click="emit('today')"
      >{{ t('common.date.today') }}</button>
    </div>
  </div>
</template>
