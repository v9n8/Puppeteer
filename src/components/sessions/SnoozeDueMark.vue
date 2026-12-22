<script setup lang="ts">
// A snoozed session's due time (TU-11): an alarm clock and the local time it comes
// back, on a History row and a Board card. Nothing while the session is not snoozed.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlarmClock } from 'lucide-vue-next'
import { useSnoozedRunsStore } from '@/stores/snoozedRuns'
import { snoozeDueLabel } from '@/lib/snooze'
import { formatDateTime } from '@/lib/dateFormat'

const props = defineProps<{ runId: string }>()

const { t } = useI18n()
const snoozedRuns = useSnoozedRunsStore()
const until = computed(() => snoozedRuns.until(props.runId))
const title = computed(() => (until.value ? t('snooze.dueTooltip', { time: formatDateTime(until.value) }) : ''))
</script>

<template>
  <span v-if="until" class="flex shrink-0 items-center gap-1 font-mono text-2xs text-muted-foreground" :title="title">
    <AlarmClock class="h-3 w-3 shrink-0" aria-hidden="true" />{{ snoozeDueLabel(until) }}
  </span>
</template>
