<script setup lang="ts">
// Calendar refresh button: icon only, so the header carries no standing text.
// Its tooltip says how old the data on screen is; a click reloads the range
// past the cache, and the icon spins while any load runs.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { RefreshCw } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useMinuteClock } from '@/composables/useMinuteClock'
import { updatedLabel } from '@/lib/calendarSync'
import { useGoogleCalendarStore } from '@/stores/googleCalendar'

const { t } = useI18n()
const store = useGoogleCalendarStore()
const clock = useMinuteClock()

const label = computed(() => {
  const { key, n } = updatedLabel(store.lastFetchedAt, clock.value.getTime())
  return key === 'updatedAgo' ? t('calendarSync.updatedAgo', { n }, n) : t(`calendarSync.${key}`)
})
</script>

<template>
  <Button
    variant="outline"
    size="icon-sm"
    :aria-label="label"
    :title="label"
    :disabled="store.loading"
    @click="store.fetchEvents(true)"
  >
    <RefreshCw class="h-3.5 w-3.5" :class="store.loading && 'animate-spin'" />
  </Button>
</template>
