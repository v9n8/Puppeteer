<script setup lang="ts">
// Create / edit a Google Calendar event. Title, time, zone line and calendar
// always show; every other field shows only once it has a value, and the
// fields without one sit as chips in the "Add:" row. Moving the start keeps
// the length. Closing with changes asks first. An edit sends only what
// changed (lib/calendarEditor.ts): guests and reminders whole when changed,
// since a PATCH replaces the list. Saving an occurrence of a recurring event
// asks "this event / all events" first; the footer box decides whether guests
// get an email (on by default for changes that matter to them).
import { computed, nextTick, reactive, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlignLeft, Bell, Clock, MapPin, Plus, Repeat, Users, Video as VideoIcon, X } from 'lucide-vue-next'
import { Modal, Button, Input, Textarea, AppSelect, Checkbox, TimePicker } from '@/components/ui'
import DatePicker from '@/components/ui/DatePicker.vue'
import {
  useGoogleCalendarStore,
  type CalEvent,
  type CalAttendee,
  type CalReminders,
  type WriteScope,
} from '@/stores/googleCalendar'
import { useToast } from '@/composables/useToast'
import { useConfirm } from '@/composables/useConfirm'
import { useLastCalendar } from '@/composables/useLastCalendar'
import { backendErrorText } from '@/lib/backendError'
import { parseEventTime, fmtLocal } from '@/lib/calendar'
import { attendeeEmails, reminderRows } from '@/lib/calendarEdit'
import { quickCreateDefaultCalendar, quickCreateRange, splitCalendarKey } from '@/lib/calendarQuickCreate'
import {
  defaultSendUpdates,
  guestEmails,
  notGuestEmails,
  selfEmails,
  seriesDateChanged,
  seriesPayload,
  type ScopeChoice,
  type WriteSnapshot,
} from '@/lib/calendarRecurrence'
import { noRecurrence, recurrenceProblem, type RecurrenceChoice } from '@/lib/calendarRRule'
import {
  addChips,
  addGuest,
  badNewGuest,
  buildEventPayload,
  cloneSnapshot,
  descriptionPrefill,
  eventTimes,
  fieldHasValue,
  isDirty,
  isNewGuest,
  keepDuration,
  nextDay,
  saveSendUpdates,
  withAllDay,
  withEndTime,
  writeSnapshot,
  type EditorField,
  type EditorSnapshot,
  type TimeFields,
} from '@/lib/calendarEditor'
import { localTimeZone, originalZoneNote, zonedInstant } from '@/lib/calendarTimeZone'
import EventScopeDialog from './EventScopeDialog.vue'
import RecurrencePicker from './RecurrencePicker.vue'
import TimeZoneSelect from './TimeZoneSelect.vue'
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
const { lastCalendar, rememberCalendar } = useLastCalendar()
const { toast } = useToast()
const { confirm } = useConfirm()
const { t, locale } = useI18n()
const allDayId = useId()
const sendId = useId()

const ICON = 'mt-2 h-4 w-4 shrink-0 text-muted-foreground'
const CHIP = 'h-7 cursor-pointer rounded-full border border-dashed border-input px-2.5 text-xs text-foreground hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'

