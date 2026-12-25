// What the "Hooks off" chip's popup says (components/sessions/SessionHooksOffChip):
// for the full or the partial notice (lib/hooksOffNotice), what is off, why and
// what still runs, the setting's state, and the Settings row its button opens.
// Kept free of Vue / Tauri / `@/` imports for `node --test`.
import type { HooksNoticeKind } from './hooksOffNotice'
import { settingsLocation, type SettingsLocation, type SettingsPlace } from './settingsSections.ts'

/** Search-id of the "Block my own hooks in Claude sessions" row (Settings › New sessions). */
export const BLOCK_USER_HOOKS_ROW = 'ai-blockUserHooks'

const P = 'run.infoBar.hooksOff'

/** `claude_block_user_hooks`: only "false" runs the user's hooks, as the backend reads it. */
export function userHooksBlocked(value?: string | null): boolean {
  return value?.trim() !== 'false'
}

/** The popup's three lines: what is off, why, what still runs. */
export function hooksOffPanelKeys(kind: HooksNoticeKind): string[] {
  return ['what', 'why', 'runs'].map((line) => `${P}.${kind}.${line}`)
}

export function hooksOffStateKey(blocked: boolean): string {
  return `${P}.${blocked ? 'stateBlocked' : 'stateAllowed'}`
}

export function hooksOffSettingsPlace(): SettingsPlace {
  return { section: 'ai', row: BLOCK_USER_HOOKS_ROW }
}

/** The route the popup's button opens. `at` (`now`, never read back by `settingsPlaceFromRoute`)
 *  makes each open a new navigation: the route Settings already shows again would be a duplicate
 *  one, and the row would not light a second time. */
export function hooksOffSettingsLocation(now: number): SettingsLocation {
  return settingsLocation(hooksOffSettingsPlace(), { at: String(now) })
}

/** The setting is read at spawn, so a saved change shows in the notice only from the next turn:
 *  the full notice means blocked, the partial one allowed. */
export function hooksOffStatePending(kind: HooksNoticeKind, blocked: boolean): boolean {
  return (kind === 'full') !== blocked
}
