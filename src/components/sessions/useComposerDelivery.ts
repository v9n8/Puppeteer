// Hands one message, already confirmed against the budget and echoed in the
// timeline, to its run: a steer into the turn in flight, else a follow-up turn
// (resuming a session that ended). Split out of useRunComposer's sendMessage.
//
// A steer can find no turn left to join: the turn ended while the budget
// dialog was open, or before the backend got the steer. The backend says so
// (`steer_run`: no_turn / ended) without writing it, and the message goes out
// here as the follow-up it would have been had the user pressed Send. One the
// engine refused comes back as 'returned', for the caller to give it back.
import type { Ref } from 'vue'
import { quoteInput, type DraftQuote } from '@/lib/quote'
import type { SteerAck } from '@/lib/steerReturn'
import type { ImageAttachment, StreamEntry } from '@/lib/streamEvents'
import type { QueuedPicks } from '@/lib/queuedPicks'

/** How long a session the backend reports ended may take to tell this window it is done. */
const ENDED_WAIT_MS = 10_000

export interface ComposerDeliveryDeps {
  live: {
    get(runId: string): { status: string; entries: StreamEntry[] } | undefined
    onDone(runId: string, cb: (status: string) => void): () => void
    noteTurnSent(runId: string): void
    replaceEntries(runId: string, entries: StreamEntry[]): void
  }
  currentRunId: Ref<string | null>
  runsStore: {
    steerRun(
      runId: string, content: string, images?: ImageAttachment[], override?: boolean, steerId?: string,
      quotes?: { set: string; items: ReturnType<typeof quoteInput>[] },
    ): Promise<SteerAck>
    sendUserMessage(
      runId: string, content: string, images?: ImageAttachment[], override?: boolean,
      quotes?: { set: string; items: ReturnType<typeof quoteInput>[] },
    ): Promise<number | null>
  }
  noteSentQuotes(runId: string, quoteSet: string, quotes: readonly DraftQuote[]): void
  loadQuotes(runId: string): unknown
  /** Bring the ended session back, ready for the follow-up: with `picks` when given, else this composer's. */
  resume(runId: string, prompt: string, runEngine: string, override: boolean, picks?: QueuedPicks): Promise<void>
}

/** One message on its way out, whether typed in the composer or taken from the queue. */
export interface OutgoingMessage {
  text: string
  images: ImageAttachment[]
  filePaths: string[]
  /** Sent ahead of the text as blockquotes, and saved as cards (UX-29). */
  quotes: DraftQuote[]
  /** Side chat chips: their block is built at send (SE-46). */
  sideChats?: string[]
  /** Set when it goes as a steer: the name its held copy keeps (`withdrawLateSteer`). */
  steerId?: string
}

export interface Delivery {
  prompt: string
  images: ImageAttachment[]
  quotes: DraftQuote[]
  /** The confirmed budget override; carried to a fallback follow-up, never asked again. */
  override: boolean
  steer: boolean
  /** Names the steer, so a late delivery finds its held copy (`withdrawLateSteer`). */
  steerId?: string
  /** Whether the run was live, read once the budget was confirmed. */
  running: boolean
  /** The message's echo in the live timeline. */
  sent: StreamEntry
  runEngine: string
  /** A queued message's stored picks (UX-172): its resume uses them, not the composer's. */
  picks?: QueuedPicks
}

export function useComposerDelivery(deps: ComposerDeliveryDeps) {
  const { live, runsStore } = deps

  // Resolves once the run's live status left `running` (its `run:done` came),
  // or after `limit`: a resume is refused while the old session is registered,
  // and a late `run:done` must not land on the resumed one.
  function untilNotRunning(runId: string, limit: number): Promise<void> {
    if (live.get(runId)?.status !== 'running') return Promise.resolve()
    return new Promise((resolve) => {
      let stop = () => {}
      const timer = setTimeout(finish, limit)
      stop = live.onDone(runId, finish)
      function finish() {
        clearTimeout(timer)
        stop()
        resolve()
      }
    })
  }

  // Nothing was logged for a message that comes back, so its echo goes too:
  // the timeline then matches what a reload shows.
  function dropEcho(runId: string, sent: StreamEntry) {
    const s = live.get(runId)
    if (s) live.replaceEntries(runId, s.entries.filter((e) => e !== sent))
  }

  // Errors propagate: the caller reports "Send failed" and keeps the message.
  async function deliver(id: string, msg: Delivery): Promise<'sent' | 'returned'> {
    const { prompt, images, quotes, override, sent } = msg
    let running = msg.running
    // One set per message, minted before it goes out: its cards show at once, a
    // steer carries it to the backend, and a follow-up after a declined steer
    // persists it (a declined steer saved nothing under it).
    const quoteSet = quotes.length ? crypto.randomUUID() : null
    const items = quoteSet ? { set: quoteSet, items: quotes.map(quoteInput) } : undefined
    if (quoteSet && sent.kind === 'user') {
      sent.quoteSet = quoteSet
      deps.noteSentQuotes(id, quoteSet, quotes)
    }
    // Nothing was logged for a message that comes back: its echo and cards go.
    const giveBack = () => {
      dropEcho(id, sent)
      if (quoteSet) void deps.loadQuotes(id)
      return 'returned' as const
    }
    if (msg.steer && running) {
      if (sent.kind === 'user' && msg.steerId) sent.steerId = msg.steerId
      // No turn of its own, so no turn number and no "Rewind to here".
      const ack = await runsStore.steerRun(id, prompt, images, override, msg.steerId, items)
      if (ack.outcome === 'steered') {
        if (sent.kind === 'user') {
          if (ack.steerId) sent.steerId = ack.steerId
          // The set its log record names; none when the quotes were not saved:
          // the text with its blockquote stays readable. Once the record's echo
          // merged, it is the truth (it drops the set itself when it names none).
          if (ack.quoteSet) sent.quoteSet = ack.quoteSet
          else if (sent.echoPending) delete sent.quoteSet
        }
        if (quoteSet) void deps.loadQuotes(id)
        return 'sent'
      }
      // Never replayed as a turn of its own behind the user's back.
      if (ack.outcome === 'refused') {
        // The record of a steer accepted at the timeout may have merged already:
        // the engine took it, so it is delivered and its entry stays. Giving the
        // draft back would requeue it after the late-steer event withdrew its copy.
        if (sent.kind === 'user' && !sent.echoPending) {
          if (quoteSet) void deps.loadQuotes(id)
          return 'sent'
        }
        return giveBack()
      }
      if (ack.outcome === 'ended') {
        await untilNotRunning(id, ENDED_WAIT_MS)
        // A resume takes this composer's picks, which belong to the run now on screen.
        if (deps.currentRunId.value !== id) return giveBack()
        running = false
      }
      // It goes on as a follow-up, which is matched by its text, not a steer id.
      if (sent.kind === 'user') delete sent.steerId
    }
    if (!running) {
      // A refused resume (a model no longer offered, a changed selection) sent
      // nothing: drop the echo, so the caller gives the message back.
      await deps.resume(id, prompt, msg.runEngine, override, msg.picks).catch((e) => {
        dropEcho(id, sent)
        throw e
      })
    }
    const turn = await runsStore.sendUserMessage(id, prompt, images, override, items)
    if (running) live.noteTurnSent(id)
    // The turn it was logged under: "Rewind to here" finds it by this.
    if (turn !== null && sent.kind === 'user') sent.turn = turn
    if (quoteSet) void deps.loadQuotes(id)
    return 'sent'
  }

  return { deliver }
}
