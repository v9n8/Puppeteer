// When the update dialog opens and what it shows and offers, as pure functions
// (tested in __tests__/updatePopup.test.mjs). The dialog itself is
// components/UpdateDialog.vue, mounted in the main window only.
import type { UpdateState } from './updateStatus.ts'

/** The dialog is one thing in six states of the backend: offer, progress, finish, error. */
export type DialogMode = 'offer' | 'downloading' | 'installing' | 'downloaded' | 'installed' | 'error'

/** The mode of a backend state, or null when there is nothing to show (idle, up to date, unsupported). */
export function dialogMode(s: UpdateState): DialogMode | null {
  switch (s.phase) {
    case 'available':
      return 'offer'
    case 'downloading':
      return 'downloading'
    case 'installing':
      return 'installing'
    case 'downloaded':
      return 'downloaded'
    case 'installed_pending_restart':
      return 'installed'
    case 'error':
      return 'error'
    default:
      return null
  }
}

/** The version the state is about, for the "Remind me later" memory. */
export function stateVersion(s: UpdateState): string | null {
  return 'version' in s ? s.version : null
}

/**
 * What a close is remembered as, for this app run only: the offer of a version, or
 * its "Downloaded" / "Installed" popup. Kept apart, so "Remind me later" on the
 * offer does not hide the finish popup of the same version. Closing the dialog in
 * progress or error counts as closing the offer (the offer must not come back at
 * the next check). Null for a state with no version.
 */
export function remindKey(s: UpdateState): string | null {
  const version = stateVersion(s)
  if (version === null) return null
  if (s.phase === 'downloaded') return `downloaded:${version}`
  if (s.phase === 'installed_pending_restart') return `installed:${version}`
  return `offer:${version}`
}

export interface AutoOpenInput {
  state: UpdateState
  /** `remindKey`s the user closed the dialog for in this app run. */
  reminded: ReadonlySet<string>
  dialogOpen: boolean
  /** Another dialog (the quit question, a confirm) is open: the dialog waits behind it. */
  modalOpen: boolean
}

/**
 * A new offer and the finish of an update ("Downloaded" on Windows, "Installed"
 * elsewhere) open the dialog by themselves, even when it was closed during the
 * download or the update was started in Settings. Not a skipped version, not
 * what the user closed it for in this run, not while it is open or behind another
 * dialog. Progress and errors never open it: an error after a click shows in the
 * dialog if it is open, else in Settings.
 */
export function shouldAutoOpen(i: AutoOpenInput): boolean {
  const s = i.state
  const mode = dialogMode(s)
  if (mode !== 'offer' && mode !== 'downloaded' && mode !== 'installed') return false
  if (s.phase === 'available' && s.skipped) return false
  const key = remindKey(s)
  return key !== null && !i.reminded.has(key) && !i.dialogOpen && !i.modalOpen
}

/** The state to keep: the newer by `seq`, so a late event never undoes a later answer. */
export function acceptState(current: UpdateState, incoming: UpdateState): UpdateState {
  return incoming.seq > current.seq ? incoming : current
}

export type DialogButtonId = 'update' | 'remind' | 'skip' | 'install_reopen' | 'restart' | 'later' | 'retry'

export interface DialogButton {
  id: DialogButtonId
  /** The button that takes the focus first and the Return key. */
  primary: boolean
  disabled: boolean
  /** Shown as "working" (the update is under way). */
  busy: boolean
}

/**
 * The footer, left to right. While the update runs (or a command of this window is
 * in flight) every button is disabled, so nothing is started twice; Esc and the
 * close control still close the dialog, and the update goes on in the backend.
 */
export function dialogButtons(mode: DialogMode, working: boolean): DialogButton[] {
  const progress = mode === 'downloading' || mode === 'installing'
  const disabled = progress || working
  const b = (id: DialogButtonId, primary = false): DialogButton => ({ id, primary, disabled, busy: progress && primary })
  switch (mode) {
    case 'offer':
    case 'downloading':
    case 'installing':
      return [b('skip'), b('remind'), b('update', true)]
    case 'downloaded':
      return [b('later'), b('install_reopen', true)]
    case 'installed':
      return [b('later'), b('restart', true)]
    case 'error':
      return [b('later'), b('retry', true)]
  }
}

/** The element Tab or Shift+Tab lands on, wrapping round; `current` is -1 when focus is outside the list. */
export function nextFocusIndex(current: number, count: number, backwards: boolean): number {
  if (count <= 0) return -1
  if (current < 0 || current >= count) return backwards ? count - 1 : 0
  return (current + (backwards ? -1 : 1) + count) % count
}
