<script setup lang="ts">
// The detail of the picked event: in the Calendar screen's right column (`docked`), or in
// the drawer a narrow window opens (which has its own X, so no "‹ Today" / › here). Edit
// and delete belong to the view (editor, delete dialog, toast), so the panel only emits
// them. Order as drawn: title, badges, when, calendar, Meet, answer, guests, description,
// attachments, the meeting's actions (MeetingActions), then Edit + ⋯. Pure parts: lib/calendarPanel.ts.
import { computed, nextTick, onBeforeUnmount, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useResizeObserver } from '@vueuse/core'
import {
  AlarmClock, ChevronDown, ChevronLeft, ChevronRight, Copy, ExternalLink, MapPin, MoreHorizontal,
  Paperclip, Pencil, Trash2, Video,
} from 'lucide-vue-next'
import { Badge, Button, DropdownItem, DropdownMenu } from '@/components/ui'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { useMinuteClock } from '@/composables/useMinuteClock'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { translateText } from '@/lib/translate'
import { parseEventTime } from '@/lib/calendar'
import { stripHtml, withAuthUser } from '@/lib/calendarText'
import { solarToLunar } from '@/lib/lunar'
import { isOngoing, minutesLeft } from '@/lib/calendarNow'
import { isDeclined, showsRsvp } from '@/lib/calendarRsvp'
import { reminderKey } from '@/lib/calendarReminders'
import { WEEKDAY_KEYS } from '@/lib/calendarGrid'
import { dayMonthParams } from '@/lib/calendarViews'
import {
  eventKey, eventWhen, guestParts, guestRows, guestSummary, hasGuests, hasMeet, originalTime, panelMenuItems,
} from '@/lib/calendarPanel'
import { useGoogleCalendarStore, type CalEvent } from '@/stores/googleCalendar'
import EventRsvpRow from './EventRsvpRow.vue'
import MeetingActions from './MeetingActions.vue'

const props = defineProps<{
  event: CalEvent
  canEdit: boolean
  /** Auto-translate target language, owned by the view. */
  targetLang: string
  /** In the screen's right column: "‹ Today" and › on top. */
  docked: boolean
}>()
const emit = defineEmits<{ back: []; close: []; edit: []; delete: [] }>()

const store = useGoogleCalendarStore()
const { t } = useI18n()
const { openLink } = useOpenExternal()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const clock = useMinuteClock()

const accountEmail = computed(() => store.accounts.find(a => a.id === props.event.account_id)?.email || null)

function openExternal(url: string) {
  // In the Tauri webview `window.open` is a no-op; the opener plugin opens the real browser.
  openLink(url, 'calendar.openLink')
}

/** Open a Google URL under the event's own account. */
function openForAccount(url: string) {
  openExternal(withAuthUser(url, accountEmail.value))
}

async function copyLink() {
  const url = props.event.html_link
  if (!url) return
  try {
    await navigator.clipboard.writeText(withAuthUser(url, accountEmail.value))
    toast.success(t('common.copied'))
  } catch (e) {
    toastError(e, { summary: t('calendarPanel.copyFailed') })
  }
}

// ── When ──
function dayText(d: Date): string {
  return t('calendarPanel.day', {
    dow: t(`calendar.week.${WEEKDAY_KEYS[d.getDay()]}`),
    date: t('calendarViews.dayMonth', dayMonthParams(d)),
  })
}

/** "T4, 30/12 · 13:30 – 14:30", "… · Cả ngày" or a span. */
const whenText = computed(() => {
  const w = eventWhen(props.event)
  if (w.kind === 'timed') return t('calendarPanel.when', { day: dayText(w.day), start: w.start, end: w.end })
  if (w.kind === 'allDay') return t('calendarPanel.whenAllDay', { day: dayText(w.day) })
  const side = (d: Date, time: string | null) => (time ? t('calendarPanel.dayTime', { day: dayText(d), time }) : dayText(d))
  return t('calendarPanel.span', { from: side(w.from, w.fromTime), to: side(w.to, w.toTime) })
})

const originalText = computed(() => {
  const o = originalTime(props.event)
  return o ? t('calendarPanel.originalTime', o) : ''
})