function hhmm(d: Date): string {
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

function rangeFields(r: { start: Date; end: Date }): TimeFields {
  return { allDay: false, startDate: fmtLocal(r.start), startTime: hhmm(r.start), endDate: fmtLocal(r.end), endTime: hhmm(r.end) }
}

function emptyForm(): EditorSnapshot {
  const now = new Date()
  now.setMinutes(0, 0, 0)
  return {
    title: '',
    calendar: '',
    ...rangeFields(quickCreateRange(now)),
    timeZone: localTimeZone(),
    recurrence: noRecurrence(),
    guests: [],
    guestDraft: '',
    meet: false,
    location: '',
    description: '',
    reminders: [],
  }
}

const form = reactive<EditorSnapshot>(emptyForm())
const submitting = ref(false)
// The form as it opened: closing asks only when it changed, and an edit sends only what changed.
let baseline: EditorSnapshot = cloneSnapshot(form)
// Guests and reminders as Google had them when the editor opened; the payload diffs against this.
let initial: { attendees: CalAttendee[]; reminders: CalReminders | null } = { attendees: [], reminders: null }
// The event as the form first showed it (edit only); decides whether guests are emailed.
let before: WriteSnapshot | null = null
// Rows opened from a chip that have no value yet.
const opened = reactive(new Set<EditorField>())
const hadHtml = ref(false)
const guestInput = ref(false)
const sendTouched = ref(false)
const sendChoice = ref(false)
// Typed guest text Save could not add: shown as the form's error until edited.
const draftError = ref(false)
// The end date was moved to the next day by an end time before the start, not picked.
let endRolled = false

const titleEl = ref<{ $el?: HTMLElement } | null>(null)
const guestEl = ref<{ $el?: HTMLElement } | null>(null)
const locationEl = ref<{ $el?: HTMLElement } | null>(null)
const descriptionEl = ref<{ $el?: HTMLElement } | null>(null)

const isEdit = computed(() => props.mode === 'edit')
const editing = computed(() => (isEdit.value ? props.event ?? null : null))
// An occurrence of a recurring event: Google refuses a repeat rule on it.
const instance = computed(() => !!editing.value?.recurring_event_id)

// ── Calendar (writable ones, grouped by account) ──────────────────────────
const calendarOptions = computed(() =>
  store.accounts.flatMap(a => {
    const cals = store.writableCalendars.filter(c => c.account_id === a.id)
    if (!cals.length) return []
    return [
      { value: `account:${a.id}`, label: a.email, header: true },
      ...cals.map(c => ({ value: `${c.account_id}|${c.calendar_id}`, label: c.summary || c.calendar_id })),
    ]
  }),
)
const accountId = computed(() => splitCalendarKey(form.calendar)?.accountId ?? editing.value?.account_id ?? '')
const calendarLabel = computed(() => {
  const key = splitCalendarKey(form.calendar)
  const cal = store.calendars.find(c => c.account_id === key?.accountId && c.calendar_id === key?.calendarId)
  const email = store.accounts.find(a => a.id === key?.accountId)?.email
  const name = cal?.summary || editing.value?.calendar_summary || key?.calendarId
  return name ? [name, email].filter(Boolean).join(' · ') : undefined
})

// ── Reset / prefill whenever the modal opens ──────────────────────────────
function reset() {
  Object.assign(form, emptyForm())
  initial = { attendees: [], reminders: null }
  before = null
  opened.clear()
  hadHtml.value = false
  guestInput.value = false
  sendTouched.value = false
  draftError.value = false
  endRolled = false

  const ev = editing.value
  if (ev) {
    const p = parseEventTime(ev)
    form.title = ev.title
    form.calendar = `${ev.account_id}|${ev.calendar_id}`
    form.allDay = p.allDay
    form.startDate = fmtLocal(p.start)
    form.endDate = fmtLocal(p.end)
    if (!p.allDay) {
      form.startTime = hhmm(p.start)
      form.endTime = hhmm(p.end)
    }
    form.location = ev.location ?? ''
    const description = descriptionPrefill(ev.description ?? '')
    form.description = description.text
    hadHtml.value = description.hadHtml
    initial = { attendees: ev.attendees, reminders: ev.reminders }
    form.guests = attendeeEmails(ev.attendees)
    form.reminders = reminderRows(ev.reminders)
    form.meet = !!ev.meet_link
    baseline = cloneSnapshot(form)
    before = { ...eventTimes(form), location: form.location, ...people(), meet: form.meet }
    return
  }

  if (props.defaultStart) Object.assign(form, rangeFields(quickCreateRange(props.defaultStart)))
  // From quick create: the calendar it showed; else the last one used, else the default.
  const writable = store.writableCalendars
  const quick = props.defaultCalendar ?? ''
  form.calendar = writable.some(c => `${c.account_id}|${c.calendar_id}` === quick)
    ? quick
    : quickCreateDefaultCalendar(writable, lastCalendar(), store.accounts)
  // Taken before the quick-create title: closing asks before that typed title is lost.
  baseline = cloneSnapshot(form)
  if (props.defaultTitle) form.title = props.defaultTitle
}

watch(
  () => props.open,
  (open) => {
    if (!open) return
    reset()
    void nextTick(() => titleEl.value?.$el?.focus())
  },
)

// ── Times: the start drags the end, keeping the length ────────────────────
const times = (): TimeFields => ({
  allDay: form.allDay,
  startDate: form.startDate,
  startTime: form.startTime,
  endDate: form.endDate,
  endTime: form.endTime,
})
function moveStart(next: Pick<TimeFields, 'startDate' | 'startTime'>) {
  Object.assign(form, keepDuration(times(), next))
  endRolled = false
}
const startDate = computed({ get: () => form.startDate, set: v => moveStart({ startDate: v, startTime: form.startTime }) })
const startTime = computed({ get: () => form.startTime, set: v => moveStart({ startDate: form.startDate, startTime: v }) })
const endDate = computed({
  get: () => form.endDate,
  set: (v) => {
    form.endDate = v
    endRolled = false
  },
})
const endTime = computed({
  get: () => form.endTime,
  set: (v) => {
    const sameDay = form.endDate === form.startDate
    Object.assign(form, withEndTime(times(), v, endRolled))
    endRolled = form.endDate === nextDay(form.startDate) && (endRolled || sameDay)
  },
})
const allDay = computed({ get: () => form.allDay, set: v => Object.assign(form, withAllDay(times(), v)) })
// One date for a same-day timed event, as drawn; a second one once it spans days or is all-day.
const showEndDate = computed(() => form.allDay || form.endDate !== form.startDate)

const startInstant = computed(() => zonedInstant(form.startDate, form.startTime, form.timeZone))
const originalNote = computed(() => {
  const ev = editing.value
  if (!ev || form.allDay) return null
  const p = parseEventTime(ev)
  return originalZoneNote(ev.time_zone, form.timeZone, p.start, p.end)
})

// ── Optional rows and the "Add:" chips ────────────────────────────────────
const rowShown = (f: EditorField) => opened.has(f) || fieldHasValue(form, f)
const chips = computed(() => addChips(form, opened, instance.value))

async function openField(f: EditorField) {
  opened.add(f)
  if (f === 'meet') form.meet = true
  if (f === 'recurrence') form.recurrence = { ...noRecurrence(), preset: 'weekly' }
  if (f === 'reminders') addReminder()
  if (f === 'guests') guestInput.value = true
  await nextTick()
  const field: Partial<Record<EditorField, typeof titleEl>> = { guests: guestEl, location: locationEl, description: descriptionEl }
  field[f]?.value?.$el?.focus()
}

function clearField(f: EditorField) {
  opened.delete(f)
  if (f === 'meet') form.meet = false
  if (f === 'recurrence') form.recurrence = noRecurrence()
  if (f === 'location') form.location = ''
  if (f === 'description') form.description = ''
  if (f === 'reminders') form.reminders = []
}

function setRecurrence(c: RecurrenceChoice) {
  form.recurrence = c
  // "Does not repeat" is the same as the ✕.
  if (c.preset === 'none') opened.delete('recurrence')
}

// ── Guests (email chips) ──────────────────────────────────────────────────
const isNew = (email: string) => isEdit.value && isNewGuest(initial.attendees, email)

function addAttendee() {
  const next = addGuest(form.guests, form.guestDraft)
  if (next === 'invalid') {
    toast.error(t('calendar.editor.invalidEmail'))
    return
  }
  form.guests = next
  form.guestDraft = ''
}

async function openGuestInput() {
  guestInput.value = true
  await nextTick()
  guestEl.value?.$el?.focus()
}

watch(() => form.guestDraft, () => { draftError.value = false })

function onGuestBlur() {
  addAttendee()
  if (form.guestDraft) return
  guestInput.value = false
  if (!form.guests.length) opened.delete('guests')
}

function removeGuest(email: string) {
  form.guests = form.guests.filter(e => e !== email)
  if (!form.guests.length && !guestInput.value) opened.delete('guests')
}

// ── Google reminders ──────────────────────────────────────────────────────
const REMINDER_METHODS = computed(() => [
  { value: 'popup', label: t('calendar.editor.reminderPopup') },
  { value: 'email', label: t('calendar.editor.reminderEmail') },
])

function addReminder() {
  form.reminders.push({ method: 'popup', minutes: 10 })
}

function removeReminder(i: number) {
  form.reminders.splice(i, 1)
  if (!form.reminders.length) opened.delete('reminders')
}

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
  if (!splitCalendarKey(form.calendar)) errs.push(t('calendar.editor.errChooseCalendar'))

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
    // Wall clocks in the picked zone, compared as text (same format).
    const start = `${form.startDate}T${form.startTime}`
    const end = `${form.endDate}T${form.endTime}`
    if (end <= start) {
      errs.push(t('calendar.editor.errEndBeforeStartTime'))
    }
  }

  // Guests Google already had are not re-checked: an odd address there must not block a save.
  const badGuest = draftError.value ? form.guestDraft.trim() : badNewGuest(initial.attendees, form.guests)
  if (badGuest) errs.push(t('calendar.editor.errInvalidEmail', { email: badGuest }))

  const rec = instance.value ? null : recurrenceProblem(form.recurrence, form.startDate)
  if (rec === 'raw') errs.push(t('calendar.editor.errRRule'))
  else if (rec === 'count') errs.push(t('calendarEditor.rec.errCount'))
  else if (rec === 'until') errs.push(t('calendarEditor.rec.errUntil'))

  return errs
})

