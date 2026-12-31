<script setup lang="ts">
// Drawer section "Runs with": the engine, Claude or Codex, as two radios. A schedule
// without an engine of its own shows the one it would run with (the Project's default,
// else the global one) checked; a pick is saved on the schedule (pinned).
import { useId } from 'vue'
import { useI18n } from 'vue-i18n'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import type { ScheduleForm } from '@/lib/schedules'
import type { Engine } from '@/lib/scheduleView'

const props = defineProps<{
  form: ScheduleForm
  /** The effective engine; null while the global settings are not loaded. */
  defaultEngine: Engine | null
}>()
const emit = defineEmits<{
  patch: [p: Partial<ScheduleForm>]
}>()

const { t } = useI18n()
const ENGINES: readonly Engine[] = ['claude', 'codex']
const LABEL: Record<Engine, string> = { claude: 'Claude', codex: 'Codex' }
const idBase = useId()
const isChecked = (e: Engine) => (props.form.engine || props.defaultEngine) === e

function pick(e: Engine) {
  // Without the global settings the effective engine is not known yet: no pick, and the
  // radios go back to what the form holds (nothing changed, so Vue would not redraw them).
  if (props.defaultEngine === null) {
    for (const other of ENGINES) {
      const input = document.getElementById(`${idBase}-${other}`)
      if (input instanceof HTMLInputElement) input.checked = isChecked(other)
    }
    return
  }
  emit('patch', { engine: e })
}
</script>

<template>
  <DetailSection id="schedule-section-runWith" :title="t('schedules.section.runWith')">
    <fieldset>
      <legend class="sr-only">{{ t('schedules.field.engine') }}</legend>
      <div class="grid grid-cols-2 gap-2">
        <label
          v-for="e in ENGINES"
          :key="e"
          class="flex cursor-pointer items-center gap-2 rounded-lg border px-3 py-2 transition-colors hover:bg-accent focus-within:ring-2 focus-within:ring-ring"
          :class="(form.engine || defaultEngine) === e ? 'border-primary' : 'border-border'"
        >
          <input
            :id="`${idBase}-${e}`"
            type="radio"
            :name="idBase"
            class="h-4 w-4 shrink-0 accent-primary focus-visible:outline-none"
            :checked="(form.engine || defaultEngine) === e"
            @change="pick(e)"
          >
          <span class="text-sm font-medium">{{ LABEL[e] }}</span>
        </label>
      </div>
    </fieldset>
  </DetailSection>
</template>
