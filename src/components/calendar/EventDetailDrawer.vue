<script setup lang="ts">
// Read-only detail of the selected event. Edit / delete are owned by the view
// (editor state, confirm, toast), so the drawer only emits them.
import { computed, onBeforeUnmount, ref, toRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { intlLocale } from '@/lib/dateValue'
import {
  ExternalLink, MapPin, Clock, CalendarRange, User, Timer,
  Video, Paperclip, AlignLeft, Pencil, Trash2, AlarmClock,
} from 'lucide-vue-next'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { translateText } from '@/lib/translate'
import { Button, Badge, Drawer } from '@/components/ui'
import { useGoogleCalendarStore, type CalEvent } from '@/stores/googleCalendar'
import { parseEventTime, sameDay, addDays } from '@/lib/calendar'
import { stripHtml } from '@/lib/calendarText'
import { solarToLunar } from '@/lib/lunar'
import { useMinuteClock } from '@/composables/useMinuteClock'
import { isOngoing, minutesLeft } from '@/lib/calendarNow'
import EventRsvpRow from './EventRsvpRow.vue'
import { reminderKey } from '@/lib/calendarReminders'

const props = defineProps<{
  event: CalEvent | null
  open: boolean
  canEdit: boolean
  /** Auto-translate target language, owned by the view. */
  targetLang: string
}>()
const emit = defineEmits<{ close: []; edit: []; delete: [] }>()

const store = useGoogleCalendarStore()
const { t, locale } = useI18n()
const { openLink } = useOpenExternal()
const selected = toRef(props, 'event')

const jsLocale = computed(() => intlLocale(locale.value))

const clock = useMinuteClock()
const selectedParsed = computed(() =>
  selected.value ? parseEventTime(selected.value) : null,
)

function relativeDay(d: Date): string {
  const now = new Date()
  if (sameDay(d, now)) return t('calendar.view.reltoday')
  if (sameDay(d, addDays(now, 1))) return t('calendar.view.tomorrow')
  if (sameDay(d, addDays(now, -1))) return t('calendar.view.yesterday')
  return d.toLocaleDateString(jsLocale.value, { weekday: 'long' })
}

const dateLabel = computed(() => {
  const p = selectedParsed.value
  if (!p) return ''
  const d = (x: Date) => x.toLocaleDateString(jsLocale.value, { day: 'numeric', month: 'short', year: 'numeric' })
  if (p.allDay && p.end > p.start) return `${d(p.start)} → ${d(p.end)}`
  return `${relativeDay(p.start)}, ${d(p.start)}`
})

const timeLabel = computed(() => {
  const p = selectedParsed.value
  if (!p) return ''
  if (p.allDay) return t('calendar.view.allDay')
  const fmtT = (x: Date) => `${String(x.getHours()).padStart(2, '0')}:${String(x.getMinutes()).padStart(2, '0')}`
  const sameDate = p.start.toDateString() === p.end.toDateString()
  return sameDate ? `${fmtT(p.start)} – ${fmtT(p.end)}` : `${fmtT(p.start)} → ${p.end.toLocaleDateString(jsLocale.value, { day: 'numeric', month: 'short' })} ${fmtT(p.end)}`
})

const lunarDateLabel = computed(() => {
  const p = selectedParsed.value
  if (!p || !store.lunarEnabled) return ''
  const l = solarToLunar(p.start)
  return t('calendar.view.lunarPrefix', { day: l.day, month: l.month }) + (l.leap ? t('calendar.view.lunarLeap') : '')
})

const durationLabel = computed(() => {
  const p = selectedParsed.value
  if (!p || p.allDay) return ''
  const mins = Math.round((p.end.getTime() - p.start.getTime()) / 60000)
  if (mins <= 0) return ''
  const h = Math.floor(mins / 60)
  const m = mins % 60
  return [h ? t('calendar.view.hr', { n: h }) : '', m ? t('calendar.view.min', { n: m }) : ''].filter(Boolean).join(' ')
})

// Opened from a reminder click: "Snooze 5 min" (the OS notification itself has no
// buttons). Opening the event from the grid later shows no snooze.
const snoozable = computed(() =>
  props.open && !!selected.value && reminderKey(selected.value) === store.reminderOpenedKey,
)
watch(() => props.open, (isOpen) => { if (!isOpen) store.clearReminderOpened() })
// The view can unmount with the panel open (another screen): the next grid open must not offer it.
onBeforeUnmount(() => store.clearReminderOpened())

const mapsLink = computed(() =>
  selected.value?.location
    ? `https://www.google.com/maps/search/?api=1&query=${encodeURIComponent(selected.value.location)}`
    : null,
)

// Translated description text for the open event (auto-translate on).
const translatedDesc = ref<string | null>(null)
watch(
  [() => props.open, () => store.autoTranslate, selected],
  async () => {
    translatedDesc.value = null
    if (!props.open || !store.autoTranslate || !selected.value?.description) return
    const base = stripHtml(selected.value.description)
    if (!base) return
    try {
      translatedDesc.value = await translateText(base, props.targetLang)
    } catch {
      translatedDesc.value = null
    }
  },
)

const descSegments = computed<{ text: string; href?: string }[]>(() => {
  const raw = selected.value?.description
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

function attachmentName(a: { title: string | null; file_url: string | null }): string {
  return a.title || a.file_url || t('calendar.view.attachmentFallback')
}

function openExternal(url: string) {
  // In the Tauri webview `window.open` is a no-op; use the opener plugin so the
  // link opens in the user's real browser.
  openLink(url, 'calendar.openLink')
}

/** Email of the account that owns the currently selected event. */
function selectedEmail(): string | null {
  if (!selected.value) return null
  return store.accounts.find(a => a.id === selected.value!.account_id)?.email || null
}

/**
 * Append `authuser=<email>` so Google opens the link under the RIGHT account
 * when several are signed into the browser (Meet, Calendar, Drive all honour it).
 */
function withAuthUser(url: string): string {
  const email = selectedEmail()
  if (!email) return url
  try {
    const u = new URL(url)
    u.searchParams.set('authuser', email)
    return u.toString()
  } catch {
    return url
  }
}

/** Open a Google URL forcing the event's own account. */
function openForAccount(url: string) {
  openExternal(withAuthUser(url))
}
</script>

<template>
  <Drawer :open="open" size="sm" :aria-label="t('calendar.view.eventDetails')" @close="emit('close')">
    <template #header>
      <div class="flex items-center gap-2 flex-1 min-w-0">
        <span
          class="h-2.5 w-2.5 shrink-0 rounded-full"
          :style="{ backgroundColor: selected ? store.colorFor(selected.account_id) : undefined }"
        />
        <h3 class="text-sm font-semibold truncate">{{ t('calendar.view.eventDetails') }}</h3>
      </div>
    </template>

    <div v-if="selected && selectedParsed" class="flex flex-col">
      <!-- Hero: colored accent bar + title + status chip -->
      <div class="relative px-5 py-4 border-b border-border/60">
        <span
          class="absolute left-0 top-4 bottom-4 w-1 rounded-full"
          :style="{ backgroundColor: store.colorFor(selected.account_id) }"
        />
        <div class="pl-3">
          <h2 class="text-lg font-semibold leading-snug break-words">{{ store.translated(selected.title) || t('calendar.noTitle') }}</h2>
          <div class="mt-2 flex flex-wrap items-center gap-1.5">
            <Badge :tone="selectedParsed.allDay ? 'info' : 'primary'" size="sm">
              {{ selectedParsed.allDay ? t('calendar.view.allDay') : t('calendar.view.timed') }}
            </Badge>
            <Badge tone="neutral" size="sm">{{ relativeDay(selectedParsed.start) }}</Badge>
            <Badge v-if="isOngoing(selected, clock)" tone="info" size="sm">
              {{ t('calendar.view.ongoing') }} · {{ t('calendar.view.minutesLeft', { n: minutesLeft(selected, clock) }) }}
            </Badge>
          </div>
        </div>
      </div>

      <!-- Google Meet (prominent) -->
      <div v-if="selected.meet_link" class="px-3 pt-3">
        <Button variant="primary" size="sm" class="w-full" @click="openForAccount(selected.meet_link)">
          <!-- eslint-disable-next-line vuejs-accessibility/media-has-caption -- lucide's Video icon is an <svg>, not a media element; the rule matches its name -->
          <Video class="h-3.5 w-3.5" />
          {{ t('calendar.view.joinMeet') }}
        </Button>
      </div>

      <!-- Only where I can write: on a calendar I just read, Google's `self` guest is its owner, not me. -->
      <EventRsvpRow v-if="canEdit" :event="selected" />
      <div v-if="snoozable" class="px-3 pt-2">
        <Button variant="outline" size="sm" class="w-full" @click="store.snoozeReminder(selected)">
          <AlarmClock class="h-3.5 w-3.5" aria-hidden="true" />
          {{ t('calendarReminders.snooze') }}
        </Button>
      </div>

      <!-- Info rows -->
      <div class="flex flex-col gap-1 p-3">
        <!-- Date -->
        <div class="flex items-start gap-3 rounded-lg px-2 py-2">
          <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-muted text-muted-foreground">
            <CalendarRange class="h-4 w-4" />
          </div>
          <div class="min-w-0 flex-1">
            <div class="text-2xs text-muted-foreground">{{ t('calendar.view.date') }}</div>
            <div class="text-sm text-foreground">{{ dateLabel }}</div>
            <div v-if="lunarDateLabel" class="text-xs text-muted-foreground">{{ lunarDateLabel }}</div>
          </div>
        </div>

        <!-- Time -->
        <div class="flex items-start gap-3 rounded-lg px-2 py-2">
          <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-muted text-muted-foreground">
            <Clock class="h-4 w-4" />
          </div>
          <div class="min-w-0 flex-1">
            <div class="text-2xs text-muted-foreground">{{ t('calendar.view.time') }}</div>
            <div class="text-sm text-foreground flex items-center gap-2 flex-wrap">
              <span>{{ timeLabel }}</span>
              <span v-if="durationLabel" class="inline-flex items-center gap-1 text-xs text-muted-foreground">
                <Timer class="h-3 w-3" />{{ durationLabel }}
              </span>
            </div>
          </div>
        </div>

        <!-- Location -->
        <a
          v-if="selected.location && mapsLink"
          :href="mapsLink"
          class="flex items-start gap-3 rounded-lg px-2 py-2 cursor-pointer hover:bg-accent/50 transition-colors group"
          @click.prevent="openExternal(mapsLink)"
        >
          <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-muted text-muted-foreground group-hover:text-foreground">
            <MapPin class="h-4 w-4" />
          </div>
          <div class="min-w-0 flex-1">
            <div class="text-2xs text-muted-foreground">{{ t('calendar.view.location') }}</div>
            <div class="text-sm text-primary group-hover:underline break-words">{{ store.translated(selected.location) }}</div>
          </div>
        </a>

        <!-- Account / calendar -->
        <div class="flex items-start gap-3 rounded-lg px-2 py-2">
          <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-muted text-muted-foreground">
            <User class="h-4 w-4" />
          </div>
          <div class="min-w-0 flex-1">
            <div class="text-2xs text-muted-foreground">{{ t('calendar.view.account') }}</div>
            <div class="mt-0.5 flex flex-wrap items-center gap-1.5">
              <span class="inline-flex items-center gap-1.5 text-sm text-foreground">
                <span class="h-2 w-2 rounded-full" :style="{ backgroundColor: store.colorFor(selected.account_id) }" />
                {{ selected.account_label }}
              </span>
              <Badge tone="neutral" size="xs">{{ selected.calendar_summary }}</Badge>
            </div>
          </div>
        </div>
      </div>

      <!-- Description -->
      <div v-if="descSegments.length" class="px-5 py-4 border-t border-border/60">
        <div class="mb-2 flex items-center gap-2 text-2xs text-muted-foreground">
          <AlignLeft class="h-3.5 w-3.5" />
          {{ t('calendar.view.description') }}
        </div>
        <div class="whitespace-pre-wrap break-words text-sm leading-relaxed text-foreground/90">
          <template v-for="(seg, i) in descSegments" :key="i">
            <a
              v-if="seg.href"
              :href="seg.href"
              class="text-primary hover:underline break-all cursor-pointer"
              @click.prevent="openExternal(seg.href)"
            >{{ seg.text }}</a>
            <span v-else>{{ seg.text }}</span>
          </template>
        </div>
      </div>

      <!-- Attachments -->
      <div v-if="selected.attachments.length" class="px-5 py-4 border-t border-border/60">
        <div class="mb-2 flex items-center gap-2 text-2xs text-muted-foreground">
          <Paperclip class="h-3.5 w-3.5" />
          {{ t('calendar.view.attachments', { n: selected.attachments.length }) }}
        </div>
        <div class="flex flex-col gap-1">
          <button
            v-for="(att, i) in selected.attachments"
            :key="i"
            type="button"
            class="flex items-center gap-2.5 rounded-lg border border-border/60 px-2.5 py-2 text-left cursor-pointer hover:bg-accent/50 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            :disabled="!att.file_url"
            @click="att.file_url && openForAccount(att.file_url)"
          >
            <img
              v-if="att.icon_link"
              :src="att.icon_link"
              alt=""
              class="h-5 w-5 shrink-0 rounded-sm"
            />
            <Paperclip v-else class="h-4 w-4 shrink-0 text-muted-foreground" />
            <span class="min-w-0 flex-1 truncate text-sm text-foreground">{{ attachmentName(att) }}</span>
            <ExternalLink v-if="att.file_url" class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
          </button>
        </div>
      </div>
    </div>

    <template #footer>
      <div class="flex w-full flex-col gap-2">
        <div v-if="canEdit" class="flex gap-2">
          <Button variant="outline" size="sm" class="flex-1" @click="emit('edit')">
            <Pencil class="h-3.5 w-3.5" /> {{ t('common.edit') }}
          </Button>
          <Button variant="destructive" size="sm" class="flex-1" @click="emit('delete')">
            <Trash2 class="h-3.5 w-3.5" /> {{ t('common.delete') }}
          </Button>
        </div>
        <Button
          v-if="selected?.html_link"
          variant="primary"
          size="sm"
          class="w-full"
          @click="openForAccount(selected.html_link)"
        >
          <ExternalLink class="h-3.5 w-3.5" />
          {{ t('calendar.view.openInGoogleCalendar') }}
        </Button>
      </div>
    </template>
  </Drawer>
</template>
