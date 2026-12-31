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

const eventKey = () => `${props.event.calendar_id}|${props.event.id}`
// The answer sent from here, over the opened copy's. Dropped whenever a copy is
// opened (even of the same event): a fresh copy carries the real answer.
const answered = ref<RsvpResponse | null>(null)
watch(() => props.event, () => { answered.value = null })
// The event whose reply is in flight: only its buttons wait, not those of an event opened meanwhile.
const sendingKey = ref<string | null>(null)
const sending = computed(() => sendingKey.value === eventKey())

const current = computed(() => answered.value ?? props.event.self_response)

async function answer(response: RsvpResponse) {
  if (sending.value || response === current.value) return
  const key = eventKey()
  const opened = props.event
  const before = answered.value
  answered.value = response
  sendingKey.value = key
  try {
    await store.respondToEvent(props.event.account_id, props.event.calendar_id, props.event.id, response)
  } catch (e) {
    // A copy opened meanwhile already shows its own answer.
    if (props.event === opened) answered.value = before
    toastError(e, { summary: t('calendarRsvp.failed') })
  } finally {
    if (sendingKey.value === key) sendingKey.value = null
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