const firstError = computed(() => validationErrors.value[0] ?? '')
const canSubmit = computed(() => validationErrors.value.length === 0 && !submitting.value)

// ── Payload and who gets an email ─────────────────────────────────────────
function payloadFor(meetRequestId: string) {
  return buildEventPayload({ mode: props.mode, baseline, form, initial, instance: instance.value, meetRequestId })
}

/** Who can be mailed (people other than me) and the whole list other than me (rooms included). */
function people(): Pick<WriteSnapshot, 'guests' | 'attendees'> {
  const ev = editing.value
  const email = store.accounts.find(a => a.id === accountId.value)?.email ?? null
  return {
    guests: guestEmails(form.guests, notGuestEmails(ev, email)),
    attendees: guestEmails(form.guests, selfEmails(ev, email)),
  }
}

const guestCount = computed(() => people().guests.length)
// The box follows the default until the user clicks it; then their choice stays.
const autoSend = computed(() => defaultSendUpdates(before, writeSnapshot(payloadFor(''), people(), form.meet)) === 'all')
const sendEmail = computed({
  get: () => (sendTouched.value ? sendChoice.value : autoSend.value),
  set: (v) => {
    sendTouched.value = true
    sendChoice.value = v
  },
})

// ── Close: ask before losing changes ──────────────────────────────────────
async function requestClose() {
  if (submitting.value) return
  if (!isDirty(baseline, form)) {
    emit('close')
    return
  }
  const discard = await confirm({
    message: t('calendarEditor.discard'),
    confirmLabel: t('calendarEditor.discardConfirm'),
    cancelLabel: t('calendarEditor.discardKeep'),
    focusCancel: true,
  })
  if (discard) emit('close')
}

