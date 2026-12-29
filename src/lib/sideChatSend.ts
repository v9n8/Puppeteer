// How one side chat message goes out (SE-55): into the live process when it
// waits on background tasks, else after a resume. The last task can end as the
// user presses Send: the backend then closes the process and refuses the
// message (`send.rs`, `stdin_writer.rs`). It goes out as the follow-up it would
// have been a moment later: once the run's end is heard, resume and send once.
// Free of Vue / `@/` imports so it can be unit-tested with `node --test`.

/** How long a run the backend reports ended may take to tell this window it is done. */
const ENDED_WAIT_MS = 10_000

/** The backend's answers to a message for a process that closed, or is closing, its input. */
const ENDED_ERRORS = ['run not active', 'run does not accept follow-up input', 'run is not accepting input']

export function sideSendFoundEnded(e: unknown): boolean {
  const text = typeof e === 'string' ? e : e instanceof Error ? e.message : ''
  return ENDED_ERRORS.includes(text) || text.startsWith('write stdin: ')
}

export interface SideSendSteps {
  /** The run's live status now. */
  status(): string
  setStatus(status: string): void
  /** Subscribe to the run's `run:done`; returns the unsubscribe. */
  onDone(cb: () => void): () => void
  /** Bring the ended run back for this message. */
  resume(): Promise<void>
  send(): Promise<unknown>
  noteTurnSent(): void
  /** Take the message's echo back out of the live copy: nothing was logged for it. */
  dropEcho(): void
}

/**
 * `entries` without the echo `sent`, and the panel's history mark (`liveMark`)
 * one back when the echo sat under it: else the shorter copy reads as rebuilt
 * and shows twice. Null when the echo is not there.
 */
export function sideWithoutEcho<T>(entries: readonly T[], sent: T, mark: number): { entries: T[]; mark: number } | null {
  const i = entries.indexOf(sent)
  if (i < 0) return null
  return { entries: entries.filter((x) => x !== sent), mark: i < mark ? mark - 1 : mark }
}

// Resolves once the run's live status left `running`, or after the limit: a
// resume is refused while the old session is registered.
function untilEnded(d: SideSendSteps): Promise<void> {
  if (d.status() !== 'running') return Promise.resolve()
  return new Promise((resolve) => {
    let stop = () => {}
    const timer = setTimeout(finish, ENDED_WAIT_MS)
    stop = d.onDone(finish)
    function finish() {
      clearTimeout(timer)
      stop()
      resolve()
    }
  })
}

/**
 * Sends one message whose echo is already in the live copy (`before`: the run's
 * status when Send was pressed). On a final failure it throws, with the echo
 * dropped and the status put back only where this send set `running`: put back
 * on a process already gone, `running` would show a turn no event ever ends.
 */
export async function sideSend(before: string, d: SideSendSteps): Promise<void> {
  let restore: string | null = null
  const resume = async (from: string) => {
    restore = from
    d.setStatus('running')
    await d.resume()
  }
  try {
    let live = before === 'running'
    if (!live) await resume(before)
    try {
      await d.send()
    } catch (e) {
      if (!live || !sideSendFoundEnded(e)) throw e
      await untilEnded(d)
      live = false
      await resume(d.status())
      await d.send()
    }
    if (live) d.noteTurnSent()
  } catch (e) {
    if (restore !== null) d.setStatus(restore)
    d.dropEcho()
    throw e
  }
}
