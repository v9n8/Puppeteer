import { defineStore } from 'pinia'
import { invoke } from '@/lib/tauri'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { translateText } from '@/lib/translate'
import { reauthScopeSet } from '@/lib/calendarOnboarding'
import { ref, computed, watch } from 'vue'
import { useMediaQuery } from '@vueuse/core'
import { emit, listen } from '@tauri-apps/api/event'
import { colorForIndex } from '@/lib/calendar'
import { useWeekStart } from '@/composables/useWeekStart'
import { viewStorage } from '@/composables/useNoteListView'
import { mergeAccountEvents } from '@/lib/calendarNow'
import { featureDisabledIds } from '@/lib/featureErrors'
import { keepStaleOnNetworkError } from '@/lib/calendarSync'
import { useAppSettingsStore } from '@/stores/appSettings'
import {
  SHOWN_CALENDARS_SETTING, calendarsForBackend, eventsOfShownCalendars, googleChoiceChanged, parseShownCalendars,
  shownCount,
} from '@/lib/calendarPicker'
import { HIDE_DECLINED_SETTING, parseHideDeclined, withoutDeclined, type RsvpResponse } from '@/lib/calendarRsvp'
import {
  LEGACY_ENABLED_KEY, LEGACY_LEAD_KEY, legacyReminderWrites, readReminderSettings, reminderKey,
  type ReminderSettingsRaw,
} from '@/lib/calendarReminders'
import {
  CALENDAR_NARROW_QUERY, loadViewMode, periodBounds, saveViewMode, stepAnchor, type DisplayMode, type ViewMode,
} from '@/lib/calendarViews'

/**
 * State for the unified Google Calendar screen. Events for ALL connected
 * accounts are fetched once per visible range (via the `list_google_calendar_events`
 * Tauri command), only from the calendars the user shows: the app setting
 * `calendar.shown_calendars` (lib/calendarPicker.ts), shared by every window, so
 * a change reloads the range here and in the other window.
 *
 * Events are read and written (create / update / delete / RSVP). An account whose
 * grant lacks a needed scope surfaces in `errors`, and one that can read but not
 * write in `accountsMissingWrite`, so the view can prompt a reconnect.
 */

/**
 * Cross-window sync. The Calendar screen lives in its own window
 * (lib/calendarWindow) with its own Pinia, while reminders are scheduled by the
 * main window (CalendarReminder) — so event writes and snoozes are broadcast for
 * the other window to pick up. Reminder settings are app settings, which every
 * window re-reads on `settings:changed`.
 */
/** Emitted after an event is created / updated / deleted. */
export const CALENDAR_EVENTS_CHANGED = 'calendar:events-changed'
/** "Snooze 5 min" pressed in an event panel; payload: the `CalEvent`. */
export const CALENDAR_REMINDER_SNOOZE = 'calendar:reminder-snooze'

export interface GoogleAccount {
  id: string
  label: string
  email: string
  scope: string
  is_default: boolean
  created_at: string
  /** Computed by backend from `scope`: true when calendar write access granted. */
  calendar_writable: boolean
}

/** One calendar of a connected account (from `list_google_calendars`). */
export interface CalendarMeta {
  account_id: string
  account_label: string
  calendar_id: string
  summary: string
  bg_color: string | null
  primary: boolean
  /** Google's own "shown in Google Calendar" flag: shown while the user has not chosen for this account. */
  selected: boolean
  /** Google accessRole: "owner" | "writer" | "reader" | "freeBusyReader" | null. */
  access_role: string | null
}