// ── Scope question (an occurrence of a recurring event) ───────────────────
const scopeAsk = ref<((choice: ScopeChoice | null) => void) | null>(null)
// A new day cannot go to "all events" (the series keeps its days). Set in submit(), not a
// computed: `before` is a plain variable, so a computed would never see it change.
const scopeDateChanged = ref(false)

function askScope(): Promise<ScopeChoice | null> {
  return new Promise(resolve => { scopeAsk.value = resolve })
}

function answerScope(choice: ScopeChoice | null) {
  scopeAsk.value?.(choice)
  scopeAsk.value = null
}

// ── Submit ────────────────────────────────────────────────────────────────
async function submit() {
  const cal = splitCalendarKey(form.calendar)
  if (!canSubmit.value || scopeAsk.value || !cal) return
  // Text still in the guest field is a guest too: added, or the editor stays open on it.
  if (form.guestDraft.trim()) {
    const next = addGuest(form.guests, form.guestDraft)
    if (next === 'invalid') {
      draftError.value = true
      return
    }
    form.guests = next
    form.guestDraft = ''
  }
  let scope: WriteScope = 'instance'
  if (instance.value) {
    scopeDateChanged.value = !!before && seriesDateChanged(before, payloadFor(''))
    const choice = await askScope()
    // Cancel: nothing is written and the form keeps what was typed.
    if (!choice) return
    scope = choice.scope
  }
  submitting.value = true
  try {
    let payload = payloadFor(crypto.randomUUID())
    if (scope === 'series' && before) payload = seriesPayload(before, payload, props.event!.time_zone)
    // An untouched box is judged again on what is sent (after seriesPayload).
    const sendUpdates = saveSendUpdates(sendTouched.value ? sendChoice.value : null, before, payload, people(), form.meet)
    const ev =
      props.mode === 'create'
        ? await store.createEvent(cal.accountId, cal.calendarId, payload, { sendUpdates })
        : await store.updateEvent(
            props.event!.account_id,
            props.event!.calendar_id,
            props.event!.id,
            payload,
            { sendUpdates, scope },
          )
    toast.success(props.mode === 'create' ? t('calendar.editor.createSuccess') : t('calendar.editor.updateSuccess'))
    // The next "+ Create" opens on this calendar, in every window.
    if (props.mode === 'create') void rememberCalendar(form.calendar)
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
</script>

<template>
  <Modal :open="open" :title="modalTitle" size="md" scroll-body :dismiss-on-overlay="false" @close="requestClose">
    <div class="flex flex-col gap-3 p-4">
      <Input
        ref="titleEl"
        v-model="form.title"
        size="md"
        :aria-label="t('calendarEditor.title')"
        :placeholder="t('calendarEditor.titlePlaceholder')"
      />

      <div class="flex flex-wrap items-start gap-2">
        <Clock :class="ICON" aria-hidden="true" />
        <DatePicker v-model="startDate" :aria-label="t('calendar.editor.start')" class="w-36" @invalid-change="badDate.start = $event" />
        <TimePicker v-if="!form.allDay" v-model="startTime" :clearable="false" :aria-label="t('calendar.editor.startTime')" class="shrink-0" @invalid-change="badTime.start = $event" />
        <span class="mt-1.5 text-muted-foreground" aria-hidden="true">–</span>
        <DatePicker v-if="showEndDate" v-model="endDate" :min="form.startDate" :aria-label="t('calendar.editor.end')" class="w-36" @invalid-change="onEndDateInvalid" />
        <TimePicker v-if="!form.allDay" v-model="endTime" :clearable="false" :aria-label="t('calendar.editor.endTime')" class="shrink-0" @invalid-change="badTime.end = $event" />
        <label :for="allDayId" class="ml-auto mt-2 flex cursor-pointer items-center gap-1.5">
          <Checkbox :id="allDayId" v-model="allDay" :label="t('calendar.editor.allDay')" />
          <span class="text-sm" aria-hidden="true">{{ t('calendar.editor.allDay') }}</span>
        </label>
      </div>
      <TimeZoneSelect v-if="!form.allDay" v-model="form.timeZone" :at="startInstant" :original="originalNote" class="-mt-1.5" />

      <div class="flex items-center gap-2">
        <span class="flex w-4 shrink-0 justify-center" aria-hidden="true">
          <span class="h-2.5 w-2.5 rounded-full" :style="{ backgroundColor: store.colorFor(accountId) }" />
        </span>
        <AppSelect
          v-model="form.calendar"
          :options="calendarOptions"
          size="sm"
          :trigger-label="calendarLabel"
          :aria-label="t('calendarEditor.calendar')"
          :placeholder="t('calendar.editor.calendarPlaceholder')"
          :disabled="isEdit"
          class="min-w-0 flex-1"
        />
      </div>

      <div v-if="!instance && rowShown('recurrence')" class="flex items-start gap-2">
        <Repeat :class="ICON" aria-hidden="true" />
        <RecurrencePicker :model-value="form.recurrence" :start-date="form.startDate" :time-zone="form.timeZone" @update:model-value="setRecurrence" />
        <Button variant="ghost" size="icon" :aria-label="t('calendarEditor.remove.recurrence')" :title="t('calendarEditor.remove.recurrence')" @click="clearField('recurrence')">
          <X class="h-3.5 w-3.5" />
        </Button>
      </div>

      <div v-if="rowShown('guests')" class="flex items-start gap-2">
        <Users :class="ICON" aria-hidden="true" />
        <div class="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
          <span
            v-for="email in form.guests"
            :key="email"
            class="inline-flex max-w-full items-center gap-1 rounded-full py-1 pl-2.5 pr-1.5 text-xs text-foreground"
            :class="isNew(email) ? 'bg-primary/15' : 'bg-muted'"
          >
            <span class="min-w-0 truncate">{{ email }}<template v-if="isNew(email)"> · {{ t('calendarEditor.newGuest') }}</template></span>
            <button
              type="button"
              class="cursor-pointer rounded-full text-muted-foreground hover:text-destructive focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
              :aria-label="t('calendarEditor.removeGuest', { email })"
              :title="t('calendarEditor.removeGuest', { email })"
              @click="removeGuest(email)"
            >
              <X class="h-3 w-3" />
            </button>
          </span>
          <Input
            v-if="guestInput"
            ref="guestEl"
            v-model="form.guestDraft"
            size="sm"
            type="email"
            :aria-label="t('calendarEditor.guestEmail')"
            placeholder="email@example.com"
            class="w-52"
            @keydown.enter="enterUnlessIme($event, addAttendee)"
            @blur="onGuestBlur"
          />
          <button v-else type="button" :class="CHIP" @click="openGuestInput">{{ t('calendarEditor.addEmail') }}</button>
        </div>
      </div>

      <div v-if="rowShown('meet')" class="flex items-center gap-2">
        <VideoIcon class="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
        <span class="text-sm text-foreground">{{ t('calendarEditor.hasMeet') }}</span>
        <!-- An existing Meet stays: removing it is a different request to Google. -->
        <Button v-if="!editing?.meet_link" variant="ghost" size="icon" :aria-label="t('calendarEditor.remove.meet')" :title="t('calendarEditor.remove.meet')" @click="clearField('meet')">
          <X class="h-3.5 w-3.5" />
        </Button>
      </div>

      <div v-if="rowShown('location')" class="flex items-start gap-2">
        <MapPin :class="ICON" aria-hidden="true" />
        <Input ref="locationEl" v-model="form.location" size="sm" :aria-label="t('calendarEditor.location')" :placeholder="t('calendarEditor.location')" class="min-w-0 flex-1" />
        <Button variant="ghost" size="icon" :aria-label="t('calendarEditor.remove.location')" :title="t('calendarEditor.remove.location')" @click="clearField('location')">
          <X class="h-3.5 w-3.5" />
        </Button>
      </div>

      <div v-if="rowShown('description')" class="flex items-start gap-2">
        <AlignLeft :class="ICON" aria-hidden="true" />
        <div class="flex min-w-0 flex-1 flex-col gap-1">
          <Textarea ref="descriptionEl" v-model="form.description" size="sm" rows="3" :aria-label="t('calendarEditor.description')" :placeholder="t('calendarEditor.description')" />
          <p v-if="hadHtml" class="text-xs text-muted-foreground">{{ t('calendarEditor.htmlWarning') }}</p>
        </div>
        <Button variant="ghost" size="icon" :aria-label="t('calendarEditor.remove.description')" :title="t('calendarEditor.remove.description')" @click="clearField('description')">
          <X class="h-3.5 w-3.5" />
        </Button>
      </div>

      <div v-if="rowShown('reminders')" class="flex items-start gap-2">
        <Bell :class="ICON" aria-hidden="true" />
        <div class="flex min-w-0 flex-1 flex-col gap-1.5">
          <span class="mt-2 text-xs text-muted-foreground">{{ t('calendarEditor.googleReminders') }}</span>
          <div v-for="(r, i) in form.reminders" :key="i" class="flex items-center gap-2">
            <AppSelect
              :model-value="r.method"
              :options="REMINDER_METHODS"
              size="sm"
              :aria-label="t('calendarEditor.googleReminders')"
              class="w-32"
              @update:model-value="v => (r.method = v as 'popup' | 'email')"
            />
            <Input
              :model-value="String(r.minutes)"
              type="number"
              size="sm"
              :aria-label="t('calendar.editor.minutesBefore')"
              class="w-20"
              @update:model-value="v => (r.minutes = Number(v))"
            />
            <span class="text-xs text-muted-foreground">{{ t('calendar.editor.minutesBefore') }}</span>
            <Button variant="ghost" size="icon" :aria-label="t('calendarEditor.remove.reminders')" :title="t('calendarEditor.remove.reminders')" @click="removeReminder(i)">
              <X class="h-3.5 w-3.5" />
            </Button>
          </div>
          <div>
            <Button variant="ghost" size="xs" @click="addReminder">
              <Plus class="h-3.5 w-3.5" /> {{ t('calendarEditor.addReminder') }}
            </Button>
          </div>
        </div>
      </div>

      <div v-if="chips.length" class="flex flex-wrap items-center gap-1.5 pt-1">
        <span class="mr-0.5 text-xs text-muted-foreground">{{ t('calendarEditor.addLabel') }}</span>
        <button v-for="f in chips" :key="f" type="button" :class="CHIP" @click="openField(f)">{{ t(`calendarEditor.chips.${f}`) }}</button>
      </div>
    </div>

    <template #footer>
      <div class="flex w-full flex-col gap-2">
        <p v-if="firstError" class="text-xs text-destructive">{{ firstError }}</p>
        <div class="flex items-center gap-2">
          <label v-if="guestCount > 0" :for="sendId" class="flex cursor-pointer items-center gap-1.5">
            <Checkbox :id="sendId" v-model="sendEmail" :label="t('calendarEditor.sendEmail')" />
            <span class="text-sm" aria-hidden="true">{{ t('calendarEditor.sendEmail') }}</span>
          </label>
          <Button variant="ghost" size="sm" class="ml-auto" :disabled="submitting" @click="requestClose">{{ t('common.cancel') }}</Button>
          <Button variant="primary" size="sm" :disabled="!canSubmit" @click="submit">
            {{ mode === 'create' ? t('calendar.editor.create') : t('calendar.editor.save') }}
          </Button>
        </div>
      </div>
    </template>
  </Modal>
  <EventScopeDialog mode="save" :open="!!scopeAsk" :event="event ?? null" :date-changed="scopeDateChanged" @confirm="answerScope" @cancel="answerScope(null)" />
</template>
