// The "accept old controller pages" switch in Settings → Devices: whether
// password logins still take the PBKDF2 salt every Host shared before each one
// got its own. Pure so it can be unit-tested.

/** Mirrors `login::LEGACY_SETTING` (`"true"` = on, anything else or no row = off;
 * local-only by its `remote_` prefix). */
export const LEGACY_SALT_SETTING = 'remote_login_legacy_salt'

/** The `RemoteStatus` fields the switch reads (see stores/remoteControl.ts). */
export interface LegacySaltStatus {
  has_login_salt: boolean
  login_legacy_salt: boolean
}

/**
 * `checked` = the legacy salt is accepted. Until this Host has its own salt
 * (made on the first login offer) the Host ignores the switch — turning the
 * legacy salt off would refuse every password — so it shows on and is disabled.
 */
export function legacySaltSwitch(s: LegacySaltStatus | null | undefined): { checked: boolean; disabled: boolean } {
  if (!s?.has_login_salt) return { checked: true, disabled: true }
  return { checked: s.login_legacy_salt, disabled: false }
}
