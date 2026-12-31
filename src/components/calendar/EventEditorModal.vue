<script setup lang="ts">
// Create / edit a Google Calendar event. Uses the shared UI primitives
// (Modal/Input/Textarea/Button/Badge/AppSelect/DatePicker/TimePicker) and the
// write actions on the googleCalendar store. Edit mode prefills the fields
// carried by CalEvent (title, time, location, description, all-day, guests,
// Google reminders); guests and reminders go out only when changed, since a
// PATCH replaces the whole list. Recurrence is not carried, so it starts empty.
// Saving an occurrence of a recurring event asks "this event / all events"
// first; guests are emailed only for changes that matter to them.
import { computed, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Plus, X, Video, CalendarClock } from 'lucide-vue-next'
import { Modal, Button, FormField, Input, Textarea, Badge, AppSelect, ToggleSwitch, TimePicker } from '@/components/ui'
import DatePicker from '@/components/ui/DatePicker.vue'
import {
  useGoogleCalendarStore,
  type CalEvent,
  type EventPayload,
  type EventDateTimePayload,
  type EventReminderOverride,
  type CalAttendee,
  type CalReminders,
  type WriteScope,
} from '@/stores/googleCalendar'
import { useToast } from '@/composables/useToast'
import { backendErrorText } from '@/lib/backendError'
import { parseEventTime, fmtLocal, addDays } from '@/lib/calendar'
import { attendeeEmails, reminderRows, guestAndReminderPatch } from '@/lib/calendarEdit'
import { splitCalendarKey } from '@/lib/calendarQuickCreate'
import {
  defaultSendUpdates,
  guestEmails,
  notGuestEmails,
  selfEmails,
  seriesPayload,
  type ScopeChoice,
  type WriteSnapshot,
} from '@/lib/calendarRecurrence'
import EventScopeDialog from './EventScopeDialog.vue'
import { DATE_PATTERNS, dateFieldFormat } from '@/lib/datePickerInput'
import { enterUnlessIme } from '@/lib/imeKey'

const props = defineProps<{
  open: boolean
  mode: 'create' | 'edit'
  /** Required in edit mode — source for the prefill. */
  event?: CalEvent | null
  /** Prefill start when creating from a clicked empty grid cell. */
  defaultStart?: Date | null
  /** Create mode: the title typed in quick create. */
  defaultTitle?: string
  /** Create mode: `"<accountId>|<calendarId>"` quick create was going to use; ignored when not writable. */
  defaultCalendar?: string
}>()

const emit = defineEmits<{
  close: []
  saved: [ev: CalEvent]
}>()

const store = useGoogleCalendarStore()
const { toast } = useToast()
const { t, locale } = useI18n()

interface FormState {
  title: string
  accountId: string
  calendarId: string
  allDay: boolean
  startDate: string
  startTime: string
  endDate: string
  endTime: string
  location: string
  description: string
  attendees: string[]
  attendeeDraft: string
  reminders: EventReminderOverride[]
  recurrencePreset: 'none' | 'daily' | 'weekly' | 'monthly' | 'custom'
  customRRule: string
  addMeet: boolean
}

