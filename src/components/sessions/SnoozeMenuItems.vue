<script setup lang="ts">
// The "Snooze ▸" menu of one session (TU-11), as DropdownItems: the preset times
// (local, "this afternoon" only before 17:00), "Pick date & time…" (the window's one
// SnoozePickerDialog) and, while snoozed, "Unsnooze". The caller's DropdownMenu
// closes after a click, so the actions live in useSnoozeRun, not here.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlarmClockOff, CalendarClock } from 'lucide-vue-next'
import { DropdownItem, DropdownSeparator } from '@/components/ui'
import { useWeekStart } from '@/composables/useWeekStart'
import { useSnoozePicker, useSnoozeRun } from '@/composables/useSnoozeRun'
import { useSnoozedRunsStore } from '@/stores/snoozedRuns'
import { snoozeDueLabel, snoozePresets } from '@/lib/snooze'

const props = defineProps<{ runId: string }>()

const { t } = useI18n()
const weekStart = useWeekStart()
const snoozed = useSnoozedRunsStore()
const { snoozeRun, unsnoozeRun } = useSnoozeRun()
const { openPicker } = useSnoozePicker()

// Built when the submenu opens: it is mounted only while shown.
const now = new Date()
const options = computed(() => snoozePresets(now, weekStart.value))
const until = computed(() => snoozed.until(props.runId))
</script>

<template>
  <div role="group">
    <DropdownItem v-for="option in options" :key="option.preset" @click="snoozeRun(runId, option.at)">
      <span class="min-w-0 flex-1 truncate">{{ t(`snooze.preset.${option.preset}`) }}</span>
      <span class="shrink-0 font-mono text-2xs text-muted-foreground">{{ snoozeDueLabel(option.at.toISOString(), now) }}</span>
    </DropdownItem>
    <DropdownItem @click="openPicker(runId)">
      <CalendarClock class="h-3.5 w-3.5 shrink-0" />
      {{ t('snooze.menu.pick') }}
    </DropdownItem>
    <template v-if="until">
      <DropdownSeparator />
      <DropdownItem @click="unsnoozeRun(runId)">
        <AlarmClockOff class="h-3.5 w-3.5 shrink-0" />
        <span class="min-w-0 flex-1 truncate">{{ t('snooze.menu.unsnooze') }}</span>
        <span class="shrink-0 font-mono text-2xs text-muted-foreground">{{ snoozeDueLabel(until) }}</span>
      </DropdownItem>
    </template>
  </div>
</template>
