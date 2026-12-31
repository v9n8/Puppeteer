<script setup lang="ts">
// "Next · in 8 min" card: the next timed event still to start today (lib/calendarPanel.ts
// nextUp), on top of the Today panel and of a narrow window's list. The card opens the
// event; "Join Meet" joins straight away. Nothing left today → no card.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button } from '@/components/ui'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { useMinuteClock } from '@/composables/useMinuteClock'
import { withAuthUser } from '@/lib/calendarText'
import { STARTS_SOON_MIN } from '@/lib/calendarAgenda'
import { hhmm } from '@/lib/calendarViews'
import { hasMeet, nextUp } from '@/lib/calendarPanel'
import { useGoogleCalendarStore, type CalEvent } from '@/stores/googleCalendar'

const props = defineProps<{
  events: CalEvent[]
  /** The narrow window adds the calendar's name to the time, as drawn. */
  showCalendar?: boolean
}>()
const emit = defineEmits<{ select: [ev: CalEvent] }>()

const { t } = useI18n()
const store = useGoogleCalendarStore()
const { openLink } = useOpenExternal()
const now = useMinuteClock()

const next = computed(() => nextUp(props.events, now.value))

const label = computed(() => {
  const n = next.value
  if (!n) return ''
  return n.minutes < STARTS_SOON_MIN
    ? t('calendarPanel.next.inMinutes', { n: n.minutes })
    : t('calendarPanel.next.at', { time: hhmm(n.start) })
})

function joinMeet(ev: CalEvent) {
  if (!ev.meet_link) return
  const email = store.accounts.find(a => a.id === ev.account_id)?.email || null
  openLink(withAuthUser(ev.meet_link, email), 'calendar.nextMeet')
}
</script>

<template>
  <div v-if="next" class="flex flex-col items-start gap-2 rounded-lg border border-border bg-muted/40 p-3">
    <button
      type="button"
      class="flex w-full min-w-0 cursor-pointer flex-col rounded-sm text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      @click="emit('select', next.event)"
    >
      <span class="text-2xs font-semibold uppercase tracking-wide text-muted-foreground">{{ label }}</span>
      <span class="mt-1 truncate text-sm font-medium text-foreground">{{ next.event.title || t('calendar.noTitle') }}</span>
      <span class="truncate text-xs text-muted-foreground">
        {{ hhmm(next.start) }} – {{ hhmm(next.end) }}<template v-if="showCalendar"> · {{ next.event.calendar_summary }}</template>
      </span>
    </button>
    <Button v-if="hasMeet(next.event)" variant="primary" size="xs" @click="joinMeet(next.event)">
      {{ t('calendarPanel.joinMeet') }}
    </Button>
  </div>
</template>