function hhmm(d: Date): string {
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

function emptyForm(): FormState {
  const now = new Date()
  now.setMinutes(0, 0, 0)
  const later = new Date(now.getTime() + 60 * 60 * 1000)
  return {
    title: '',
    accountId: '',
    calendarId: '',
    allDay: false,
    startDate: fmtLocal(now),
    startTime: hhmm(now),
    endDate: fmtLocal(later),
    endTime: hhmm(later),
    location: '',
    description: '',
    attendees: [],
    attendeeDraft: '',
    reminders: [],
    recurrencePreset: 'none',
    customRRule: '',
    addMeet: false,
  }
}

const form = reactive<FormState>(emptyForm())
const submitting = ref(false)
// Guests and reminders as Google had them when the editor opened; the payload diffs against this.
let initial: { attendees: CalAttendee[]; reminders: CalReminders | null } = { attendees: [], reminders: null }
// The event as the form first showed it (edit only); decides whether guests are emailed.
let before: WriteSnapshot | null = null

// ── Pickers (writable calendars only) ─────────────────────────────────────
const writableAccountOptions = computed(() => {
  const ids = new Set(store.writableCalendars.map(c => c.account_id))
  return store.accounts
    .filter(a => ids.has(a.id))
    .map(a => ({ value: a.id, label: a.label }))
})

const calendarOptions = computed(() =>
  store.writableCalendars
    .filter(c => c.account_id === form.accountId)
    .map(c => ({ value: c.calendar_id, label: c.summary || c.calendar_id })),
)

function defaultCalendarFor(accountId: string): string {
  const cals = store.writableCalendars.filter(c => c.account_id === accountId)
  const primary = cals.find(c => c.primary)
  return primary?.calendar_id ?? cals[0]?.calendar_id ?? ''
}

// When the account changes, reset the calendar to that account's primary.
watch(
  () => form.accountId,
  (id) => {
    if (!id) return
    const stillValid = store.writableCalendars.some(
      c => c.account_id === id && c.calendar_id === form.calendarId,
    )
    if (!stillValid) form.calendarId = defaultCalendarFor(id)
  },
)

// ── Reset / prefill whenever the modal opens ──────────────────────────────
function reset() {
  Object.assign(form, emptyForm())
  initial = { attendees: [], reminders: null }
  before = null

  if (props.mode === 'edit' && props.event) {
    const ev = props.event
    const p = parseEventTime(ev)
    form.title = ev.title
    form.accountId = ev.account_id
    form.calendarId = ev.calendar_id
    form.allDay = p.allDay
    form.startDate = fmtLocal(p.start)
    form.endDate = fmtLocal(p.end)
    if (!p.allDay) {
      form.startTime = hhmm(p.start)
      form.endTime = hhmm(p.end)
    }
    form.location = ev.location ?? ''
    form.description = ev.description ?? ''
    initial = { attendees: ev.attendees, reminders: ev.reminders }
    form.attendees = attendeeEmails(ev.attendees)
    form.reminders = reminderRows(ev.reminders)
    before = {
      start: buildDateTime(form.startDate, form.startTime),
      end: buildEndDateTime(),
      location: form.location,
      ...people(),
      meet: !!ev.meet_link,
    }
    return
  }

  // Create mode — seed the first writable account/calendar.
  const firstAcc = writableAccountOptions.value[0]?.value ?? ''
  form.accountId = firstAcc
  form.calendarId = defaultCalendarFor(firstAcc)

  if (props.defaultStart) {
    const start = props.defaultStart
    const end = new Date(start.getTime() + 60 * 60 * 1000)
    form.startDate = fmtLocal(start)
    form.startTime = hhmm(start)
    form.endDate = fmtLocal(end)
    form.endTime = hhmm(end)
  }

  // From quick create: keep what was typed and the calendar it showed.
  const cal = props.defaultCalendar ? splitCalendarKey(props.defaultCalendar) : null
  if (cal && store.writableCalendars.some(c => c.account_id === cal.accountId && c.calendar_id === cal.calendarId)) {
    form.accountId = cal.accountId
    form.calendarId = cal.calendarId
  }
  if (props.defaultTitle) form.title = props.defaultTitle
}

watch(
  () => props.open,
  (open) => {
    if (open) reset()
  },
)

// ── Attendees (email chips) ───────────────────────────────────────────────
const EMAIL_RE = /^[^\s@]+@[^\s@]+\.[^\s@]+$/

function addAttendee() {
  const email = form.attendeeDraft.trim()
  if (!email) return
  if (!EMAIL_RE.test(email)) {
    toast.error(t('calendar.editor.invalidEmail'))
    return
  }
  if (!form.attendees.includes(email)) form.attendees.push(email)
  form.attendeeDraft = ''
}

function removeAttendee(email: string) {
  form.attendees = form.attendees.filter(e => e !== email)
}

// ── Reminders ─────────────────────────────────────────────────────────────
const REMINDER_METHODS = computed(() => [
  { value: 'popup', label: t('calendar.editor.reminderPopup') },
  { value: 'email', label: t('calendar.editor.reminderEmail') },
])

function addReminder() {
  form.reminders.push({ method: 'popup', minutes: 10 })
}

function removeReminder(i: number) {
  form.reminders.splice(i, 1)
}

// ── Recurrence ────────────────────────────────────────────────────────────
const RECURRENCE_OPTIONS = computed(() => [
  { value: 'none', label: t('calendar.editor.recNone') },
  { value: 'daily', label: t('calendar.editor.recDaily') },
  { value: 'weekly', label: t('calendar.editor.recWeekly') },
  { value: 'monthly', label: t('calendar.editor.recMonthly') },
  { value: 'custom', label: t('calendar.editor.recCustom') },
])

// ── Validation ────────────────────────────────────────────────────────────
// A picker keeps its last good value while its typed text is invalid; Save must not send that.
const badDate = reactive({ start: false, end: false, endBeforeStart: false })
const badTime = reactive({ start: false, end: false })

function onEndDateInvalid(bad: boolean, outOfRange: boolean) {
  badDate.end = bad
  badDate.endBeforeStart = outOfRange
}

const validationErrors = computed<string[]>(() => {
  const errs: string[] = []
  if (!form.calendarId) errs.push(t('calendar.editor.errChooseCalendar'))

  if (badDate.start || (badDate.end && !badDate.endBeforeStart)) {
    errs.push(t('dateTimePicker.dateInvalid', { format: DATE_PATTERNS[dateFieldFormat(locale.value)] }))
  } else if (badDate.end) {
    // A real end date before the start (the End picker's `min`): the same rule as the stored dates.
    errs.push(t('calendar.editor.errEndBeforeStartDate'))
  } else if (form.allDay) {
    if (form.endDate < form.startDate) {
      errs.push(t('calendar.editor.errEndBeforeStartDate'))
    }
  } else if (badTime.start || badTime.end) {
    errs.push(t('dateTimePicker.timeInvalid'))
  } else {
    const start = new Date(`${form.startDate}T${form.startTime}:00`)
    const end = new Date(`${form.endDate}T${form.endTime}:00`)
    if (!(end.getTime() > start.getTime())) {
      errs.push(t('calendar.editor.errEndBeforeStartTime'))
    }
  }

  for (const email of form.attendees) {
    if (!EMAIL_RE.test(email)) {
      errs.push(t('calendar.editor.errInvalidEmail', { email }))
      break
    }
  }

  if (form.recurrencePreset === 'custom' && !/^RRULE:/i.test(form.customRRule.trim())) {
    errs.push(t('calendar.editor.errRRule'))
  }

  return errs
})

const firstError = computed(() => validationErrors.value[0] ?? '')
const canSubmit = computed(() => validationErrors.value.length === 0 && !submitting.value)

// ── Build the EventPayload ────────────────────────────────────────────────
const LOCAL_TZ = Intl.DateTimeFormat().resolvedOptions().timeZone

function buildDateTime(dateStr: string, timeStr: string): EventDateTimePayload {
  if (form.allDay) return { date: dateStr }
  return { dateTime: `${dateStr}T${timeStr}:00`, timeZone: LOCAL_TZ }
}

function buildEndDateTime(): EventDateTimePayload {
  if (form.allDay) {
    // Google end date is EXCLUSIVE → push the picked day forward by one.
    const exclusive = addDays(new Date(`${form.endDate}T00:00:00`), 1)
    return { date: fmtLocal(exclusive) }
  }
  return { dateTime: `${form.endDate}T${form.endTime}:00`, timeZone: LOCAL_TZ }
}

function recurrenceLines(): string[] | undefined {
  switch (form.recurrencePreset) {
    case 'daily':
      return ['RRULE:FREQ=DAILY']
    case 'weekly':
      return ['RRULE:FREQ=WEEKLY']
    case 'monthly':
      return ['RRULE:FREQ=MONTHLY']
    case 'custom':
      return [form.customRRule.trim()]
    default:
      return undefined
  }
}

function buildPayload(): EventPayload {
  const payload: EventPayload = {
    summary: form.title,
    location: form.location,
    description: form.description,
    start: buildDateTime(form.startDate, form.startTime),
    end: buildEndDateTime(),
  }

  Object.assign(payload, guestAndReminderPatch(initial, form.attendees, form.reminders))

  const rec = recurrenceLines()
  if (rec) payload.recurrence = rec

  if (form.addMeet) {
    payload.conferenceData = {
      createRequest: {
        requestId: crypto.randomUUID(),
        conferenceSolutionKey: { type: 'hangoutsMeet' },
      },
    }
  }

  return payload
}

/** Who can be mailed (people other than me) and the whole list other than me (rooms included). */
function people(): Pick<WriteSnapshot, 'guests' | 'attendees'> {
  const ev = props.event ?? null
  const email = store.accounts.find(a => a.id === (ev?.account_id ?? form.accountId))?.email ?? null
  return {
    guests: guestEmails(form.attendees, notGuestEmails(ev, email)),
    attendees: guestEmails(form.attendees, selfEmails(ev, email)),
  }
}

// ── Scope question (an occurrence of a recurring event) ───────────────────
const scopeAsk = ref<((choice: ScopeChoice | null) => void) | null>(null)

function askScope(): Promise<ScopeChoice | null> {
  return new Promise(resolve => { scopeAsk.value = resolve })
}

function answerScope(choice: ScopeChoice | null) {
  scopeAsk.value?.(choice)
  scopeAsk.value = null
}

// ── Submit ────────────────────────────────────────────────────────────────
async function submit() {
  if (!canSubmit.value || scopeAsk.value) return
  let scope: WriteScope = 'instance'
  if (isEdit.value && props.event?.recurring_event_id) {
    const choice = await askScope()
    // Cancel: nothing is written and the form keeps what was typed.
    if (!choice) return
    scope = choice.scope
  }
  submitting.value = true
  try {
    let payload = buildPayload()
    if (scope === 'series' && before) payload = seriesPayload(before, payload, props.event!.time_zone)
    // Judged on what is actually sent: an "all events" edit that drops the times mails nobody for them.
    const sendUpdates = defaultSendUpdates(before, {
      start: payload.start,
      end: payload.end,
      location: payload.location,
      recurrence: payload.recurrence,
      ...people(),
      meet: (before?.meet ?? false) || form.addMeet,
    })
    const ev =
      props.mode === 'create'
        ? await store.createEvent(form.accountId, form.calendarId, payload, { sendUpdates })
        : await store.updateEvent(
            props.event!.account_id,
            props.event!.calendar_id,
            props.event!.id,
            payload,
            { sendUpdates, scope },
          )
    toast.success(props.mode === 'create' ? t('calendar.editor.createSuccess') : t('calendar.editor.updateSuccess'))
    emit('saved', ev)
    emit('close')
  } catch (e) {
    // A coded error reads as a sentence; its raw detail goes to the second line.
    const msg = backendErrorText(e, t)
    toast.error(t('calendar.editor.saveFailed', { msg }), undefined, undefined, msg === String(e) ? undefined : String(e))
  } finally {
    submitting.value = false
  }
}

const modalTitle = computed(() => (props.mode === 'create' ? t('calendar.editor.createTitle') : t('calendar.editor.editTitle')))
const isEdit = computed(() => props.mode === 'edit')
</script>

<template>
  <Modal :open="open" :title="modalTitle" size="lg" scroll-body :dismiss-on-overlay="false" @close="emit('close')">
    <div class="flex flex-col gap-3 p-4">
      <!-- Title -->
      <FormField :label="t('calendar.editor.titleLabel')">
        <Input v-model="form.title" size="sm" :placeholder="t('calendar.editor.titlePlaceholder')" />
      </FormField>

      <!-- Account + calendar -->
      <div class="grid grid-cols-2 gap-3">
        <FormField :label="t('calendar.editor.accountLabel')">
          <AppSelect
            v-model="form.accountId"
            :options="writableAccountOptions"
            size="sm"
            :placeholder="t('calendar.editor.accountPlaceholder')"
            :disabled="isEdit"
          />
        </FormField>
        <FormField :label="t('calendar.editor.calendarLabel')">
          <AppSelect
            v-model="form.calendarId"
            :options="calendarOptions"
            size="sm"
            :placeholder="t('calendar.editor.calendarPlaceholder')"
            :disabled="isEdit"
          />
        </FormField>
      </div>

      <!-- All-day toggle -->
      <button
        type="button"
        role="switch"
        :aria-checked="form.allDay"
        class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        @click="form.allDay = !form.allDay"
      >
        <CalendarClock class="h-4 w-4 shrink-0 text-muted-foreground" />
        <span class="min-w-0 flex-1 text-sm text-foreground">{{ t('calendar.editor.allDay') }}</span>
        <ToggleSwitch indicator :checked="form.allDay" />
      </button>

      <!-- Start / end -->
      <div class="grid grid-cols-2 gap-3">
        <FormField :label="t('calendar.editor.start')" group>
          <div class="flex items-start gap-2">
            <DatePicker v-model="form.startDate" :aria-label="t('calendar.editor.start')" class="min-w-0 flex-1" @invalid-change="badDate.start = $event" />
            <TimePicker v-if="!form.allDay" v-model="form.startTime" :clearable="false" :aria-label="t('calendar.editor.startTime')" class="shrink-0" @invalid-change="badTime.start = $event" />
          </div>
        </FormField>
        <FormField :label="t('calendar.editor.end')" group>
          <div class="flex items-start gap-2">
            <DatePicker v-model="form.endDate" :min="form.startDate" :aria-label="t('calendar.editor.end')" class="min-w-0 flex-1" @invalid-change="onEndDateInvalid" />
            <TimePicker v-if="!form.allDay" v-model="form.endTime" :clearable="false" :aria-label="t('calendar.editor.endTime')" class="shrink-0" @invalid-change="badTime.end = $event" />
          </div>
        </FormField>
      </div>

      <!-- Location -->
      <FormField :label="t('calendar.editor.locationLabel')">
        <Input v-model="form.location" size="sm" :placeholder="t('calendar.editor.locationPlaceholder')" />
      </FormField>

      <!-- Description -->
      <FormField :label="t('calendar.editor.descriptionLabel')">
        <Textarea v-model="form.description" size="sm" rows="3" :placeholder="t('calendar.editor.descriptionPlaceholder')" />
      </FormField>

      <!-- Attendees -->
      <FormField :label="t('calendar.editor.attendees')" group>
        <div class="flex flex-col gap-1.5">
          <div v-if="form.attendees.length" class="flex flex-wrap gap-1.5">
            <Badge v-for="email in form.attendees" :key="email" tone="neutral" size="sm">
              {{ email }}
              <button
                type="button"
                class="ml-0.5 cursor-pointer hover:text-destructive"
                :title="t('common.delete')"
                :aria-label="t('common.delete')"
                @click="removeAttendee(email)"
              >
                <X class="h-3 w-3" />
              </button>
            </Badge>
          </div>
          <div class="flex gap-2">
            <Input
              v-model="form.attendeeDraft"
              size="sm"
              type="email"
              :aria-label="t('calendar.editor.attendees')"
              placeholder="email@example.com"
              class="flex-1"
              @keydown.enter="enterUnlessIme($event, addAttendee)"
              @blur="addAttendee"
            />
            <Button variant="outline" size="sm" @click="addAttendee">
              <Plus class="h-3.5 w-3.5" /> {{ t('calendar.editor.addAttendee') }}
            </Button>
          </div>
        </div>
      </FormField>

      <!-- Reminders -->
      <FormField :label="t('calendar.editor.reminders')" group>
        <div class="flex flex-col gap-1.5">
          <div v-for="(r, i) in form.reminders" :key="i" class="flex items-center gap-2">
            <AppSelect
              :model-value="r.method"
              :options="REMINDER_METHODS"
              size="sm"
              :aria-label="t('calendar.editor.reminders')"
              class="w-36"
              @update:model-value="v => (r.method = v as 'popup' | 'email')"
            />
            <Input
              :model-value="String(r.minutes)"
              type="number"
              size="sm"
              :aria-label="t('calendar.editor.minutesBefore')"
              class="w-24"
              @update:model-value="v => (r.minutes = Number(v))"
            />
            <span class="text-xs text-muted-foreground">{{ t('calendar.editor.minutesBefore') }}</span>
            <Button variant="destructive-ghost" size="icon" :title="t('common.delete')" :aria-label="t('common.delete')" @click="removeReminder(i)">
              <X class="h-3.5 w-3.5" />
            </Button>
          </div>
          <div>
            <Button variant="outline" size="sm" @click="addReminder">
              <Plus class="h-3.5 w-3.5" /> {{ t('calendar.editor.addReminder') }}
            </Button>
          </div>
        </div>
      </FormField>

      <!-- Recurrence -->
      <FormField :label="t('calendar.editor.recurrence')" group :tip="isEdit ? t('calendar.editor.recurrenceEditHint') : undefined">
        <div class="flex flex-col gap-1.5">
          <AppSelect
            v-model="form.recurrencePreset"
            :options="RECURRENCE_OPTIONS"
            size="sm"
            :aria-label="t('calendar.editor.recurrence')"
            class="w-full"
          />
          <Input
            v-if="form.recurrencePreset === 'custom'"
            v-model="form.customRRule"
            size="sm"
            :aria-label="t('calendar.editor.recurrence')"
            placeholder="RRULE:FREQ=WEEKLY;BYDAY=MO,WE"
          />
        </div>
      </FormField>

      <!-- Google Meet -->
      <button
        type="button"
        role="switch"
        :aria-checked="form.addMeet"
        class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-left cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        @click="form.addMeet = !form.addMeet"
      >
        <Video class="h-4 w-4 shrink-0 text-muted-foreground" />
        <span class="min-w-0 flex-1 text-sm text-foreground">{{ t('calendar.editor.addMeet') }}</span>
        <ToggleSwitch indicator :checked="form.addMeet" />
      </button>
    </div>

    <template #footer>
      <span v-if="firstError" class="mr-auto text-xs text-destructive">{{ firstError }}</span>
      <Button variant="ghost" size="sm" :disabled="submitting" @click="emit('close')">{{ t('common.cancel') }}</Button>
      <Button variant="primary" size="sm" :disabled="!canSubmit" @click="submit">
        {{ mode === 'create' ? t('calendar.editor.create') : t('calendar.editor.save') }}
      </Button>
    </template>
  </Modal>
  <EventScopeDialog mode="save" :open="!!scopeAsk" :event="event ?? null" @confirm="answerScope" @cancel="answerScope(null)" />
</template>
