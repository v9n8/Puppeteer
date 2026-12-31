// Which state the Remote control screen (views/RemoteView.vue) shows, its status chip
// and its tabs, from the `remote_status` snapshot. Pure so it can be unit-tested.
import type { RemoteTone } from './remoteIndicator.ts'

/** loading → intro (A) → setup (B) → pair (C) → active (D). */
export type RemoteScreen = 'loading' | 'intro' | 'setup' | 'pair' | 'active'

/** The `RemoteStatus` fields the screen reads (see stores/remoteControl.ts). */
export interface RemoteScreenStatus {
  relay_url: string
  has_auth_token: boolean
  enabled: boolean
  session_authenticated: boolean
  session_idle_expires_at: number | null
}

/** A relay URL and its token are saved: the agent has somewhere to dial. */
export function isConfigured(s: RemoteScreenStatus): boolean {
  return s.relay_url.trim() !== '' && s.has_auth_token
}

/**
 * A phone is signed in, or may come back without a code. The stored credential is
 * dropped only when the agent next starts, so a past expiry can linger while it is
 * off: that phone needs a code anyway and does not count.
 */
export function hasLivePairing(s: RemoteScreenStatus, nowSecs: number): boolean {
  return s.session_authenticated || (s.session_idle_expires_at !== null && s.session_idle_expires_at > nowSecs)
}

export function remoteScreen(input: {
  status: RemoteScreenStatus | null
  setupStep: number | null
  nowSecs: number
}): { screen: RemoteScreen; paused: boolean } {
  const { status, setupStep, nowSecs } = input
  // Not loaded yet: never flash the intro at a user who has set it up.
  if (!status) return { screen: 'loading', paused: false }
  // Setup runs until it is finished or left, so saving step 1 does not jump to pairing.
  if (setupStep !== null) return { screen: 'setup', paused: false }
  if (!isConfigured(status)) return { screen: 'intro', paused: false }
  return { screen: hasLivePairing(status, nowSecs) ? 'active' : 'pair', paused: !status.enabled }
}

export type ChipTone = 'neutral' | 'error' | 'warning' | 'success'

/** The header chip: a text key (the state in words) and its colour. */
export function remoteChip(tone: RemoteTone, reconnecting: boolean): { key: string; tone: ChipTone } {
  switch (tone) {
    case 'error':
      return { key: 'remote.page.chip.notRunning', tone: 'error' }
    case 'offline':
      return { key: reconnecting ? 'remote.page.chip.relayLost' : 'remote.page.chip.connecting', tone: 'warning' }
    case 'online':
      return { key: 'remote.page.chip.connected', tone: 'success' }
    case 'phone':
      return { key: 'remote.page.chip.phone', tone: 'success' }
    default:
      return { key: 'remote.page.chip.paused', tone: 'neutral' }
  }
}

export type RemoteTab = 'overview' | 'activity' | 'settings'

export function remoteTabFromQuery(value: unknown): RemoteTab {
  return value === 'activity' || value === 'settings' ? value : 'overview'
}

/** Overview is the default, so it keeps no `?tab=`. */
export function remoteTabQuery(tab: RemoteTab): Record<string, string> {
  return tab === 'overview' ? {} : { tab }
}

/** The run the phone is looking at, else the one its link was made for. */
export function controlledRunId(s: { focus_run_id: string | null; bound_run_id: string | null }): string | null {
  return s.focus_run_id ?? s.bound_run_id
}

/** `wss://relay.example.com:8443/ws` → `relay.example.com:8443`; anything unparsable as typed. */
export function relayHost(url: string): string {
  try {
    return new URL(url.trim()).host || url.trim()
  } catch {
    return url.trim()
  }
}
