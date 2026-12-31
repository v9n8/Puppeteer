/**
 * Events whose invitation answer is still being sent, by calendar and event id.
 * Module state, not the answer row's: the row unmounts whenever the panel shows no
 * event, and a row mounted again for the same event must still wait, or a second
 * answer goes out while the first is in flight.
 */
import { reactive } from 'vue'

const pending = reactive(new Set<string>())

export const rsvpKey = (ev: { calendar_id: string; id: string }): string => `${ev.calendar_id}|${ev.id}`

export function isRsvpPending(key: string): boolean {
  return pending.has(key)
}

/** Marks `key` in flight until `send` settles, on success and on error alike. */
export async function trackRsvp<T>(key: string, send: () => Promise<T>): Promise<T> {
  pending.add(key)
  try {
    return await send()
  } finally {
    pending.delete(key)
  }
}