// ── Write payload DTOs — mirror the Rust `EventPayload` (serde camelCase). ──
export interface EventDateTimePayload {
  /** Timed event: RFC3339 local wall-clock, paired with `timeZone`. */
  dateTime?: string
  /** All-day event: YYYY-MM-DD (end is exclusive per the Google API). */
  date?: string
  /** IANA tz, timed events only. */
  timeZone?: string
}
export interface EventAttendee {
  email: string
  // A kept guest is sent back whole: PATCH replaces the attendee list.
  displayName?: string
  responseStatus?: CalResponseStatus
  organizer?: boolean
  optional?: boolean
  resource?: boolean
  comment?: string
  additionalGuests?: number
}
export interface EventReminderOverride {
  method: 'email' | 'popup'
  minutes: number
}
export interface EventReminders {
  useDefault: boolean
  overrides?: EventReminderOverride[]
}
export interface EventConferenceData {
  createRequest: {
    requestId: string
    conferenceSolutionKey: { type: 'hangoutsMeet' }
  }
}
export interface EventPayload {
  summary?: string
  description?: string
  location?: string
  start?: EventDateTimePayload
  end?: EventDateTimePayload
  attendees?: EventAttendee[]
  reminders?: EventReminders
  /** Each element is one RRULE line, e.g. "RRULE:FREQ=WEEKLY;BYDAY=MO". */
  recurrence?: string[]
  conferenceData?: EventConferenceData
}
/** Who Google mails about a write, and (update / delete) this occurrence or its whole series. */
export type SendUpdates = 'all' | 'none'
export type WriteScope = 'instance' | 'series'
export interface WriteOptions {
  sendUpdates: SendUpdates
  scope?: WriteScope
}

export interface CalEvent {
  id: string
  account_id: string
  account_label: string
  calendar_id: string
  calendar_summary: string
  /** Empty when the event has no title; the UI shows its translated placeholder. */
  title: string
  start: string
  end: string
  all_day: boolean
  location: string | null
  html_link: string | null
  color: string | null
  description: string | null
  meet_link: string | null
  attachments: CalAttachment[]
  attendees: CalAttendee[]
  organizer_email: string | null
  /** Id of the series when this is one instance of a recurring event. */
  recurring_event_id: string | null
  /** `start.timeZone` (IANA); null for all-day events or when Google omits it. */
  time_zone: string | null
  reminders: CalReminders | null
  /** The calendar owner's own `response_status`; null when they are not on the guest list. */
  self_response: string | null
}

export type CalResponseStatus = 'needsAction' | 'declined' | 'tentative' | 'accepted'

export interface CalAttendee {
  email: string
  display_name: string | null
  response_status: CalResponseStatus
  organizer: boolean
  is_self: boolean
  optional: boolean
  /** A room or other resource, not a person. */
  resource: boolean
  comment: string | null
  additional_guests: number
}

export interface CalReminders {
  use_default: boolean
  overrides: EventReminderOverride[]
}

export interface CalAttachment {
  file_url: string | null
  title: string | null
  mime_type: string | null
  icon_link: string | null
}

/** Why an account could not be read; decided by the backend from the HTTP status / error kind. */
export type AccountErrorCode = 'auth' | 'scope' | 'rate_limit' | 'network' | 'other'

export interface AccountError {
  account_id: string
  account_label: string
  code: AccountErrorCode
  /** Raw backend text (English, HTTP detail): shown only behind the banner's ⓘ, never as the sentence. */
  message: string
  /** Seconds Google asked to wait (`Retry-After`), or null when it did not say. */
  retry_after_secs: number | null
}

interface EventsResult {
  events: CalEvent[]
  errors: AccountError[]
}

interface CalendarListResult {
  calendars: CalendarMeta[]
  errors: AccountError[]
}

export type { DisplayMode, ViewMode }

