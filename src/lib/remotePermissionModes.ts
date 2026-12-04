// The permission modes a paired device may pick. The Host refuses a run started
// or resumed from a phone / remote desktop in Bypass permissions or Don't ask
// (remote/permission_ceiling.rs), so the remote pickers do not offer them.
// Dependency-free like engineOptions.ts: the Controller imports it too.

import { markDefault } from './defaultMark.ts'
import { permissionModeOptions, type SelectOption } from './engineOptions.ts'

/** Mirrors `REFUSED` in remote/permission_ceiling.rs. */
export const REMOTE_REFUSED_PERMISSION_MODES = ['bypassPermissions', 'dontAsk'] as const

/** Whether a paired device may not launch with `mode`. */
export function isRemoteRefusedMode(mode: string | null | undefined): boolean {
  return (REMOTE_REFUSED_PERMISSION_MODES as readonly string[]).includes((mode ?? '').trim())
}

/** {@link permissionModeOptions} without the refused modes, in the same order. */
export function remotePermissionModeOptions(t: (key: string) => string): SelectOption[] {
  return permissionModeOptions(t).filter((o) => !isRemoteRefusedMode(o.value))
}

/**
 * The Controller's permission select. A run with no pick shows the Host's
 * default marked ★; an older Host that sends none keeps a "Default" row. A
 * refused default gets no row at all (it would launch in that mode), and
 * `blocked` tells the composer to say the current pick or default can only be
 * used at the Host.
 */
export function remotePermissionChoices(
  t: (key: string) => string,
  pick: string,
  hostDefault: string,
  defaultLabel: string,
): { options: (SelectOption & { isDefault?: boolean })[]; shown: string; blocked: boolean } {
  const allowed = remotePermissionModeOptions(t)
  const defaultAllowed = allowed.some((o) => o.value === hostDefault)
  const options = defaultAllowed
    ? markDefault(allowed, hostDefault)
    : isRemoteRefusedMode(hostDefault)
      ? allowed
      : [{ value: '', label: defaultLabel }, ...allowed]
  return {
    options,
    shown: pick || (defaultAllowed ? hostDefault : ''),
    blocked: isRemoteRefusedMode(pick) || (!pick && isRemoteRefusedMode(hostDefault)),
  }
}
