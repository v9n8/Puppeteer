// Today's events for the Calendar screen's "Today" panel and "Next" card, whatever period
// the grid shows: the grid's own events while they cover today, else one small load of
// today alone, from the same shown calendars and through the same "hide declined" switch
// and translations as the grid. Kept out of stores/googleCalendar.ts, which is near its size cap.
import { computed, ref, watch, type Ref } from 'vue'
import { invoke } from '@/lib/tauri'
import { addDays, startOfDay } from '@/lib/calendar'
import { calendarsForBackend } from '@/lib/calendarPicker'
import { withoutDeclined } from '@/lib/calendarRsvp'
import { nextTodayList, todayInBounds, type TodayList } from '@/lib/calendarPanel'
import { useGoogleCalendarStore, type AccountError, type CalEvent } from '@/stores/googleCalendar'

export function useCalendarToday(now: Ref<Date>) {
  const store = useGoogleCalendarStore()
  const loaded = ref<(TodayList<CalEvent> & { day: number }) | null>(null)
  const inRange = computed(() => todayInBounds(now.value, store.rangeBounds))
  const dayStart = computed(() => startOfDay(now.value).getTime())
  // Bumped per load and whenever the grid covers today again: an older answer is dropped.
  let gen = 0

  async function loadToday() {
    const mine = ++gen
    const day = dayStart.value
    const start = new Date(day)
    try {
      const res = await invoke<{ events: CalEvent[]; errors: AccountError[] }>('list_google_calendar_events', {
        accountIds: null,
        timeMin: start.toISOString(),
        timeMax: addDays(start, 1).toISOString(),
        calendars: calendarsForBackend(store.shownCalendars),
      })
      // A failed account comes back as an error row: an offline one keeps its last events.
      if (mine === gen) loaded.value = nextTodayList(loaded.value, res, day, Date.now())
    } catch (e) {
      // The command itself failed (the grid's banner says so): the panel keeps its last list.
      console.warn('[calendar] today\'s events not loaded; keeping the last list', e)
    }
  }

  // The grid answered (a load, a write, another calendar choice) or the day turned: load
  // today again when the grid does not hold it.
  watch([() => store.answeredAt, inRange, dayStart], () => {
    if (inRange.value) {
      gen++
      return
    }
    if (store.accounts.length && store.answeredAt !== null) void loadToday()
  }, { immediate: true })

  const events = computed<CalEvent[]>(() => {
    if (inRange.value) return store.displayEvents
    return withoutDeclined(loaded.value?.events ?? [], store.hideDeclined).map(e => ({
      ...e,
      title: store.translated(e.title),
      location: e.location ? store.translated(e.location) : e.location,
    }))
  })

  return { events }
}