export const useGoogleCalendarStore = defineStore('googleCalendar', () => {
  const accounts = ref<GoogleAccount[]>([])
  const calendars = ref<CalendarMeta[]>([])
  const events = ref<CalEvent[]>([])
  const errors = ref<AccountError[]>([])
  /** The user's Week / Month, kept per window. */
  const viewMode = ref<ViewMode>(loadViewMode(viewStorage()))
  /** A narrow window (main or detached) always shows the list instead. */
  const narrow = useMediaQuery(CALENDAR_NARROW_QUERY)
  const displayMode = computed<DisplayMode>(() => (narrow.value ? 'agenda' : viewMode.value))
  const anchorDate = ref<Date>(new Date())
  const loading = ref(false)
  const error = ref<string | null>(null)

  /** Stable per-account colour, keyed by position in the accounts list. */
  const colorFor = computed(() => {
    const map = new Map<string, string>()
    accounts.value.forEach((a, i) => map.set(a.id, colorForIndex(i)))
    return (accountId: string) => map.get(accountId) ?? '#6366f1'
  })

  /** Accounts that lack calendar WRITE scope (can read, but not create/edit). */
  const accountsMissingWrite = computed(() =>
    accounts.value.filter(a => !a.calendar_writable),
  )

  /**
   * Calendars the user may write to: the owning account has write scope
   * AND the calendar's accessRole is "owner" or "writer".
   */
  const writableCalendars = computed<CalendarMeta[]>(() => {
    const writableAccIds = new Set(
      accounts.value.filter(a => a.calendar_writable).map(a => a.id),
    )
    return calendars.value.filter(
      c =>
        writableAccIds.has(c.account_id) &&
        (c.access_role === 'owner' || c.access_role === 'writer'),
    )
  })

  // ── Shown calendars (the "Calendars ▾" picker) ────────────────────────────
  const appSettings = useAppSettingsStore()
  /** The saved choice; null = Google's choice for every account. */
  const shownCalendars = computed(() =>
    parseShownCalendars(appSettings.settings?.[SHOWN_CALENDARS_SETTING]),
  )
  /** Calendars listed but not shown, for the empty state's "N hidden · show". */
  const hiddenCalendarCount = computed(() =>
    calendars.value.length - shownCount(calendars.value, shownCalendars.value),
  )
  // Bumped when the choice changes: a load started before answers for the old set.
  let choiceGen = 0

  /** The saved choice must be read before a load, or it would show Google's set first. */
  async function ensureShownCalendars() {
    try {
      await appSettings.ensureLoaded()
    } catch (e) {
      console.warn('[calendar] app settings not loaded; using Google\'s calendar choice', e)
    }
  }

  /** Save the choice (shown at once); on failure re-read the settings and rethrow for the caller's toast. */
  async function setShownCalendars(next: string[]) {
    await appSettings.ensureLoaded()
    const value = JSON.stringify(next)
    if (appSettings.settings) appSettings.settings[SHOWN_CALENDARS_SETTING] = value
    try {
      await invoke('update_setting', { key: SHOWN_CALENDARS_SETTING, value })
      void appSettings.notifyChanged([SHOWN_CALENDARS_SETTING])
    } catch (e) {
      await appSettings.refresh().catch(err => console.warn('[calendar] settings reload failed', err))
      throw e
    }
  }

  /** "Hide events I declined" (app setting, every window): on unless turned off. */
  const hideDeclined = computed(() => parseHideDeclined(appSettings.settings?.[HIDE_DECLINED_SETTING]))

  /** Save the switch (applied at once, nothing to reload); on failure re-read the settings and rethrow. */
  async function setHideDeclined(on: boolean) {
    await appSettings.ensureLoaded()
    const value = on ? '1' : '0'
    if (appSettings.settings) appSettings.settings[HIDE_DECLINED_SETTING] = value
    try {
      await invoke('update_setting', { key: HIDE_DECLINED_SETTING, value })
      void appSettings.notifyChanged([HIDE_DECLINED_SETTING])
    } catch (e) {
      await appSettings.refresh().catch(err => console.warn('[calendar] settings reload failed', err))
      throw e
    }
  }

  // The backend already reads only the shown calendars; declined events drop out here.
  const visibleEvents = computed(() => withoutDeclined(events.value, hideDeclined.value))

  // ── Auto-translate ────────────────────────────────────────────────────────
  const autoTranslate = ref(false)
  const translating = ref(false)
  // Cache keyed by ORIGINAL text → translated text (survives account toggles).
  const translations = ref<Record<string, string>>({})

  /** Visible events with title/location swapped for translations when on. */
  const displayEvents = computed<CalEvent[]>(() => {
    const on = autoTranslate.value
    const tr = translations.value
    return visibleEvents.value.map(e => {
      if (!on) return e
      return {
        ...e,
        title: tr[e.title] || e.title,
        location: e.location ? tr[e.location] || e.location : e.location,
      }
    })
  })

  function translated(text: string): string {
    return autoTranslate.value ? translations.value[text] || text : text
  }

  /** Translate every event's title + location (all accounts) in batches. */
  async function translateVisible(targetLang: string) {
    const texts = new Set<string>()
    for (const e of events.value) {
      if (e.title) texts.add(e.title)
      if (e.location) texts.add(e.location)
    }
    const pending = [...texts].filter(t => !(t in translations.value))
    if (!pending.length) return

    // Chunk by cumulative length so each call stays well under the 8k cap.
    const chunks: string[][] = []
    let cur: string[] = []
    let len = 0
    for (const t of pending) {
      if (len + t.length > 3000 && cur.length) {
        chunks.push(cur)
        cur = []
        len = 0
      }
      cur.push(t)
      len += t.length + 5
    }
    if (cur.length) chunks.push(cur)

    translating.value = true
    try {
      const next = { ...translations.value }
      // Sequential: turns are pipelined FIFO on the shared warm sidecar; keeping
      // this loop sequential keeps the numbered output easy to map back.
      for (const chunk of chunks) {
        const numbered = chunk
          .map((t, i) => `${i + 1}. ${t.replace(/\s+/g, ' ').trim()}`)
          .join('\n')
        let out: string
        try {
          out = await translateText(numbered, targetLang)
        } catch {
          continue
        }
        const parsed: Record<number, string> = {}
        for (const line of out.split('\n')) {
          const m = line.trim().match(/^(\d+)\.\s*(.*)$/)
          if (m && m[2]) parsed[Number(m[1])] = m[2].trim()
        }
        chunk.forEach((orig, i) => {
          const tr = parsed[i + 1]
          if (tr) next[orig] = tr
        })
      }
      translations.value = next
    } finally {
      translating.value = false
    }
  }

  function setAutoTranslate(on: boolean, targetLang: string) {
    autoTranslate.value = on
    if (on) void translateVisible(targetLang)
  }

  // ── Lunar calendar overlay ────────────────────────────────────────────────
  const LS_LUNAR = 'puppeteer.calendar.lunarEnabled'
  const lunarEnabled = ref<boolean>(localStorage.getItem(LS_LUNAR) === '1')
  function setLunarEnabled(v: boolean) {
    lunarEnabled.value = v
    localStorage.setItem(LS_LUNAR, v ? '1' : '0')
  }

  // ── Reminders (app-wide; see CalendarReminder.vue) ────────────────────────
  /** Read from the app settings, so a change in either window reaches the scheduler. */
  const reminderSettings = computed(() => readReminderSettings(appSettings.settings))
  const reminderEnabled = computed(() => reminderSettings.value.enabled)
  const reminderLeadMin = computed(() => reminderSettings.value.leadMin)
  const remindAllDay = computed(() => reminderSettings.value.allDay)
  /** Events in the near-term window used to fire reminders (independent of the
   *  currently-viewed range). */
  const reminderEvents = ref<CalEvent[]>([])
  /** Bumped whenever `reminderEvents` is refreshed (by the scheduler's own fetch
   *  OR reused from a Calendar-screen fetch). The scheduler watches this to
   *  reschedule and reset its fetch countdown. */
  const reminderUpdatedAt = ref(0)
  /** Window size of the last reminder fetch; null until this window has scheduled reminders. */
  let lastReminderAheadMs: number | null = null
  /** Set by a reminder click → CalendarView opens this event in its panel (a drawer when narrow). */
  const requestedEvent = ref<CalEvent | null>(null)
  /** The occurrence a reminder click opened (`reminderKey`): its panel offers "Snooze 5 min". */
  const reminderOpenedKey = ref<string | null>(null)

  /** Save a reminder setting (shown at once); on failure re-read the settings and rethrow for the caller. */
  async function saveReminderSetting(key: keyof ReminderSettingsRaw, value: string) {
    if (appSettings.settings) appSettings.settings[key] = value
    try {
      await invoke('update_setting', { key, value })
      void appSettings.notifyChanged([key])
    } catch (e) {
      await appSettings.refresh().catch(err => console.warn('[calendar] settings reload failed', err))
      throw e
    }
  }

  /** Move the old per-window localStorage values into the app settings, once. */
  async function migrateLegacyReminderSettings() {
    let legacy: { enabled: string | null; lead: string | null }
    try {
      legacy = { enabled: localStorage.getItem(LEGACY_ENABLED_KEY), lead: localStorage.getItem(LEGACY_LEAD_KEY) }
    } catch (e) {
      console.warn('[calendar] old reminder settings unreadable; using the app settings', e)
      return
    }
    if (legacy.enabled === null && legacy.lead === null) return
    try {
      // Read first: a key already set (a choice made since) wins over the old value.
      await appSettings.ensureLoaded()
      const writes = legacyReminderWrites(appSettings.settings, legacy)
      for (const [key, value] of Object.entries(writes) as [keyof ReminderSettingsRaw, string][]) {
        await saveReminderSetting(key, value)
      }
      localStorage.removeItem(LEGACY_ENABLED_KEY)
      localStorage.removeItem(LEGACY_LEAD_KEY)
    } catch (e) {
      // The old keys stay, so the next start tries again; a key written meanwhile is kept.
      console.warn('[calendar] old reminder settings not moved yet', e)
    }
  }

  /** "Snooze 5 min": the main window's scheduler reminds this occurrence again. */
  function snoozeReminder(ev: CalEvent) {
    emit(CALENDAR_REMINDER_SNOOZE, ev).catch(e => console.warn('[calendar] snooze not delivered', e))
    reminderOpenedKey.value = null
  }
  function clearReminderOpened() {
    reminderOpenedKey.value = null
  }

  /** Fetch the small window of events needed to schedule reminders: from ~1 min
   *  ago (clock-skew buffer) to `now + aheadMs`. The caller sizes `aheadMs` to
   *  cover just up to the next refetch plus the lead time, so no data is wasted. */
  async function loadReminderEvents(aheadMs: number) {
    lastReminderAheadMs = aheadMs
    await ensureShownCalendars()
    const gen = choiceGen
    const now = Date.now()
    try {
      const res = await invoke<EventsResult>('list_google_calendar_events', {
        accountIds: null,
        timeMin: new Date(now - 60 * 1000).toISOString(),
        timeMax: new Date(now + aheadMs).toISOString(),
        calendars: calendarsForBackend(shownCalendars.value),
      })
      // The choice changed meanwhile: the reload it started brings the new set.
      if (gen !== choiceGen) return
      reminderEvents.value = res.events
      reminderUpdatedAt.value = Date.now()
    } catch {
      /* keep previous window on failure */
    }
  }

  /** Reuse a Calendar-screen fetch for reminders when its range covers "now",
   *  so we don't hit the network again just to refresh the reminder window. */
  function ingestForReminders(evs: CalEvent[], start: Date, end: Date) {
    if (!reminderEnabled.value) return
    const now = Date.now()
    if (start.getTime() <= now && end.getTime() >= now) {
      reminderEvents.value = evs
      reminderUpdatedAt.value = Date.now()
    }
  }

  /** Only a reminder click opens an event this way (lib/calendarWindow, CalendarWindow). */
  function requestOpenEvent(ev: CalEvent) {
    requestedEvent.value = ev
    reminderOpenedKey.value = reminderKey(ev)
    if (ev.start && !ev.all_day) anchorDate.value = new Date(ev.start)
  }
  function clearRequestedEvent() {
    requestedEvent.value = null
  }

  const weekStart = useWeekStart()

  /** [start, endExclusive) covering the whole visible grid (or list) for a given anchor. */
  function boundsFor(date: Date, mode: DisplayMode): { start: Date; end: Date } {
    return periodBounds(date, mode, weekStart.value)
  }

  const rangeBounds = computed<{ start: Date; end: Date }>(() =>
    boundsFor(anchorDate.value, displayMode.value),
  )

  async function fetchAccounts() {
    try {
      accounts.value = await invoke<GoogleAccount[]>('list_google_accounts')
      // With no account no event fetch follows to clear a "Google off" row.
      error.value = null
      errorFeatureIds.value = null
    } catch (e) {
      setError(e)
    }
  }

  /** Load every calendar of every account (needed for the writable picker). */
  async function fetchCalendars() {
    try {
      const res = await invoke<CalendarListResult>('list_google_calendars', {
        accountIds: null,
      })
      calendars.value = res.calendars
    } catch (e) {
      setError(e)
    }
  }

  // Per-range cache so re-visiting a week/month is instant; adjacent ranges are
  // prefetched in the background so next/prev feel snappy. Plain Map (not
  // reactive) — reads always go through events.value.
  const CACHE_TTL = 2 * 60 * 1000 // 2 min
  const cache = new Map<string, { events: CalEvent[]; errors: AccountError[]; ts: number }>()
  // Events written in the other window: the next fetch (window focus /
  // activation) re-reads instead of serving the cache.
  listen(CALENDAR_EVENTS_CHANGED, () => cache.clear()).catch(() => { /* outside the Tauri shell */ })

  function keyFor(date: Date, mode: DisplayMode): string {
    return `${mode}|${boundsFor(date, mode).start.toISOString()}`
  }

  async function loadRange(date: Date, mode: DisplayMode): Promise<EventsResult> {
    const { start, end } = boundsFor(date, mode)
    return invoke<EventsResult>('list_google_calendar_events', {
      accountIds: null,
      timeMin: start.toISOString(),
      timeMax: end.toISOString(),
      calendars: calendarsForBackend(shownCalendars.value),
    })
  }

  /** Prefetch the previous/next range so navigation is instant (fire-and-forget). */
  function prefetchNeighbors() {
    const mode = displayMode.value
    const gen = choiceGen
    const anchors = [stepAnchor(anchorDate.value, mode, -1), stepAnchor(anchorDate.value, mode, 1)]
    for (const d of anchors) {
      const key = keyFor(d, mode)
      const c = cache.get(key)
      if (c && Date.now() - c.ts < CACHE_TTL) continue
      loadRange(d, mode)
        .then(res => {
          if (gen === choiceGen) cache.set(key, { events: res.events, errors: res.errors, ts: Date.now() })
        })
        .catch(() => { /* ignore prefetch failures */ })
    }
  }

  /** Time of the last load of the range on screen with no network error; null before one. */
  const lastFetchedAt = ref<number | null>(null)
  /**
   * Time of the data on screen, from the last answered load of this range (even a
   * partial one); null while the range has none, so the skeleton shows.
   */
  const answeredAt = ref<number | null>(null)
  /** Set while offline accounts show the data of this time instead of fresh data. */
  const staleAt = ref<number | null>(null)
  /** Feature switches named by a `feature_disabled` refusal, for "Turn on". */
  const errorFeatureIds = ref<string[] | null>(null)
  // Range key whose data `events` holds; not reactive, only compared here.
  let shownKey: string | null = null

  function setError(e: unknown) {
    error.value = backendErrorText(e, i18n.global.t)
    errorFeatureIds.value = featureDisabledIds(e)
  }

  async function fetchEvents(force = false) {
    const { start, end } = boundsFor(anchorDate.value, displayMode.value)
    const key = keyFor(anchorDate.value, displayMode.value)
    const cached = cache.get(key)
    if (!force && cached && Date.now() - cached.ts < CACHE_TTL) {
      events.value = cached.events
      errors.value = cached.errors
      lastFetchedAt.value = cached.ts
      answeredAt.value = cached.ts
      staleAt.value = null
      shownKey = key
      ingestForReminders(cached.events, start, end)
      prefetchNeighbors()
      return
    }
    if (!force && shownKey !== key) {
      // A new range: show its expired cache entry while it reloads, else nothing
      // (the skeleton) — never the previous range's events on this grid.
      events.value = cached?.events ?? []
      errors.value = cached?.errors ?? []
      lastFetchedAt.value = cached?.ts ?? null
      answeredAt.value = cached?.ts ?? null
      staleAt.value = null
      shownKey = key
    }
    loading.value = true
    error.value = null
    errorFeatureIds.value = null
    let gen = choiceGen
    try {
      await ensureShownCalendars()
      gen = choiceGen
      const res = await loadRange(anchorDate.value, displayMode.value)
      // The calendar choice changed meanwhile: its own reload follows; this answer is for the old set.
      if (gen !== choiceGen) return
      // Only a load with no network error is a successful fetch: cached and dated.
      const clean = !res.errors.some(e => e.code === 'network')
      // A slow response for a range the user already left must not land on this one.
      if (keyFor(anchorDate.value, displayMode.value) !== key) {
        if (clean) cache.set(key, { events: res.events, errors: res.errors, ts: Date.now() })
        return
      }
      // While stale, the network rows are the accounts kept from the earlier load,
      // so they still count as loaded fine for the next merge.
      const prev = shownKey === key && answeredAt.value !== null
        ? {
            events: events.value,
            errors: staleAt.value === null ? errors.value : errors.value.filter(e => e.code !== 'network'),
            ts: answeredAt.value,
          }
        : null
      const kept = keepStaleOnNetworkError(prev, res)
      if (clean) {
        const ts = Date.now()
        cache.set(key, { events: res.events, errors: res.errors, ts })
        lastFetchedAt.value = ts
      }
      events.value = kept.events
      errors.value = res.errors
      staleAt.value = kept.staleAt
      // Kept accounts still show data of `staleAt`, so the screen stays dated by it.
      answeredAt.value = kept.staleAt ?? Date.now()
      shownKey = key
      ingestForReminders(kept.events, start, end)
    } catch (e) {
      if (gen !== choiceGen || keyFor(anchorDate.value, displayMode.value) !== key) return
      setError(e)
    } finally {
      loading.value = false
    }
    prefetchNeighbors()
  }

  // A new choice, from the picker here or saved in the other window (`settings:changed`):
  // the cache holds the old set. `before === undefined` is the first settings read, which
  // the first load already waited for. Unticked calendars leave the screen at once (and so
  // cannot come back through an offline reload's kept events); only a window that has shown
  // a range reloads one, and only one that schedules reminders reloads them. A tick of the
  // app's own layer ("From Puppeteer") leaves Google's set alone: nothing to reload.
  watch(() => appSettings.settings?.[SHOWN_CALENDARS_SETTING], (now, before) => {
    if (before === undefined || !googleChoiceChanged(before, now)) return
    choiceGen++
    cache.clear()
    events.value = eventsOfShownCalendars(events.value, calendars.value, shownCalendars.value)
    reminderEvents.value = eventsOfShownCalendars(reminderEvents.value, calendars.value, shownCalendars.value)
    if (accounts.value.length && shownKey !== null) void fetchEvents(true)
    if (reminderEnabled.value && lastReminderAheadMs !== null) void loadReminderEvents(lastReminderAheadMs)
  })

  // Saved in the Settings window while this one shows the grid: no focus or activation
  // follows, so load the days the moved grid now shows.
  watch(weekStart, () => {
    if (accounts.value.length) void fetchEvents()
  })

  // Week ↔ Month, or the window crossing 1000 px: load the new period once. Only a window
  // that has shown a range reloads (the main window's store also serves reminders).
  watch(displayMode, () => {
    if (accounts.value.length && shownKey !== null) void fetchEvents()
  })

  /** Accounts whose "Retry" is in flight (blocks a second click). */
  const retrying = ref<Set<string>>(new Set())

  /**
   * Re-fetch the viewed range for ONE failed account and fold the result into
   * the events, errors and cache entry of that range. If the user changed range
   * meanwhile, only the cache entry (the range that was retried) is updated.
   */
  async function retryAccount(accountId: string) {
    if (retrying.value.has(accountId)) return
    const mode = displayMode.value
    const date = anchorDate.value
    const key = keyFor(date, mode)
    const { start, end } = boundsFor(date, mode)
    retrying.value = new Set(retrying.value).add(accountId)
    const gen = choiceGen
    try {
      const res = await invoke<EventsResult>('list_google_calendar_events', {
        accountIds: [accountId],
        timeMin: start.toISOString(),
        timeMax: end.toISOString(),
        calendars: calendarsForBackend(shownCalendars.value),
      })
      // The choice changed meanwhile: the reload it started covers this account too.
      if (gen !== choiceGen) return
      const onScreen = keyFor(anchorDate.value, displayMode.value) === key
      const base = cache.get(key) ?? (onScreen ? { events: events.value, errors: errors.value } : null)
      if (!base) return
      const merged = mergeAccountEvents(base.events, accountId, res.events)
      const mergedErrors = [...base.errors.filter(e => e.account_id !== accountId), ...res.errors]
      cache.set(key, { events: merged, errors: mergedErrors, ts: Date.now() })
      if (onScreen) {
        events.value = merged
        errors.value = mergedErrors
        ingestForReminders(merged, start, end)
      }
    } catch (e) {
      setError(e)
    } finally {
      const next = new Set(retrying.value)
      next.delete(accountId)
      retrying.value = next
    }
  }

  /**
   * Sign one account in again (the blocking OAuth of `reauth_google_account`;
   * `attempt` is the caller's useGoogleOauth id), then reload accounts,
   * calendars and the range so its error row goes once it reads again.
   */
  async function reauthAccount(accountId: string, attempt: string) {
    // A calendar-only account signs in again for Calendar only; any other keeps the full consent.
    const scopeSet = reauthScopeSet(accounts.value.find(a => a.id === accountId)?.scope)
    await invoke<GoogleAccount>('reauth_google_account', { id: accountId, attempt, ...(scopeSet ? { scopeSet } : {}) })
    await fetchAccounts()
    await fetchCalendars()
    await fetchEvents(true)
  }

  /**
   * After a write, drop all cached ranges and re-fetch the visible range so the
   * grid reflects the change. We clear the whole cache (cheap — a handful of
   * entries) because a created/edited/recurring event can land in a neighbour
   * range that was prefetched. `fetchEvents(true)` bypasses the TTL; the trailing
   * `prefetchNeighbors()` inside it re-warms adjacent ranges freshly.
   */
  function invalidateAndRefetch() {
    cache.clear()
    emit(CALENDAR_EVENTS_CHANGED).catch(() => { /* outside the Tauri shell */ })
    return fetchEvents(true)
  }

  /**
   * Create an event, then invalidate + re-fetch. We do NOT insert the
   * returned CalEvent directly: create/update omit calendar_summary/color, so
   * re-fetching the range is the only way to get complete grid metadata.
   */
  async function createEvent(
    accountId: string,
    calendarId: string,
    payload: EventPayload,
    options?: WriteOptions,
  ): Promise<CalEvent> {
    const ev = await invoke<CalEvent>('create_google_calendar_event', {
      accountId,
      calendarId,
      payload,
      options,
    })
    await invalidateAndRefetch()
    return ev
  }

  async function updateEvent(
    accountId: string,
    calendarId: string,
    eventId: string,
    payload: EventPayload,
    options?: WriteOptions,
  ): Promise<CalEvent> {
    const ev = await invoke<CalEvent>('update_google_calendar_event', {
      accountId,
      calendarId,
      eventId,
      payload,
      options,
    })
    await invalidateAndRefetch()
    return ev
  }

  async function deleteEvent(
    accountId: string,
    calendarId: string,
    eventId: string,
    options?: WriteOptions,
  ): Promise<void> {
    await invoke('delete_google_calendar_event', { accountId, calendarId, eventId, options })
    await invalidateAndRefetch()
  }

  /** Answer an invitation (the instance shown); the organizer is mailed, as Google Calendar does. */
  async function respondToEvent(
    accountId: string,
    calendarId: string,
    eventId: string,
    response: RsvpResponse,
  ): Promise<void> {
    await invoke('respond_google_calendar_event', { accountId, calendarId, eventId, response, sendUpdates: 'all' })
    await invalidateAndRefetch()
  }

  /** The `displayMode` watch loads the new period. */
  function setViewMode(m: ViewMode) {
    if (m === viewMode.value) return
    viewMode.value = m
    if (!saveViewMode(viewStorage(), m)) console.warn('[calendar] view mode not saved; it resets in a new window')
  }

  /** Jump to the period holding `date` (month picker, a day number of the month grid), in `mode` when given. */
  function goToDate(date: Date, mode?: ViewMode) {
    const before = displayMode.value
    anchorDate.value = date
    if (mode) setViewMode(mode)
    if (displayMode.value === before) void fetchEvents()
  }

  function today() {
    anchorDate.value = new Date()
    fetchEvents()
  }

  function step(dir: -1 | 1) {
    anchorDate.value = stepAnchor(anchorDate.value, displayMode.value, dir)
    fetchEvents()
  }

  return {
    accounts,
    calendars,
    events,
    errors,
    shownCalendars,
    hiddenCalendarCount,
    setShownCalendars,
    viewMode,
    narrow,
    displayMode,
    anchorDate,
    loading,
    error,
    colorFor,
    accountsMissingWrite,
    reauthAccount,
    writableCalendars,
    visibleEvents,
    displayEvents,
    autoTranslate,
    translating,
    translations,
    translated,
    translateVisible,
    setAutoTranslate,
    lunarEnabled,
    setLunarEnabled,
    reminderSettings,
    reminderEnabled,
    reminderLeadMin,
    remindAllDay,
    reminderEvents,
    reminderUpdatedAt,
    requestedEvent,
    reminderOpenedKey,
    saveReminderSetting,
    migrateLegacyReminderSettings,
    snoozeReminder,
    clearReminderOpened,
    loadReminderEvents,
    requestOpenEvent,
    clearRequestedEvent,
    rangeBounds,
    fetchAccounts,
    fetchCalendars,
    fetchEvents,
    retryAccount,
    retrying,
    createEvent,
    updateEvent,
    deleteEvent,
    respondToEvent,
    hideDeclined,
    setHideDeclined,
    setViewMode,
    goToDate,
    today,
    step,
    lastFetchedAt,
    answeredAt,
    staleAt,
    errorFeatureIds,
  }
})
