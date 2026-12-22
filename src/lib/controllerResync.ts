// What the phone controller does after every accepted gate. The Host resets its
// subscriptions to the link's run each time (first pairing and every reconnect),
// so a phone showing another run must re-open it or its screen stops streaming,
// and must let go of the link's run or the Host counts its turns as watched.

export interface ReauthInput {
  /** The run on screen, or null on the browser / Inbox. */
  activeRunId: string | null
  linkRunId: string
  /** True only for the first gate of a link just scanned. */
  landOnLinkRun: boolean
}

export interface ReauthPlan {
  /** Put this run on screen (no command: the gate already subscribed it). */
  show: string | null
  /** Ask the Host to open this run again. */
  reopen: string | null
  /** Ask the Host to stop sending this run. */
  release: string | null
}

export function planReauth({ activeRunId, linkRunId, landOnLinkRun }: ReauthInput): ReauthPlan {
  if (!activeRunId) {
    return landOnLinkRun
      ? { show: linkRunId, reopen: null, release: null }
      : { show: null, reopen: null, release: linkRunId }
  }
  if (activeRunId === linkRunId) return { show: null, reopen: null, release: null }
  return { show: null, reopen: activeRunId, release: linkRunId }
}

/** The run to re-pull after a gap in the live stream: the one on screen, else
 * the link's run. */
export function gapBackfillRun(activeRunId: string | null, linkRunId: string): string {
  return activeRunId ?? linkRunId
}
