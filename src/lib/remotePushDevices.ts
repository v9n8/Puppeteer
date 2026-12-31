// What a push device row in Settings › Remote › Phone notifications says under its
// name (components/remote/RemotePushSettings.vue), from `remote_push_overview`.
// Pure so it can be unit-tested.

/** The status fields of a device in `remote_push_overview`. */
export interface PushDeviceStatusInput {
  last_error: string | null
  last_error_at: string | null
  removed_reason: string | null
  removed_at: string | null
}

export type PushDeviceRemovedKey = 'remote.push.removed.gone' | 'remote.push.removed.unauthorized'

/**
 * - `removed`: the Host removed it on its own (listed for a week, dimmed, no actions)
 * - `error`: the last send failed (`at` may be empty when the time is missing)
 * - `ok`: nothing to report
 */
export type PushDeviceLine =
  | { kind: 'removed'; key: PushDeviceRemovedKey }
  | { kind: 'error'; at: string; reason: string }
  | { kind: 'ok' }

/** A removal beats an error; an unknown removal reason (newer Host) reads as `gone`. */
export function pushDeviceLine(d: PushDeviceStatusInput): PushDeviceLine {
  if (d.removed_reason || d.removed_at) {
    const key = d.removed_reason === 'unauthorized' ? 'remote.push.removed.unauthorized' : 'remote.push.removed.gone'
    return { kind: 'removed', key }
  }
  if (d.last_error) return { kind: 'error', at: d.last_error_at ?? '', reason: d.last_error }
  return { kind: 'ok' }
}
