<script setup lang="ts">
// "Run history (n)" in a schedule's drawer: how many runs it keeps, and a way to the
// Run history tab filtered to it. Counted again on each reload of the list, which
// follows every run history write (`schedules:changed`).
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { History } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { firingsArgs, historyFilterFromQuery, listFirings } from '@/lib/scheduleHistory'
import type { Schedule } from '@/lib/schedules'

const props = defineProps<{
  /** A new object on each list reload. */
  schedule: Schedule
}>()
const emit = defineEmits<{ click: [] }>()

const { t } = useI18n()
const count = ref<number | null>(null)
let ticket = 0

async function load() {
  const mine = ++ticket
  const query = { ...firingsArgs(historyFilterFromQuery({ schedule: props.schedule.id })), per_page: 1 }
  try {
    const page = await listFirings({ invoke }, query)
    if (mine === ticket) count.value = page.counts.all
  } catch (e) {
    // The label goes without a number; the tab shows the error when opened.
    console.warn('[schedules] run history count failed', props.schedule.id, e)
  }
}

// Another schedule drops the old number at once; a reload of the same one keeps it meanwhile.
watch(() => props.schedule.id, () => (count.value = null))
watch(() => props.schedule, () => void load(), { immediate: true })
</script>

<template>
  <Button variant="outline" size="sm" :title="t('schedules.history.buttonTitle')" @click="emit('click')">
    <History class="h-3.5 w-3.5" />
    {{ count === null ? t('schedules.history.button') : t('schedules.history.buttonCount', { n: count }) }}
  </Button>
</template>
