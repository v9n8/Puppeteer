<script setup lang="ts">
// Tab "Run history" of the Schedules screen; `scheduleId` narrows it to one schedule.
// Placeholder until the run history table lands.
import { History } from 'lucide-vue-next'
import { useI18n } from 'vue-i18n'
import { EmptyState } from '@/components/ui'

defineProps<{
  scheduleId: string | null
}>()

const { t } = useI18n()
</script>

<template>
  <EmptyState :icon="History" :title="t('schedules.tabs.historyEmpty')" />
</template>
