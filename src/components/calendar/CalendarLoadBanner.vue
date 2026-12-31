<script setup lang="ts">
// The one global row above the grid when the range could not be loaded: a
// feature switch is off (read from the backend's `feature_disabled` code, so
// "Turn on" opens exactly those switches), the load failed, or the network is
// down and the grid shows the last data. One sentence + one button each.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Banner, Button } from '@/components/ui'
import { useOpenFeatures } from '@/composables/useOpenFeatures'
import { calendarBanner, clockTime } from '@/lib/calendarSync'
import { featureLabelKey } from '@/lib/featureErrors'
import { useGoogleCalendarStore } from '@/stores/googleCalendar'

const { t } = useI18n()
const store = useGoogleCalendarStore()
const openFeatures = useOpenFeatures()

const kind = computed(() =>
  calendarBanner({ error: store.error, featureIds: store.errorFeatureIds, staleAt: store.staleAt }),
)

const text = computed(() => {
  switch (kind.value) {
    case 'googleOff': return t('calendarSync.googleOff')
    case 'featureOff':
      return t('calendarSync.featureOff', {
        name: (store.errorFeatureIds ?? []).map(id => t(featureLabelKey(id))).join(', '),
      })
    case 'failed': return t('calendarSync.loadFailed', { reason: store.error })
    case 'offline': return t('calendarSync.offline', { time: clockTime(store.staleAt ?? 0) })
    default: return ''
  }
})

const isFeatureOff = computed(() => kind.value === 'googleOff' || kind.value === 'featureOff')

function act() {
  if (isFeatureOff.value) openFeatures(store.errorFeatureIds ?? [])
  else void store.fetchEvents(true)
}
</script>

<template>
  <div v-if="kind" class="px-6 py-2 border-b border-border/60 shrink-0">
    <Banner :tone="kind === 'offline' ? 'info' : 'destructive'" live>
      {{ text }}
      <template #actions>
        <Button variant="outline" size="xs" :disabled="!isFeatureOff && store.loading" @click="act">
          {{ isFeatureOff ? t('calendarSync.turnOn') : t('calendar.view.retry') }}
        </Button>
      </template>
    </Banner>
  </div>
</template>
