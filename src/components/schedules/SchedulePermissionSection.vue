<script setup lang="ts">
// Drawer section "What may the agent do when nobody is watching": the five permission
// modes as radios, each with its risk in words, and the picked mode's hint kept visible.
// "Do everything without asking" asks once before it is picked. Below them, the limits
// of a run nobody watches, read from Settings › Limits.
import { computed, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { useConfirm } from '@/composables/useConfirm'
import { PERMISSION_MODES, type ScheduleForm } from '@/lib/schedules'
import { limitsNote } from '@/lib/scheduleLimits'
import { pickMode } from '@/lib/scheduleView'
import { useAppSettingsStore } from '@/stores/appSettings'

const props = defineProps<{
  form: ScheduleForm
}>()
const emit = defineEmits<{
  patch: [p: Partial<ScheduleForm>]
}>()

const { t } = useI18n()
const { confirm } = useConfirm()
const idBase = useId()
const appSettings = useAppSettingsStore()
appSettings.ensureLoaded().catch((e) => console.warn('[schedules] settings load failed', e))

const limits = computed(() => {
  const s = appSettings.settings
  return s ? limitsNote(s.unattended_max_minutes, s.unattended_max_turns) : null
})

const RISK_TONE: Record<string, string> = {
  plan: 'text-success',
  auto: 'text-muted-foreground',
  default: 'text-warning',
  acceptEdits: 'text-warning',
  bypassPermissions: 'font-medium text-destructive',
}

/** The radios show the form again: after a cancelled pick nothing changed, so Vue would not redraw them. */
function showForm() {
  for (const m of PERMISSION_MODES) {
    const input = document.getElementById(`${idBase}-${m}`)
    if (input instanceof HTMLInputElement) input.checked = props.form.permission_mode === m
  }
}

async function pick(next: string) {
  const current = props.form.permission_mode
  showForm()
  const mode = await pickMode(current, next, () =>
    confirm({
      title: t('schedules.permission.bypassTitle'),
      message: t('schedules.permission.bypassAsk'),
      confirmLabel: t('schedules.permission.bypassConfirm'),
      variant: 'destructive',
      focusCancel: true,
    }),
  )
  if (mode !== current) emit('patch', { permission_mode: mode })
}
</script>

<template>
  <DetailSection id="schedule-section-permission" :title="t('schedules.section.permission')">
    <fieldset class="space-y-1.5">
      <legend class="sr-only">{{ t('schedules.section.permission') }}</legend>
      <label
        v-for="m in PERMISSION_MODES"
        :key="m"
        class="flex cursor-pointer flex-wrap items-center gap-x-2 gap-y-0.5 rounded-lg border px-3 py-2 transition-colors hover:bg-accent focus-within:ring-2 focus-within:ring-ring"
        :class="form.permission_mode === m ? 'border-primary' : 'border-border'"
      >
        <input
          :id="`${idBase}-${m}`"
          type="radio"
          :name="idBase"
          class="h-4 w-4 shrink-0 accent-primary focus-visible:outline-none"
          :checked="form.permission_mode === m"
          @change="pick(m)"
        >
        <span class="min-w-0 flex-1 text-sm" :class="form.permission_mode === m && 'font-medium'">{{ t(`schedules.mode.${m}`) }}</span>
        <span class="text-xs" :class="RISK_TONE[m] ?? 'text-muted-foreground'">{{ t(`schedules.permission.risk.${m}`) }}</span>
      </label>
    </fieldset>
    <!-- Visible, not a tip: for Accept edits / Bypass it warns that nobody watches a scheduled run. -->
    <p class="text-2xs text-muted-foreground">{{ t(`schedules.modeHint.${form.permission_mode}`) }}</p>
    <p v-if="limits" class="text-2xs text-muted-foreground">{{ t(limits.key, limits.params) }}</p>
  </DetailSection>
</template>
