<script setup lang="ts">
// The question before a write on a recurring event ("this event or all events")
// and the delete confirmation (the event's name, the same choice when it
// repeats, whether its guests get an email). "This and following" is left to
// Google Calendar, reached through the link.
import { computed, nextTick, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Modal, Button, Checkbox } from '@/components/ui'
import { useGoogleCalendarStore, type CalEvent, type WriteScope } from '@/stores/googleCalendar'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { parseEventTime } from '@/lib/calendar'
import { withAuthUser } from '@/lib/calendarText'
import { occurrenceLabel, scopeDialogModel, type ScopeChoice } from '@/lib/calendarRecurrence'

const props = defineProps<{
  open: boolean
  mode: 'save' | 'delete'
  event: CalEvent | null
  dateChanged?: boolean
}>()

const emit = defineEmits<{
  confirm: [choice: ScopeChoice]
  cancel: []
}>()

const store = useGoogleCalendarStore()
const { t, locale } = useI18n()
const { openLink } = useOpenExternal()
const radioName = useId()
const notifyId = useId()
const dateHintId = useId()

const scope = ref<WriteScope>('instance')
const notify = ref(false)
const accountEmail = computed(() => store.accounts.find(a => a.id === props.event?.account_id)?.email || null)
const model = computed(() => scopeDialogModel(props.event, accountEmail.value))

const title = computed(() =>
  props.mode === 'save'
    ? t('calendarRecurrence.scopeTitle')
    : t('calendarRecurrence.deleteTitle', { name: props.event?.title || t('calendar.noTitle') }),
)
const notifyText = computed(() => t('calendarRecurrence.notifyGuests', { n: model.value.guestCount }, model.value.guestCount))
const dateLabel = computed(() => (props.event ? occurrenceLabel(parseEventTime(props.event).start, locale.value) : ''))
const googleLink = computed(() => {
  const ev = props.event
  if (!ev?.html_link) return ''
  return withAuthUser(ev.html_link, accountEmail.value)
})

const cancelBtn = ref<{ $el?: HTMLElement } | null>(null)
const firstRadio = ref<HTMLInputElement | null>(null)

// Each opening starts from the smallest change. Delete focuses Cancel, so Enter never deletes.
watch(
  () => props.open,
  async (open) => {
    if (!open) return
    scope.value = 'instance'
    notify.value = model.value.notifyDefault
    await nextTick()
    if (props.mode === 'delete') cancelBtn.value?.$el?.focus()
    else firstRadio.value?.focus()
  },
)

function confirm() {
  emit('confirm', { scope: scope.value, notify: model.value.guestCount > 0 && notify.value })
}
</script>

<template>
  <Modal
    :open="open"
    size="sm"
    hide-header
    :aria-label="t(mode === 'save' ? 'calendarRecurrence.saveDialogLabel' : 'calendarRecurrence.deleteDialogLabel')"
    @close="emit('cancel')"
  >
    <div class="flex flex-col gap-2.5 p-4">
      <h2 class="text-md font-semibold [overflow-wrap:anywhere]">{{ title }}</h2>

      <div v-if="model.recurring" role="radiogroup" :aria-label="title" class="flex flex-col gap-2">
        <label class="flex cursor-pointer items-center gap-2">
          <input ref="firstRadio" v-model="scope" type="radio" :name="radioName" value="instance" class="h-4 w-4 shrink-0 accent-primary">
          <span class="text-sm">{{ t('calendarRecurrence.thisOne', { date: dateLabel }) }}</span>
        </label>
        <label class="flex items-center gap-2" :class="dateChanged ? 'cursor-not-allowed opacity-50' : 'cursor-pointer'">
          <input v-model="scope" type="radio" :name="radioName" value="series" :disabled="dateChanged" :aria-describedby="dateChanged ? dateHintId : undefined" class="h-4 w-4 shrink-0 accent-primary">
          <span class="text-sm">{{ t('calendarRecurrence.all') }}</span>
        </label>
      </div>
      <p v-if="dateChanged" :id="dateHintId" class="text-xs text-muted-foreground">{{ t('calendarRecurrence.dateThisOnly') }}</p>

      <p v-if="mode === 'save' && googleLink" class="text-xs text-muted-foreground">
        {{ t('calendarRecurrence.followingHint') }}
        <a :href="googleLink" class="text-primary hover:underline" @click.prevent="openLink(googleLink, 'calendar.openSeriesOnGoogle')">{{ t('calendarRecurrence.openGoogle') }}</a>
      </p>

      <label v-if="mode === 'delete' && model.guestCount > 0" :for="notifyId" class="flex cursor-pointer items-center gap-2">
        <Checkbox :id="notifyId" v-model="notify" :label="notifyText" />
        <span class="text-sm" aria-hidden="true">{{ notifyText }}</span>
      </label>

      <div class="flex justify-end gap-2 pt-1">
        <Button ref="cancelBtn" :variant="mode === 'save' ? 'ghost' : 'outline'" size="sm" @click="emit('cancel')">
          {{ t('calendarRecurrence.cancel') }}
        </Button>
        <Button v-if="mode === 'save'" variant="primary" size="sm" @click="confirm">{{ t('calendarRecurrence.save') }}</Button>
        <Button v-else variant="destructive" size="sm" @click="confirm">{{ t('calendarRecurrence.delete') }}</Button>
      </div>
    </div>
  </Modal>
</template>
