<script setup lang="ts">
// The event editor's "Repeat" field: a preset ("Weekly on <the start's
// weekday>", …) or "Custom…" with weekdays, an end, and a raw RRULE box for a
// rule those choices cannot build. A raw rule they can read turns back into
// the choices.
import { computed, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { AppSelect, Input } from '@/components/ui'
import DatePicker from '@/components/ui/DatePicker.vue'
import { useWeekStart } from '@/composables/useWeekStart'
import { fmtLocal } from '@/lib/calendar'
import {
  WEEKDAYS,
  parseRRule,
  weekdayOf,
  type RecurrenceChoice,
  type RecurrenceEnd,
  type RecurrencePreset,
  type Weekday,
} from '@/lib/calendarRRule'

const props = defineProps<{
  modelValue: RecurrenceChoice
  startDate: string
  timeZone: string
}>()

const emit = defineEmits<{ 'update:modelValue': [value: RecurrenceChoice] }>()

const { t } = useI18n()
const weekStart = useWeekStart()
const radioName = useId()

const SHORT: Record<Weekday, string> = { SU: 'sun', MO: 'mon', TU: 'tue', WE: 'wed', TH: 'thu', FR: 'fri', SA: 'sat' }

const startDay = computed(() => weekdayOf(props.startDate))
// A raw rule is sent as typed: the weekdays and end are off so they never look in force.
const rawRule = computed(() => props.modelValue.raw.trim() !== '')
const options = computed(() => [
  { value: 'none', label: t('calendarEditor.rec.none') },
  { value: 'daily', label: t('calendarEditor.rec.daily') },
  { value: 'weekly', label: t('calendarEditor.rec.weekly', { weekday: t(`calendarEditor.weekdays.${startDay.value}`) }) },
  { value: 'monthly', label: t('calendarEditor.rec.monthly') },
  { value: 'custom', label: t('calendarEditor.rec.custom') },
])
// The user's week order: Monday or Sunday first.
const days = computed(() => [...WEEKDAYS.slice(weekStart.value), ...WEEKDAYS.slice(0, weekStart.value)])

function update(patch: Partial<RecurrenceChoice>) {
  emit('update:modelValue', { ...props.modelValue, ...patch })
}

function setPreset(v: string) {
  const preset = v as RecurrencePreset
  // Custom starts from the start's weekday, as "weekly" would repeat.
  if (preset === 'custom' && !props.modelValue.days.length) update({ preset, days: [startDay.value] })
  else update({ preset })
}

function toggleDay(d: Weekday) {
  const cur = props.modelValue.days
  update({ days: cur.includes(d) ? cur.filter(x => x !== d) : [...cur, d] })
}

// The values of the ends not picked, so switching back keeps them.
const count = ref(10)
const until = ref('')
watch(
  () => props.modelValue.end,
  (end) => {
    if (end.kind === 'count') count.value = end.count
    if (end.kind === 'until') until.value = end.date
  },
  { immediate: true },
)

function monthAfter(date: string): string {
  const d = new Date(`${date}T00:00:00`)
  d.setMonth(d.getMonth() + 1)
  return fmtLocal(d)
}

function setEnd(kind: RecurrenceEnd['kind']) {
  if (kind === 'count') update({ end: { kind, count: count.value } })
  else if (kind === 'until') update({ end: { kind, date: until.value || monthAfter(props.startDate) } })
  else update({ end: { kind } })
}

function setCount(v: string) {
  count.value = Number(v)
  update({ end: { kind: 'count', count: count.value } })
}

function setUntil(v: string) {
  until.value = v
  update({ end: { kind: 'until', date: v } })
}

// A typed rule the choices can show becomes those choices; any other stays as typed.
function adoptRaw() {
  const parsed = parseRRule(props.modelValue.raw, props.startDate, props.timeZone)
  if (parsed) emit('update:modelValue', parsed)
}
</script>

<template>
  <div class="flex min-w-0 flex-1 flex-col gap-2">
    <AppSelect
      :model-value="modelValue.preset"
      :options="options"
      size="sm"
      :aria-label="t('calendarEditor.recurrence')"
      @update:model-value="setPreset"
    />
    <template v-if="modelValue.preset === 'custom'">
      <div role="group" :aria-label="t('calendarEditor.rec.days')" class="flex flex-wrap gap-1">
        <button
          v-for="d in days"
          :key="d"
          type="button"
          :aria-pressed="modelValue.days.includes(d)"
          :aria-label="t(`calendarEditor.weekdays.${d}`)"
          :disabled="rawRule"
          class="h-7 min-w-9 cursor-pointer rounded-md border px-2 text-xs focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
          :class="modelValue.days.includes(d) ? 'border-primary bg-primary text-primary-foreground' : 'border-input bg-card text-foreground hover:bg-accent'"
          @click="toggleDay(d)"
        >
          {{ t(`calendar.week.${SHORT[d]}`) }}
        </button>
      </div>
      <div role="radiogroup" :aria-label="t('calendarEditor.rec.end')" class="flex flex-wrap items-center gap-x-3 gap-y-1.5">
        <span class="text-xs text-muted-foreground" aria-hidden="true">{{ t('calendarEditor.rec.end') }}</span>
        <label class="flex cursor-pointer items-center gap-1.5">
          <input type="radio" :name="radioName" :checked="modelValue.end.kind === 'never'" :disabled="rawRule" class="h-4 w-4 shrink-0 accent-primary" @change="setEnd('never')">
          <span class="text-sm">{{ t('calendarEditor.rec.never') }}</span>
        </label>
        <span class="flex items-center gap-1.5">
          <label class="flex cursor-pointer items-center gap-1.5">
            <input type="radio" :name="radioName" :checked="modelValue.end.kind === 'count'" :disabled="rawRule" class="h-4 w-4 shrink-0 accent-primary" @change="setEnd('count')">
            <span class="text-sm">{{ t('calendarEditor.rec.after') }}</span>
          </label>
          <Input
            :model-value="String(count)"
            type="number"
            min="1"
            size="sm"
            :aria-label="t('calendarEditor.rec.times')"
            :disabled="rawRule"
            class="w-16"
            @update:model-value="setCount"
          />
          <span class="text-sm" aria-hidden="true">{{ t('calendarEditor.rec.times') }}</span>
        </span>
        <span class="flex items-center gap-1.5">
          <label class="flex cursor-pointer items-center gap-1.5">
            <input type="radio" :name="radioName" :checked="modelValue.end.kind === 'until'" :disabled="rawRule" class="h-4 w-4 shrink-0 accent-primary" @change="setEnd('until')">
            <span class="text-sm">{{ t('calendarEditor.rec.until') }}</span>
          </label>
          <DatePicker
            :model-value="until"
            :min="startDate"
            :aria-label="t('calendarEditor.rec.until')"
            :disabled="rawRule"
            class="w-36"
            @update:model-value="setUntil"
          />
        </span>
      </div>
      <Input
        :model-value="modelValue.raw"
        size="sm"
        mono
        :aria-label="t('calendarEditor.rec.raw')"
        placeholder="RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO"
        @update:model-value="update({ raw: $event })"
        @blur="adoptRaw"
      />
    </template>
  </div>
</template>
