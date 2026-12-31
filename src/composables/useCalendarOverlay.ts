// Data of the Calendar's "From Puppeteer" layer (rules in lib/calendarOverlay.ts): loads
// schedules and notes only for a ticked part whose feature is on, and keeps them fresh:
// `schedules:changed`, `item:changed` from other windows, and a reload when the window
// gains focus or the cached view comes back, since the MCP sidecar writes both without
// events. Hidden behind another screen (KeepAlive), it stays quiet so it never reloads
// the shared notes list under a note being edited there.
import { computed, onActivated, onBeforeUnmount, onDeactivated, onMounted, ref, watch, type Ref } from 'vue'
import { useRouter } from 'vue-router'
import { emit as emitEvent, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { invoke } from '@/lib/tauri'
import { CMD_LIST_SCHEDULES, EVT_SCHEDULES_CHANGED, type Schedule } from '@/lib/schedules'
import { ITEM_CHANGED } from '@/lib/itemWindow'
import { openNotes, openNotesFromPopout } from '@/lib/secretNotesWindow'
import { CALENDAR_WINDOW_OPEN_ROUTE, type CalendarWindowOpenRoute } from '@/lib/calendarWindow'
import { overlayFlags, overlayItemsFor, type CalendarOverlayItem, type OverlayRange } from '@/lib/calendarOverlay'
import { useFeaturesStore } from '@/stores/features'
import { useNotesStore } from '@/stores/notes'

export function useCalendarOverlay(
  shown: Ref<string[] | null>,
  range: Ref<OverlayRange>,
  standalone: boolean,
) {
  const router = useRouter()
  const features = useFeaturesStore()
  const notes = useNotesStore()

  const flags = computed(() => overlayFlags(shown.value))
  const schedules = ref<Schedule[]>([])
  // A part whose feature is off draws nothing (and is never asked for).
  const schedulesOn = ref(false)
  const notesOn = ref(false)
  // False while the cached view is hidden behind another screen (KeepAlive).
  let active = true

  async function loadSchedules() {
    if (!flags.value.schedules) return
    schedulesOn.value = await features.isOnAfterLoad('orchestration.schedules')
    if (!schedulesOn.value) return
    try {
      schedules.value = await invoke<Schedule[]>(CMD_LIST_SCHEDULES)
    } catch (e) {
      // A read-only layer refreshed on every focus: log it and keep the last list, no toast each time.
      console.warn('[calendarOverlay] list_schedules failed', e)
    }
  }

  async function loadNotes() {
    if (!flags.value.notes) return
    notesOn.value = await features.isOnAfterLoad('productivity.notes')
    if (notesOn.value) await notes.fetchNotes()
  }

  // A tick made in the other window while this view is hidden loads when it comes back.
  watch(() => flags.value.schedules, on => { if (on && active) void loadSchedules() }, { immediate: true })
  watch(() => flags.value.notes, on => { if (on && active) void loadNotes() }, { immediate: true })

  function reload() {
    if (!active) return
    void loadSchedules()
    void loadNotes()
  }

  // Same-window note edits show at once: the items read the notes store itself.
  const items = computed<CalendarOverlayItem[]>(() =>
    overlayItemsFor(
      { schedules: flags.value.schedules && schedulesOn.value, notes: flags.value.notes && notesOn.value },
      schedules.value,
      notes.notes,
      range.value,
    ),
  )

  let unlisten: UnlistenFn[] = []
  let unmounted = false
  onMounted(async () => {
    try {
      const offs = [
        await listen(EVT_SCHEDULES_CHANGED, () => { if (active) void loadSchedules() }),
        await listen<{ kind?: string }>(ITEM_CHANGED, (e) => {
          if (active && (!e.payload?.kind || e.payload.kind === 'note')) void loadNotes()
        }),
        await getCurrentWindow().onFocusChanged(({ payload: focused }) => { if (focused) reload() }),
      ]
      if (unmounted) offs.forEach(off => off())
      else unlisten = offs
    } catch (e) {
      console.warn('[calendarOverlay] change listeners not attached (outside the Tauri shell?)', e)
    }
  })
  onBeforeUnmount(() => {
    unmounted = true
    unlisten.forEach(off => off())
    unlisten = []
  })
  onDeactivated(() => { active = false })
  onActivated(() => {
    if (active) return // the first activation is the mount: the watchers already loaded
    active = true
    reload()
  })

  /** Schedule → the Schedules screen; note → that note. Both live in the main window. */
  function open(item: CalendarOverlayItem) {
    if (item.kind === 'note') {
      const opened = standalone ? openNotesFromPopout({ id: item.id }) : openNotes(router, { id: item.id })
      opened.catch(e => console.warn('[calendarOverlay] could not open the note', e))
      return
    }
    if (standalone) {
      emitEvent(CALENDAR_WINDOW_OPEN_ROUTE, { path: '/schedules' } satisfies CalendarWindowOpenRoute)
        .catch(e => console.warn('[calendarOverlay] could not open Schedules', e))
      return
    }
    router.push('/schedules').catch(e => console.warn('[calendarOverlay] could not open Schedules', e))
  }

  return { items, open }
}
