<script setup lang="ts">
import { onBeforeUnmount, onMounted, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { isPermissionGranted, requestPermission } from '@tauri-apps/plugin-notification'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useFeaturesStore } from '@/stores/features'
import { ITEM_CHANGED } from '@/lib/itemWindow'
import { SECRET_VAULT_EVENT } from '@/lib/secretVault'
import { openNotes } from '@/lib/secretNotesWindow'
import {
  MAX_TIMER_MS, REMINDER_OFF, nextTimerDelay, parseLeadSetting, planReminders, reminderText, type ReminderWords,
} from '@/lib/noteReminders'
import {
  NOTE_REMINDER_CLICKED, noteReminderFire, noteReminderLockedFire, noteRemindersList, type NoteReminderClicked,
} from '@/lib/noteRemindersApi'

/**
 * Headless note deadline reminder scheduler of the main window (one per app, so a
 * detached Notes window never doubles a notification). Renders nothing. It lists
 * the notes with a deadline, fires the due ones through the backend (which
 * re-checks and marks each deadline once) and sleeps with one timer until the
 * next reminder time, at most MAX_TIMER_MS. It plans again when a note changes,
 * the vault changes, the window gains focus (an agent may have edited a note
 * through MCP, which sends no event) or the lead time changes. Mounted only while
 * Notes is on and the reminder lead is not Off (App.vue), so Off stops every
 * reminder, the locked-vault notice included.
 */

const LEAD_KEY = 'notes.reminder_lead_minutes'

const { t } = useI18n()
const router = useRouter()
const appSettings = useAppSettingsStore()
const features = useFeaturesStore()

let timer: ReturnType<typeof setTimeout> | null = null
let permissionGranted = false
let unmounted = false
let running = false
let again = false
const unlisten: UnlistenFn[] = []

function words(): ReminderWords {
  return {
    today: t('common.date.today'),
    tomorrow: t('calendar.view.tomorrow'),
    noteDue: t('noteReminders.noteDue'),
    secretNoteDue: t('noteReminders.secretNoteDue'),
  }
}

function clearTimer() {
  if (timer) clearTimeout(timer)
  timer = null
}

/** Whether the OS lets us notify now; never asks (the one request is at mount). */
async function permissionNow(): Promise<boolean> {
  try {
    return await isPermissionGranted()
  } catch {
    return false
  }
}

/** Plan with fresh data; calls made while one runs collapse into one more pass. */
async function refresh() {
  if (running) {
    again = true
    return
  }
  running = true
  try {
    do {
      again = false
      await plan()
    } while (again && !unmounted)
  } finally {
    running = false
  }
}

/** Off or unmount may land during any await of a pass; checked again before each fire. */
function stopped(): boolean {
  return unmounted || parseLeadSetting(appSettings.settings?.[LEAD_KEY]) === REMINDER_OFF
}

async function plan() {
  clearTimer()
  if (unmounted) return
  let sources
  try {
    sources = await noteRemindersList()
  } catch (e) {
    console.warn('[NoteReminder] list failed', e)
    timer = setTimeout(() => void refresh(), MAX_TIMER_MS)
    return
  }
  const lead = parseLeadSetting(appSettings.settings?.[LEAD_KEY])
  // Off unmounts this component (App.vue); a pass that was already waiting on the list must not fire either.
  if (unmounted || lead === REMINDER_OFF) return
  const now = new Date()
  const due = planReminders(sources, lead, now, true)
  // Read before every batch: without permission nothing is fired, so nothing is marked, and a
  // grant or revoke made after mount (System Settings) counts from the next pass, no restart.
  permissionGranted = await permissionNow()
  if (stopped()) return
  if (permissionGranted) {
    if (features.isOn('productivity.secret_vault')) {
      try {
        await noteReminderLockedFire(t('noteReminders.secretNoteDue'), t('noteReminders.secretLockedBody'))
      } catch (e) {
        // `stale`: the vault was unlocked, nothing waits or it was already said this start.
        if (String(e) !== 'stale') console.warn('[NoteReminder] locked reminder failed', e)
      }
    }
    for (const s of due.fireNow) {
      if (stopped()) return
      const { heading, deadline } = reminderText(s, words(), now)
      try {
        await noteReminderFire(s, heading, deadline)
      } catch (e) {
        // `stale`: the note changed since the list; the next pass sees it as it is now.
        // `notify_failed`: not marked, so the next pass tries again.
        if (String(e) !== 'stale') console.warn('[NoteReminder] fire failed', e)
      }
    }
  }
  if (!unmounted) timer = setTimeout(() => void refresh(), nextTimerDelay(due, now))
}

/**
 * Where a clicked reminder lands: the note on the Notes screen; a secret one in scope Secret (behind
 * the gate). A public deadline reminder's id is its handle: the vault pane resolves it after unlock.
 */
async function openRemindedNote({ kind, id }: NoteReminderClicked) {
  await openNotes(router, kind === 'note' ? { id } : { scope: 'secret', id })
}

async function listenTo(event: string, handler: (payload: unknown) => void) {
  try {
    const off = await listen(event, (e) => handler(e.payload))
    if (unmounted) off()
    else unlisten.push(off)
  } catch {
    /* no event bridge: the timer still runs */
  }
}

onMounted(async () => {
  try {
    permissionGranted = await isPermissionGranted()
    if (!permissionGranted) permissionGranted = (await requestPermission()) === 'granted'
  } catch {
    permissionGranted = false
  }
  await listenTo(NOTE_REMINDER_CLICKED, (payload) => {
    const p = payload as NoteReminderClicked | null
    if (!p?.id) return
    openRemindedNote(p).catch((e) => console.error('[NoteReminder] cannot open the note', e))
  })
  await listenTo(ITEM_CHANGED, (payload) => {
    const kind = (payload as { kind?: string } | null)?.kind
    if (!kind || kind === 'note') void refresh()
  })
  await listenTo(SECRET_VAULT_EVENT, () => void refresh())
  try {
    const off = await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
      if (focused) void refresh()
    })
    if (unmounted) off()
    else unlisten.push(off)
  } catch {
    /* not in a Tauri window */
  }
  await refresh()
})

onBeforeUnmount(() => {
  unmounted = true
  clearTimer()
  for (const off of unlisten.splice(0)) off()
})

watch(() => appSettings.settings?.[LEAD_KEY], () => void refresh())
// Secret rows come and go with the vault switch.
watch(() => features.isOn('productivity.secret_vault'), () => void refresh())
</script>

<template>
  <span hidden aria-hidden="true" />
</template>
