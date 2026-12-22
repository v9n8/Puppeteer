// The "keep the computer awake while Remote Control is on" switch in Settings →
// Devices → Remote Control. Per machine: not in a settings backup, not shown to a
// paired phone.

/** Mirrors `remote::KEY_KEEP_AWAKE` (`"true"` = on, anything else or no row = off). */
export const KEEP_AWAKE_SETTING = 'remote_keep_awake'
