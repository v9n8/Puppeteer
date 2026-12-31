<script setup lang="ts">
// "Going? Yes / Maybe / No" row of the event detail, shown when I am invited and
// not the organizer alone (lib/calendarRsvp.ts). The pressed answer changes at
// once: the `event` prop is the copy taken when the event was opened, while the
// store refetches the grid (where a declined event may then disappear).
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button } from '@/components/ui'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { RSVP_RESPONSES, showsRsvp, type RsvpResponse } from '@/lib/calendarRsvp'
import { isRsvpPending, rsvpKey, trackRsvp } from '@/lib/calendarRsvpPending'
import { useGoogleCalendarStore, type CalEvent } from '@/stores/googleCalendar'

const props = defineProps<{ event: CalEvent }>()

const store = useGoogleCalendarStore()
const { t } = useI18n()
const { toastError } = useFeatureErrorToast()

const labels = computed<Record<RsvpResponse, string>>(() => ({
  accepted: t('calendarRsvp.accepted'),
  tentative: t('calendarRsvp.tentative'),
  declined: t('calendarRsvp.declined'),
}))

// The answer sent from here, over the opened copy's. Dropped whenever a copy is
// opened (even of the same event): a fresh copy carries the real answer.
const answered = ref<RsvpResponse | null>(null)
watch(() => props.event, () => { answered.value = null })
// An event whose answer is in flight waits, in this row or one mounted after it
// (lib/calendarRsvpPending); an event with nothing in flight does not.
const sending = computed(() => isRsvpPending(rsvpKey(props.event)))

const current = computed(() => answered.value ?? props.event.self_response)

async function answer(response: RsvpResponse) {
  if (sending.value || response === current.value) return
  const opened = props.event
  const before = answered.value
  answered.value = response
  try {
    await trackRsvp(rsvpKey(opened), () =>
      store.respondToEvent(opened.account_id, opened.calendar_id, opened.id, response))
  } catch (e) {
    // A copy opened meanwhile already shows its own answer.
    if (props.event === opened) answered.value = before
    toastError(e, { summary: t('calendarRsvp.failed') })
  }
}
</script>

<template>
  <div v-if="showsRsvp(event)" class="flex items-center gap-2 px-3 pt-3">
    <span class="shrink-0 text-xs text-muted-foreground">{{ t('calendarRsvp.question') }}</span>
    <div role="group" :aria-label="t('calendarRsvp.group')" class="flex min-w-0 flex-1 gap-1.5">
      <Button
        v-for="r in RSVP_RESPONSES"
        :key="r"
        size="xs"
        class="flex-1"
        :variant="current === r ? 'primary' : 'outline'"
        :aria-pressed="current === r"
        :disabled="sending"
        @click="answer(r)"
      >{{ labels[r] }}</Button>
    </div>
  </div>
</template>
