<script setup lang="ts">
// Drawer section "When it runs": the repeat kind and its fields (every N minutes, a
// time, weekdays, one date). The drawer owns the form; this section only reports edits.
import { computed, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { AppSelect, Checkbox, FormField, Input } from '@/components/ui'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { TIMING_KINDS, dayName, toggleWeekday, type FormError, type ScheduleForm, type TimingKind } from '@/lib/schedules'

const props = defineProps<{
  form: ScheduleForm
  shownError: FormError | null
}>()
const emit = defineEmits<{
  patch: [p: Partial<ScheduleForm>]
  touch: [f: FormError]
}>()

const { t, locale } = useI18n()
// The weekday <label for> points at its Checkbox button, so the day text toggles it.
const dayIdBase = useId()
const kindOptions = computed(() => TIMING_KINDS.map((k) => ({ value: k, label: t(`schedules.kind.${k}`) })))
const WEEK = [1, 2, 3, 4, 5, 6, 0]

/** The form's one error, shown under the field it belongs to. */
function fieldError(field: FormError): string | null {
  return props.shownError === field ? t(`schedules.formError.${field}`) : null
}

function edit(p: Partial<ScheduleForm>, field: FormError) {
  emit('patch', p)
  emit('touch', field)
}
</script>

<template>
  <DetailSection id="schedule-section-when" :title="t('schedules.section.when')">
    <div class="flex flex-wrap items-start gap-3">
      <FormField :label="t('schedules.field.kind')">
        <AppSelect :model-value="form.kind" :options="kindOptions" class="w-48" @update:model-value="emit('patch', { kind: $event as TimingKind })" />
      </FormField>
      <FormField v-if="form.kind === 'interval'" :label="t('schedules.field.everyMinutes')" :error="fieldError('every_minutes')" @focusout="emit('touch', 'every_minutes')">
        <Input
          :model-value="form.every_minutes"
          type="number"
          size="sm"
          class="w-28"
          @update:model-value="edit({ every_minutes: Number($event) }, 'every_minutes')"
        />
      </FormField>
      <FormField v-if="form.kind === 'daily' || form.kind === 'weekly'" :label="t('schedules.field.time')" :error="fieldError('time')" @focusout="emit('touch', 'time')">
        <Input :model-value="form.time" type="time" size="sm" class="w-28" @update:model-value="edit({ time: String($event) }, 'time')" />
      </FormField>
      <FormField v-if="form.kind === 'once'" :label="t('schedules.field.onceAt')" :error="fieldError('once_at') ?? fieldError('once_past')" @focusout="emit('touch', 'once_at')">
        <Input :model-value="form.once_at" type="datetime-local" size="sm" class="w-52" @update:model-value="edit({ once_at: String($event) }, 'once_at')" />
      </FormField>
    </div>
    <FormField v-if="form.kind === 'weekly'" :label="t('schedules.field.weekdays')" :error="fieldError('weekdays')" group @focusout="emit('touch', 'weekdays')">
      <div class="flex flex-wrap gap-1.5">
        <label v-for="d in WEEK" :key="d" :for="`${dayIdBase}-${d}`" class="flex items-center gap-1 rounded border border-border px-2 py-1">
          <Checkbox
            :id="`${dayIdBase}-${d}`"
            :model-value="form.weekdays.includes(d)"
            :label="dayName(d, locale)"
            @update:model-value="edit({ weekdays: toggleWeekday(form.weekdays, d) }, 'weekdays')"
          />
          <span aria-hidden="true">{{ dayName(d, locale) }}</span>
        </label>
      </div>
    </FormField>
  </DetailSection>
</template>
