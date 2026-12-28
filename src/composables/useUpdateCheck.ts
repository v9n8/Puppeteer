// The app-update state of this window, shared by the update dialog
// (components/UpdateDialog.vue, main window) and the Settings › About "Updates"
// card. The truth lives in the backend (`UpdateFlow`): this module mirrors it,
// takes every change from the `update:state` event and from the answers of the
// update commands, and keeps only a snapshot newer by `seq` than the one it holds.
import { ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { i18n } from '@/i18n'
import { invoke } from '@/lib/tauri'
import { acceptState } from '@/lib/updatePopup'
import { INITIAL_STATE, UPDATE_STATE_EVENT, describeUpdateError, isUpdateInProgress, parseUpdateState, startNotice, type UpdateState } from '@/lib/updateStatus'
import { useToast } from '@/composables/useToast'

const state = ref<UpdateState>(INITIAL_STATE)
const lastCheckedAt = ref<number | null>(null)
const checking = ref(false)
/** The last `check_update` threw (offline, no manifest yet); the card says why. */
const checkError = ref<string | null>(null)
/** A start / install / restart command of this window is running (its answer can be slow: the quit question waits for the user). */
const working = ref(false)
/**
 * What the user closed the update dialog for in this app run (lib/updatePopup `remindKey`).
 * Here, not in the dialog, which unmounts when `app.auto_update` is turned off and on: a
 * remount must not bring the same popup back. Memory only, so the next launch offers it again.
 */
const reminded = new Set<string>()

function remind(key: string) {
  reminded.add(key)
}

function accept(raw: unknown): UpdateState | null {
  const next = parseUpdateState(raw)
  if (next) state.value = acceptState(state.value, next)
  else console.warn('update: unreadable state', raw)
  return next
}

let started: Promise<void> | null = null

/** Listens first, then reads the current state, so a change in between is not missed. Once per window. */
function init(): Promise<void> {
  started ??= (async () => {
    try {
      await listen(UPDATE_STATE_EVENT, (e) => accept(e.payload))
    } catch (e) {
      // Outside the Tauri shell (browser dev) this is expected; inside it the window misses `update:state`.
      console.warn('update: listen failed', e)
    }
    try {
      accept(await invoke('get_update_state'))
    } catch (e) {
      console.warn('get_update_state failed', e)
    }
  })()
  return started
}

/** Asks the backend; never throws: a failure is `checkError`. While an update is under way the backend answers with its state, no network. */
async function check(): Promise<void> {
  if (checking.value) return
  checking.value = true
  try {
    accept(await invoke('check_update'))
    checkError.value = null
  } catch (e) {
    // Offline, or the release has no manifest yet: the dialog stays quiet, the card shows it.
    console.warn('check_update failed', e)
    checkError.value = describeUpdateError(String(e), i18n.global.t)
  } finally {
    lastCheckedAt.value = Date.now()
    checking.value = false
  }
}

/** Runs one update command and takes its answer, which it returns; a refusal is a toast (another window's start is not one: its state arrives by event). */
async function run(command: string, args?: Record<string, unknown>): Promise<UpdateState | null> {
  if (working.value) return null
  working.value = true
  try {
    return accept(await invoke(command, args))
  } catch (e) {
    const message = String(e)
    console.warn(`${command} failed`, e)
    if (!isUpdateInProgress(message)) {
      useToast().toast.error(i18n.global.t('update.failed', { error: describeUpdateError(message, i18n.global.t) }))
    }
    return null
  } finally {
    working.value = false
  }
}

/** Downloads the offered version, the one the user saw; says so when the re-check at click time found nothing to download. */
async function start(version: string): Promise<void> {
  const answer = await run('start_update', { version })
  const notice = answer && startNotice(answer, version, i18n.global.t)
  if (notice) useToast().toast.info(notice, 4000)
}

/** Windows: runs the installer on the downloaded package, after the quit question. */
async function installStaged(): Promise<void> {
  await run('install_staged_update')
}

/** macOS and Linux: restarts into the installed version, after the quit question. */
async function restart(): Promise<void> {
  await run('restart_after_update')
}

/** After an error: the step that failed again (the install of a staged package, else the download). */
function retry(): Promise<void> {
  const s = state.value
  if (s.phase !== 'error') return Promise.resolve()
  if (s.staged) return installStaged()
  return s.version ? start(s.version) : check()
}

/** Stores `version` as skipped on this machine; the backend's next state carries `skipped`. */
async function skip(version: string): Promise<void> {
  try {
    await invoke('skip_update_version', { version })
  } catch (e) {
    console.warn('skip_update_version failed', e)
    useToast().toast.error(i18n.global.t('update.failed', { error: describeUpdateError(String(e), i18n.global.t) }))
  }
}

export function useUpdateCheck() {
  return { state, lastCheckedAt, checking, checkError, working, reminded, remind, init, check, start, installStaged, restart, retry, skip }
}
