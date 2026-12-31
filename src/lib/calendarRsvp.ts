// Pure helpers for answering invitations on the Calendar screen and for the
// "hide events I declined" switch (`calendar.hide_declined`). Free of Vue / `@/`
// imports so `node --test` can load it.

export const HIDE_DECLINED_SETTING = 'calendar.hide_declined'

export type RsvpResponse = 'accepted' | 'tentative' | 'declined'

/** The answers the row offers, in the order drawn (yes, maybe, no). */
export const RSVP_RESPONSES: readonly RsvpResponse[] = ['accepted', 'tentative', 'declined']

/** The fields of an event (store `CalEvent`) these helpers read. */
export interface RsvpEvent {
  self_response: string | null
  attendees: { is_self: boolean; organizer: boolean }[]
}

/** The switch is on unless it was explicitly turned off ('0'). */
export function parseHideDeclined(raw: string | null | undefined): boolean {
  return raw !== '0'
}

export function isDeclined(ev: Pick<RsvpEvent, 'self_response'>): boolean {
  return ev.self_response === 'declined'
}

/** The events the grid shows: declined ones drop out while the switch is on. */
export function withoutDeclined<T extends Pick<RsvpEvent, 'self_response'>>(events: T[], hide: boolean): T[] {
  return hide ? events.filter(ev => !isDeclined(ev)) : events
}

/** The answer row shows when I am on the guest list, unless I am the organizer and nobody else is invited. */
export function showsRsvp(ev: RsvpEvent): boolean {
  if (ev.self_response === null) return false
  const own = ev.attendees.find(a => a.is_self)
  const othersInvited = ev.attendees.some(a => !a.is_self)
  return !(own?.organizer && !othersInvited)
}
