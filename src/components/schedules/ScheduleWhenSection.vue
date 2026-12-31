<script setup lang="ts">
// Drawer section "When it runs": three kinds as radios (every N minutes or hours from a
// start time; picked weekdays at one or more times, all seven saved as daily; once), the
// missed-slot policy, and the next two slots. The drawer owns the form; this section only
// reports edits, and tells it while a picker holds typed text it could not read.
import { computed, reactive, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Plus, X } from 'lucide-vue-next'
import { AppSelect, Button, Checkbox, FormField, Input, TimePicker } from '@/components/ui'
import DatePicker from '@/components/ui/DatePicker.vue'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { WEEKDAY_KEYS, todayYmd } from '@/lib/calendarGrid'
import { CATCH_UP_POLICIES, WHEN_KINDS, dayName, toggleWeekday, type CatchUp, type FormError, type ScheduleForm } from '@/lib/schedules'
import { MAX_TIMES, addTime, joinOnce, removeTime, splitOnce, type EveryUnit } from '@/lib/scheduleWhen'
import { useSchedulePreview } from './useSchedulePreview'

const props = defineProps<{
  form: ScheduleForm
  shownError: FormError | null
}>()
const emit = defineEmits<{
  patch: [p: Partial<ScheduleForm>]
  touch: [f: FormError]
  /** A picker keeps its last good value while its typed text is invalid: Save must wait. */
  'picker-invalid': [bad: boolean]
}>()

const { t, locale } = useI18n()
// Radios share one name; each weekday <label for> points at its Checkbox button, so the day text toggles it.
const idBase = useId()
const WEEK = [1, 2, 3, 4, 5, 6, 0]
const UNITS: readonly EveryUnit[] = ['minutes', 'hours']
const unitOptions = computed(() => UNITS.map((u) => ({ value: u, label: t(`schedules.when.unit.${u}`) })))
const catchUpOptions = computed(() => CATCH_UP_POLICIES.map((p) => ({ value: p, label: t(`schedules.when.catchUp.${p}`) })))
const once = computed(() => splitOnce(props.form.once_at))
const today = todayYmd()
const preview = useSchedulePreview(() => props.form)

const badPickers = reactive(new Set<string>())
function pickerInvalid(key: string, bad: boolean) {
  if (bad) badPickers.add(key)
  else badPickers.delete(key)
}
// Sync, so the drawer's Save is off within the blur that failed the commit.
watch(() => badPickers.size > 0, (bad) => emit('picker-invalid', bad), { flush: 'sync' })

/** The form's one error, shown under the field it belongs to. */
function fieldError(field: FormError): string | null {
  return props.shownError === field ? t(`schedules.formError.${field}`) : null
}

function edit(p: Partial<ScheduleForm>, field: FormError) {
  emit('patch', p)
  emit('touch', field)
}

/** N and its unit also decide whether the start time fits (up to 24 hours), so that error may show too. */
function editInterval(p: Partial<ScheduleForm>) {
  edit(p, 'every_minutes')
  emit('touch', 'anchor')
}

// One stable id per time row, so removing a row does not hand its picker (typed text,
// invalid state) to the next one. Set before the patch; a whole new list (another
// schedule opened) gets new ids.
let nextRowId = 0
const rowIds = ref<number[]>([])
watch(
  () => props.form.times.length,
  (n) => {
    if (rowIds.value.length !== n) rowIds.value = Array.from({ length: n }, () => nextRowId++)
  },
  { immediate: true },
)
// Each row carries its id, so a picker's handlers keep the id it was rendered with: the
// picker of a removed row clears its own invalid flag as it unmounts, after `rowIds` moved on.
const rows = computed(() => props.form.times.map((time, i) => ({ id: rowIds.value[i], time })))

function setTime(i: number, value: string) {
  edit({ times: props.form.times.map((x, j) => (j === i ? value : x)) }, 'time')
}

function addRow() {
  if (props.form.times.length >= MAX_TIMES) return
  rowIds.value = [...rowIds.value, nextRowId++]
  edit({ times: addTime(props.form.times) }, 'time')
}

function removeRow(i: number) {
  if (props.form.times.length <= 1) return
  rowIds.value = rowIds.value.filter((_, j) => j !== i)
  edit({ times: removeTime(props.form.times, i) }, 'time')
}

/** A weekday chip's name starts with its visible text ("T2"), then the full name ("Thứ 2"). */
function dayChipName(d: number): string {
  return t('schedules.when.dayChip', { short: t(`dateTimePicker.weekdays.${WEEKDAY_KEYS[d]}`), long: dayName(d, locale.value) })
}
</script>