const lunarText = computed(() => {
  if (!store.lunarEnabled) return ''
  const l = solarToLunar(parseEventTime(props.event).start)
  return t('calendar.view.lunarPrefix', { day: l.day, month: l.month }) + (l.leap ? t('calendar.view.lunarLeap') : '')
})

const mapsLink = computed(() =>
  props.event.location
    ? `https://www.google.com/maps/search/?api=1&query=${encodeURIComponent(props.event.location)}`
    : null,
)

// Opened from a reminder click: "Snooze 5 min" (the OS notification itself has no buttons).
// The view clears the mark when an event is opened any other way.
const snoozable = computed(() => reminderKey(props.event) === store.reminderOpenedKey)
// Back to Today, the drawer closed, another screen: the next open from the grid must not offer it.
onBeforeUnmount(() => store.clearReminderOpened())

// ── Guests (folded by default) ──
const guestsOpen = ref(false)
const guestListId = useId()
const guestLine = computed(() =>
  guestParts(guestSummary(props.event.attendees))
    .map(p => t(`calendarPanel.guests.${p.status}`, { n: p.n }))
    .join(', '),
)

// ── Description: about four lines, "Show more" when it is longer ──
// Keyed on the event and its text, not the object: a reload hands the panel a fresh copy
// of the same event, which must not blank and re-translate the description.
const translatedDesc = ref<string | null>(null)
const descSource = () => `${eventKey(props.event)}\n${props.event.description ?? ''}`
watch(
  [() => store.autoTranslate, descSource, () => props.targetLang],
  async () => {
    translatedDesc.value = null
    const source = descSource()
    const description = props.event.description
    if (!store.autoTranslate || !description) return
    const base = stripHtml(description)
    if (!base) return
    try {
      const text = await translateText(base, props.targetLang)
      if (descSource() === source) translatedDesc.value = text
    } catch (e) {
      // The original text stays on screen.
      console.warn('[calendar] event description not translated', e)
    }
  },
  { immediate: true },
)

const descSegments = computed<{ text: string; href?: string }[]>(() => {
  const raw = props.event.description
  if (!raw) return []
  const text = translatedDesc.value ?? stripHtml(raw)
  if (!text) return []
  const parts: { text: string; href?: string }[] = []
  const re = /(https?:\/\/[^\s]+)/g
  let last = 0
  let m: RegExpExecArray | null
  while ((m = re.exec(text))) {
    if (m.index > last) parts.push({ text: text.slice(last, m.index) })
    parts.push({ text: m[1], href: m[1] })
    last = m.index + m[1].length
  }
  if (last < text.length) parts.push({ text: text.slice(last) })
  return parts
})

const descEl = ref<HTMLElement | null>(null)
const descOpen = ref(false)
const descClipped = ref(false)
function measureDesc() {
  const el = descEl.value
  descClipped.value = !!el && !descOpen.value && el.scrollHeight > el.clientHeight + 1
}
useResizeObserver(descEl, measureDesc)
watch(descSegments, () => nextTick(measureDesc), { flush: 'post' })

// Another event: folded again.
watch(() => eventKey(props.event), () => {
  guestsOpen.value = false
  descOpen.value = false
  void nextTick(measureDesc)
})

function attachmentName(a: { title: string | null; file_url: string | null }): string {
  return a.title || a.file_url || t('calendar.view.attachmentFallback')
}

const menuItems = computed(() => panelMenuItems(props.event, props.canEdit))
</script>

