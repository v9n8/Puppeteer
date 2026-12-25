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
  /** What the gate frame asked for (unset: the link run's log). */
  gate?: GateAction
}

export interface ReauthPlan {
  /** Put this run on screen (no command: the gate already subscribed it). */
  show: string | null
  /** Ask the Host to open this run again. */
  reopen: string | null
  /** Ask the Host to stop sending this run. */
  release: string | null
}

export type GateAction = 'history' | 'list'

/** What the gate frame asks for. The link's run is replayed only when it will be on
 * screen (it is, or this first gate of a scanned link lands on it); otherwise only the
 * run list, so a reconnect replays at most the run on screen, which `planReauth` re-opens. */
export function gateAction({ activeRunId, linkRunId, landOnLinkRun }: ReauthInput): GateAction {
  return activeRunId === linkRunId || (!activeRunId && landOnLinkRun) ? 'history' : 'list'
}

export function planReauth({ activeRunId, linkRunId, landOnLinkRun, gate = 'history' }: ReauthInput): ReauthPlan {
  // A `list` gate replayed nothing, and an open_run tapped before the verdict went nowhere:
  // the link run, on screen by now, is opened here.
  const linkReopen = gate === 'list' ? linkRunId : null
  if (!activeRunId) {
    return landOnLinkRun
      ? { show: linkRunId, reopen: linkReopen, release: null }
      : { show: null, reopen: null, release: linkRunId }
  }
  if (activeRunId === linkRunId) return { show: null, reopen: linkReopen, release: null }
  return { show: null, reopen: activeRunId, release: linkRunId }
}

/** The run to re-pull after a gap in the live stream: the one on screen, else
 * the link's run. */
export function gapBackfillRun(activeRunId: string | null, linkRunId: string): string {
  return activeRunId ?? linkRunId
}
