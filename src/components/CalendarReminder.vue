<script setup lang="ts">
import { onMounted, onBeforeUnmount, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { isPermissionGranted, requestPermission } from '@tauri-apps/plugin-notification'
import { invoke } from '@/lib/tauri'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  useGoogleCalendarStore, CALENDAR_EVENTS_CHANGED, CALENDAR_REMINDER_SNOOZE, type CalEvent,
} from '@/stores/googleCalendar'
import { useAppSettingsStore } from '@/stores/appSettings'
import { openCalendar } from '@/lib/calendarWindow'
import {
  FETCH_INTERVAL_MS, REMINDER_BLOCKED_SETTING, addSnooze, blockedFlagAfter, needsRefetch, nextTickDelay,
  planCalendarReminders, reminderKey, reminderText, shouldAskPermission, type Snooze,
} from '@/lib/calendarReminders'

/**
 * Headless, app-wide calendar reminder scheduler (main window). Renders nothing. It
 * keeps a near-term window of events refreshed (whether or not the Calendar screen is
 * open) and fires a native OS notification per occurrence, following the timing rules
 * of lib/calendarReminders.ts: when the lead window opens; at once for an event already
 * inside it or in progress that was not reminded yet (the app just opened, the machine
 * just woke); all-day events at 09:00; never a declined one. Timers stop while the
 * machine sleeps, so it never waits longer than a minute before reading the wall clock
 * again (window focus does too). A "Snooze 5 min" from an event panel arrives as an
 * app event. Clicking the notification opens that event's panel in the Calendar.
 */

const store = useGoogleCalendarStore()
const appSettings = useAppSettingsStore()
const { t } = useI18n()

const SAFETY_MARGIN_MS = 5 * 60 * 1000 // extra buffer so a late/failed fetch can't miss a reminder

/** How far ahead each fetch must look: enough to cover up to the next refetch
 *  plus the lead time (+ margin), so every reminder due before the next fetch is
 *  already loaded. */
function lookaheadMs(): number {
  return Math.max(0, store.reminderLeadMin) * 60 * 1000 + FETCH_INTERVAL_MS + SAFETY_MARGIN_MS
}

// Resettable timer for the next network refetch. Reset whenever the reminder
// data is refreshed from ANY source (our own fetch OR a Calendar-screen fetch),
// so a view refetch defers the redundant background fetch.
let fetchTimer: number | null = null
// One timer to the next due moment, never longer than a minute (wake check).
let dueTimer: number | null = null
let lastFetchAttemptAt = 0
let permissionAsked = false
let unmounted = false
const unlisten: UnlistenFn[] = []
// Keyed by `reminderKey` so each occurrence alerts at most once per session.
const notified = new Set<string>()
let snoozes: Snooze<CalEvent>[] = []
// What each shown notification was about, for its click once the window moved on.
const shown = new Map<string, CalEvent>()

function clearTimers() {
  if (fetchTimer) window.clearTimeout(fetchTimer)
  if (dueTimer) window.clearTimeout(dueTimer)
  fetchTimer = null
  dueTimer = null
}

/** (Re)arm the background refetch timer (not once unmounted or switched off). */
function scheduleFetch() {
  if (fetchTimer) window.clearTimeout(fetchTimer)
  fetchTimer = null
  if (unmounted || !store.reminderEnabled) return
  fetchTimer = window.setTimeout(() => void refresh(), FETCH_INTERVAL_MS)
}

/** Unmounted (feature off) or reminders switched off while `refresh()` awaited. */
function stopped(): boolean {
  return unmounted || !store.reminderEnabled
}

/** Ask the OS once per session, and only when a reminder can follow. */
async function askPermissionOnce() {
  if (permissionAsked || !shouldAskPermission(store.accounts.length, store.reminderEnabled)) return
  permissionAsked = true
  try {
    if (!(await isPermissionGranted()) && !stopped()) await requestPermission()
  } catch (e) {
    console.warn('[CalendarReminder] notification permission request failed', e)
  }
}

async function refresh() {
  if (stopped()) return
  // Set first so a machine without an account or network looks again in 15 min, not every tick.
  lastFetchAttemptAt = Date.now()
  if (!store.accounts.length) await store.fetchAccounts()
  if (stopped()) return
  if (!store.accounts.length) {
    scheduleFetch()
    return
  }
  await askPermissionOnce()
  if (stopped()) return
  // loadReminderEvents bumps reminderUpdatedAt on success → the watcher below
  // re-plans and resets the fetch timer. Always (re)arm both here too so a failed
  // fetch still retries and still reminds from the window it already has.
  await store.loadReminderEvents(lookaheadMs())
  if (stopped()) return
  scheduleFetch()
  plan()
}