<template>
  <div class="flex h-full min-h-0 flex-col">
    <div v-if="docked" class="flex shrink-0 items-center justify-between gap-2 px-3 pt-2.5">
      <Button variant="ghost" size="xs" :title="t('calendarPanel.backTip')" @click="emit('back')">
        <ChevronLeft class="h-3.5 w-3.5" aria-hidden="true" />
        {{ t('calendar.view.reltoday') }}
      </Button>
      <Button
        variant="ghost"
        size="icon-sm"
        :aria-label="t('calendarPanel.close')"
        :title="t('calendarPanel.close')"
        @click="emit('close')"
      >
        <ChevronRight class="h-4 w-4" aria-hidden="true" />
      </Button>
    </div>

    <div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-3">
      <div class="flex flex-col gap-2">
        <h2 data-panel-heading tabindex="-1" class="break-words text-lg font-semibold leading-snug outline-none">
          {{ store.translated(event.title) || t('calendar.noTitle') }}
        </h2>
        <div v-if="isOngoing(event, clock) || event.recurring_event_id || isDeclined(event)" class="flex flex-wrap items-center gap-1.5">
          <Badge v-if="isOngoing(event, clock)" tone="info" size="sm">
            {{ t('calendar.view.ongoing') }} · {{ t('calendar.view.minutesLeft', { n: minutesLeft(event, clock) }) }}
          </Badge>
          <Badge v-if="event.recurring_event_id" tone="neutral" size="sm">{{ t('calendarViews.agenda.recurring') }}</Badge>
          <Badge v-if="isDeclined(event)" tone="neutral" size="sm">{{ t('calendarPanel.declined') }}</Badge>
        </div>
      </div>

      <div class="flex flex-col gap-1 text-sm">
        <p class="text-foreground">{{ whenText }}</p>
        <p v-if="originalText" class="text-xs text-muted-foreground">{{ originalText }}</p>
        <p v-if="lunarText" class="text-xs text-muted-foreground">{{ lunarText }}</p>
        <p class="flex min-w-0 items-center gap-2 text-foreground" :title="event.account_label">
          <span class="h-2.5 w-2.5 shrink-0 rounded-full" aria-hidden="true" :style="{ backgroundColor: store.colorFor(event.account_id) }" />
          <span class="truncate">{{ event.calendar_summary }}</span>
        </p>
        <a
          v-if="mapsLink"
          :href="mapsLink"
          class="flex min-w-0 items-start gap-2 rounded-sm text-primary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          @click.prevent="openExternal(mapsLink)"
        >
          <MapPin class="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span class="break-words">{{ store.translated(event.location ?? '') }}</span>
        </a>
      </div>

      <Button
        v-if="hasMeet(event)"
        variant="primary"
        size="sm"
        class="w-full"
        @click="openForAccount(event.meet_link!)"
      >
        <!-- eslint-disable-next-line vuejs-accessibility/media-has-caption -- lucide's Video icon is an <svg>, not a media element; the rule matches its name -->
        <Video class="h-3.5 w-3.5" aria-hidden="true" />
        {{ t('calendar.view.joinMeet') }}
      </Button>
      <Button v-if="snoozable" variant="outline" size="sm" class="w-full" @click="store.snoozeReminder(event)">
        <AlarmClock class="h-3.5 w-3.5" aria-hidden="true" />
        {{ t('calendarReminders.snooze') }}
      </Button>

      <!-- Only where I can write: on a calendar I just read, Google's `self` guest is its owner, not me. -->
      <div v-if="canEdit && showsRsvp(event)" class="-mx-3 -mt-3">
        <EventRsvpRow :event="event" />
      </div>

      <div v-if="hasGuests(event.attendees)" class="flex flex-col gap-1">
        <button
          type="button"
          class="flex w-full min-w-0 cursor-pointer items-center gap-1 rounded-md py-1 text-left text-sm hover:bg-accent/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :aria-expanded="guestsOpen"
          :aria-controls="guestsOpen ? guestListId : undefined"
          @click="guestsOpen = !guestsOpen"
        >
          <span class="min-w-0 flex-1 truncate">
            <span class="text-foreground">{{ t('calendarPanel.guests.title', { n: guestSummary(event.attendees).total }) }}</span>
            <span class="text-muted-foreground"> · {{ guestLine }}</span>
          </span>
          <ChevronDown class="h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform" :class="guestsOpen && 'rotate-180'" aria-hidden="true" />
        </button>
        <ul v-if="guestsOpen" :id="guestListId" class="flex flex-col gap-1 pl-1">
          <li v-for="g in guestRows(event.attendees)" :key="g.email" class="flex min-w-0 items-baseline gap-2 text-sm">
            <span class="min-w-0 truncate text-foreground" :title="g.email">
              {{ g.isSelf ? t('calendarPanel.guests.you') : g.name }}<template v-if="g.organizer"> {{ t('calendarPanel.guests.organizer') }}</template>
            </span>
            <span class="shrink-0 text-xs text-muted-foreground">{{ t(`calendarPanel.status.${g.status}`) }}</span>
          </li>
        </ul>
      </div>

      <div v-if="descSegments.length" class="flex flex-col items-start gap-1">
        <div
          ref="descEl"
          class="whitespace-pre-wrap break-words text-sm leading-relaxed text-foreground/90"
          :class="!descOpen && 'line-clamp-4'"
        >
          <template v-for="(seg, i) in descSegments" :key="i">
            <a
              v-if="seg.href"
              :href="seg.href"
              class="cursor-pointer break-all text-primary hover:underline"
              @click.prevent="openExternal(seg.href)"
            >{{ seg.text }}</a>
            <span v-else>{{ seg.text }}</span>
          </template>
        </div>
        <button
          v-if="descClipped || descOpen"
          type="button"
          class="cursor-pointer rounded-sm text-xs text-primary underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :aria-expanded="descOpen"
          @click="descOpen = !descOpen"
        >
          {{ descOpen ? t('calendarPanel.less') : t('calendarPanel.more') }}
        </button>
      </div>

      <div v-if="event.attachments.length" class="flex flex-col gap-1">
        <div class="flex items-center gap-2 text-2xs text-muted-foreground">
          <Paperclip class="h-3.5 w-3.5" aria-hidden="true" />
          {{ t('calendar.view.attachments', { n: event.attachments.length }) }}
        </div>
        <button
          v-for="(att, i) in event.attachments"
          :key="i"
          type="button"
          class="flex cursor-pointer items-center gap-2.5 rounded-lg border border-border/60 px-2.5 py-2 text-left transition-colors hover:bg-accent/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :disabled="!att.file_url"
          @click="att.file_url && openForAccount(att.file_url)"
        >
          <img v-if="att.icon_link" :src="att.icon_link" alt="" class="h-5 w-5 shrink-0 rounded-sm" />
          <Paperclip v-else class="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          <span class="min-w-0 flex-1 truncate text-sm text-foreground">{{ attachmentName(att) }}</span>
          <ExternalLink v-if="att.file_url" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
        </button>
      </div>

      <MeetingActions :event="event" :when-text="whenText" />
    </div>

    <div v-if="canEdit || menuItems.length" class="flex shrink-0 items-center gap-2 border-t border-border px-4 py-3">
      <Button v-if="canEdit" variant="outline" size="sm" class="flex-1" @click="emit('edit')">
        <Pencil class="h-3.5 w-3.5" aria-hidden="true" /> {{ t('common.edit') }}
      </Button>
      <DropdownMenu v-if="menuItems.length" align="right" prefer="above" :class="!canEdit && 'ml-auto'">
        <template #trigger="{ open }">
          <Button
            variant="outline"
            size="icon"
            aria-haspopup="menu"
            :aria-expanded="open"
            :aria-label="t('calendarPanel.moreActions')"
            :title="t('calendarPanel.moreActions')"
          >
            <MoreHorizontal class="h-4 w-4" aria-hidden="true" />
          </Button>
        </template>
        <DropdownItem v-if="menuItems.includes('delete')" variant="destructive" @click="emit('delete')">
          <Trash2 class="h-3.5 w-3.5" aria-hidden="true" /> {{ t('calendarPanel.delete') }}
        </DropdownItem>
        <DropdownItem v-if="menuItems.includes('openInGoogle')" @click="openForAccount(event.html_link!)">
          <ExternalLink class="h-3.5 w-3.5" aria-hidden="true" /> {{ t('calendar.view.openInGoogleCalendar') }}
        </DropdownItem>
        <DropdownItem v-if="menuItems.includes('copyLink')" @click="copyLink">
          <Copy class="h-3.5 w-3.5" aria-hidden="true" /> {{ t('calendarPanel.copyLink') }}
        </DropdownItem>
      </DropdownMenu>
    </div>
  </div>
</template>