<template>
  <DetailSection id="schedule-section-when" :title="t('schedules.section.when')">
    <fieldset class="space-y-1.5">
      <legend class="sr-only">{{ t('schedules.section.when') }}</legend>
      <div
        v-for="k in WHEN_KINDS"
        :key="k"
        class="rounded-lg border px-3 py-2 transition-colors"
        :class="form.kind === k ? 'border-primary' : 'border-border'"
      >
        <label class="flex w-fit cursor-pointer items-center gap-2 rounded focus-within:ring-2 focus-within:ring-ring">
          <input
            :id="`${idBase}-${k}`"
            type="radio"
            :name="idBase"
            class="h-4 w-4 shrink-0 accent-primary focus-visible:outline-none"
            :checked="form.kind === k"
            @change="emit('patch', { kind: k })"
          >
          <span class="text-sm" :class="form.kind === k && 'font-medium'">{{ t(`schedules.kind.${k}`) }}</span>
        </label>

        <div v-if="form.kind === k && k === 'interval'" class="mt-2 flex flex-wrap items-start gap-3 pl-6">
          <FormField :label="t('schedules.when.every')" :error="fieldError('every_minutes')" group @focusout="emit('touch', 'every_minutes')">
            <div class="flex gap-1.5">
              <Input
                :model-value="form.every_n"
                type="number"
                min="1"
                size="sm"
                class="w-20"
                :aria-label="t('schedules.when.everyN')"
                @update:model-value="editInterval({ every_n: Number($event) })"
              />
              <AppSelect
                :model-value="form.every_unit"
                :options="unitOptions"
                :aria-label="t('schedules.when.unitLabel')"
                class="w-24"
                @update:model-value="editInterval({ every_unit: $event as EveryUnit })"
              />
            </div>
          </FormField>
          <FormField :label="t('schedules.when.from')" :error="fieldError('anchor')" @focusout="emit('touch', 'anchor')">
            <TimePicker :model-value="form.anchor" @update:model-value="edit({ anchor: $event }, 'anchor')" @invalid-change="pickerInvalid('anchor', $event)" />
          </FormField>
        </div>

        <div v-if="form.kind === k && k === 'weekly'" class="mt-2 space-y-3 pl-6">
          <FormField :label="t('schedules.field.weekdays')" :error="fieldError('weekdays')" group @focusout="emit('touch', 'weekdays')">
            <div class="flex flex-wrap gap-1.5">
              <label v-for="d in WEEK" :key="d" :for="`${idBase}-day-${d}`" class="flex items-center gap-1 rounded border border-border px-2 py-1">
                <Checkbox
                  :id="`${idBase}-day-${d}`"
                  :model-value="form.weekdays.includes(d)"
                  :label="dayChipName(d)"
                  @update:model-value="edit({ weekdays: toggleWeekday(form.weekdays, d) }, 'weekdays')"
                />
                <span aria-hidden="true">{{ t(`dateTimePicker.weekdays.${WEEKDAY_KEYS[d]}`) }}</span>
              </label>
            </div>
          </FormField>
          <FormField :label="t('schedules.field.time')" :error="fieldError('time')" group @focusout="emit('touch', 'time')">
            <div class="flex flex-wrap items-center gap-1.5">
              <span v-for="(row, i) in rows" :key="row.id" class="inline-flex items-center">
                <TimePicker
                  :model-value="row.time"
                  :clearable="false"
                  :aria-label="t('schedules.when.timeN', { n: i + 1 })"
                  @update:model-value="setTime(i, $event)"
                  @invalid-change="pickerInvalid(`time-${row.id}`, $event)"
                />
                <Button
                  v-if="form.times.length > 1"
                  variant="ghost"
                  size="icon-sm"
                  :title="t('schedules.when.removeTime', { time: row.time })"
                  :aria-label="t('schedules.when.removeTime', { time: row.time })"
                  @click="removeRow(i)"
                >
                  <X class="h-3.5 w-3.5" />
                </Button>
              </span>
              <Button variant="ghost" size="xs" :disabled="form.times.length >= MAX_TIMES" @click="addRow">
                <Plus class="h-3.5 w-3.5" />{{ t('schedules.when.addTime') }}
              </Button>
            </div>
          </FormField>
        </div>

        <div v-if="form.kind === k && k === 'once'" class="mt-2 pl-6">
          <FormField :label="t('schedules.field.onceAt')" :error="fieldError('once_at') ?? fieldError('once_past')" group @focusout="emit('touch', 'once_at')">
            <div class="flex flex-wrap gap-1.5">
              <DatePicker
                :model-value="once.date"
                :min="today"
                clearable
                :aria-label="t('schedules.when.onceDate')"
                class="w-36"
                @update:model-value="edit({ once_at: joinOnce($event, once.time) }, 'once_at')"
                @invalid-change="pickerInvalid('once-date', $event)"
              />
              <TimePicker
                :model-value="once.time"
                :clearable="false"
                :aria-label="t('schedules.when.onceTime')"
                @update:model-value="edit({ once_at: joinOnce(once.date, $event) }, 'once_at')"
                @invalid-change="pickerInvalid('once-time', $event)"
              />
            </div>
          </FormField>
        </div>
      </div>
    </fieldset>
    <FormField :label="t('schedules.when.catchUp.label')">
      <AppSelect :model-value="form.catch_up" :options="catchUpOptions" @update:model-value="emit('patch', { catch_up: $event as CatchUp })" />
    </FormField>
    <!-- Always rendered (empty while hidden): a live region inserted with its text is often not announced. -->
    <p aria-live="polite" class="text-2xs text-muted-foreground">{{ preview ?? '' }}</p>
  </DetailSection>
</template>