function words() {
  return {
    startsIn: (n: number) => t('calendarReminders.startsIn', { n }, n),
    startingNow: t('calendarReminders.startingNow'),
    inProgress: (title: string) => t('calendarReminders.inProgress', { title }),
    allDayTitle: (title: string) => t('calendarReminders.allDayTitle', { title }),
    allDayBody: t('calendarReminders.allDayBody'),
    noTitle: t('calendar.noTitle'),
  }
}

/** The bell popover's "blocked" strip follows the last show attempt. */
function noteShowResult(failure: { error: unknown } | null) {
  const next = blockedFlagAfter(appSettings.settings?.[REMINDER_BLOCKED_SETTING], failure)
  if (next === null) return
  store.saveReminderSetting(REMINDER_BLOCKED_SETTING, next)
    .catch(e => console.warn('[CalendarReminder] blocked flag not saved', e))
}

/** Fire what is due now and arm the timer for the next look. */
function plan() {
  if (dueTimer) window.clearTimeout(dueTimer)
  dueTimer = null
  if (unmounted || !store.reminderEnabled || !store.accounts.length) return
  const now = Date.now()
  const due = planCalendarReminders(store.reminderEvents, store.reminderSettings, notified, snoozes, now)
  snoozes = snoozes.filter(s => s.at > now)
  for (const d of due.fireNow) {
    // Marked before the call answers: a failed show is not retried every minute.
    notified.add(reminderKey(d.event))
    shown.set(d.event.id, d.event)
    invoke('show_calendar_reminder', {
      ...reminderText(d, words()),
      eventId: d.event.id,
      openLabel: t('runNotify.open'),
    })
      .then(() => noteShowResult(null))
      .catch((error: unknown) => {
        console.warn('[CalendarReminder] reminder not shown', error)
        noteShowResult({ error })
      })
  }
  dueTimer = window.setTimeout(tick, nextTickDelay(due.nextAt, now))
}

/** Timer or focus: after a long sleep the window is stale, so pull it again first. */
function tick() {
  if (needsRefetch(lastFetchAttemptAt, Date.now())) void refresh()
  else plan()
}

async function listenTo<T>(event: string, handler: (payload: T) => void) {
  try {
    const off = await listen<T>(event, e => handler(e.payload))
    if (unmounted) off()
    else unlisten.push(off)
  } catch (e) {
    console.debug(`[CalendarReminder] no event bridge for ${event}`, e)
  }
}

onMounted(async () => {
  // The settings decide whether anything runs: read them before the first plan.
  try {
    await appSettings.ensureLoaded()
  } catch (e) {
    console.warn('[CalendarReminder] app settings not loaded; reminders use their defaults', e)
  }
  await store.migrateLegacyReminderSettings()

  // Native click routing (the plugin's onAction never fires on desktop; the Rust
  // side emits this event carrying the event id).
  await listenTo<{ eventId?: string } | null>('calendar-reminder-clicked', (payload) => {
    const id = payload?.eventId
    if (!id) {
      getCurrentWindow().setFocus().catch(e => console.warn('[CalendarReminder] cannot focus', e))
      return
    }
    const ev: CalEvent | undefined = store.reminderEvents.find(x => x.id === id) ?? shown.get(id)
    openCalendar({ event: ev }).catch((err) => console.error('[CalendarReminder] cannot open Calendar', err))
  })

  // An event was written in the Calendar window (its own store): re-pull the
  // reminder window now rather than at the next 15-min refetch.
  await listenTo(CALENDAR_EVENTS_CHANGED, () => void refresh())

  await listenTo<CalEvent | null>(CALENDAR_REMINDER_SNOOZE, (ev) => {
    if (!ev?.id) return
    snoozes = addSnooze(snoozes, ev, Date.now())
    plan()
  })

  try {
    const off = await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
      if (focused) tick()
    })
    if (unmounted) off()
    else unlisten.push(off)
  } catch (e) {
    console.debug('[CalendarReminder] not in a Tauri window', e)
  }

  await refresh()
})

onBeforeUnmount(() => {
  unmounted = true
  clearTimers()
  for (const off of unlisten.splice(0)) off()
})

// Whenever the reminder data is refreshed — by our own fetch OR reused from a
// Calendar-screen fetch — re-plan AND reset the fetch countdown so a fresh view
// fetch defers the next redundant background fetch.
watch(
  () => store.reminderUpdatedAt,
  () => {
    plan()
    scheduleFetch()
  },
)

// Toggling reminders on → (re)load; off → stop all timers.
watch(
  () => store.reminderEnabled,
  (on) => {
    if (on) void refresh()
    else clearTimers()
  },
)

// Lead time affects the fetch window and trigger points → refetch + re-plan.
watch(() => store.reminderLeadMin, () => void refresh())
watch(() => store.remindAllDay, () => plan())
</script>

<template>
  <span hidden aria-hidden="true" />
</template>
