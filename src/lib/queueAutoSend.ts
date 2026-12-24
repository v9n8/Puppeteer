// The main window sends a run's queued message by itself when a turn ended well
// and no composer shows the run (UX-172). The rules: what is sent and when,
// what is held, what the user is told. The stores, the IPC and the delivery
// come in as deps (composables/useQueueAutoSend), so node --test loads this
// file as is: relative imports only.
//
// The composer showing the run (the main window on it, or its session pop-out)
// sends as before; this only takes over when none does. Both take the head in
// one synchronous step on the same due mark, so it goes out once. A message
// queued before picks were stored is never sent here: its permission mode is
// unknown, and guessing one could loosen it. It waits for the composer.
import { isDueToSend, queuedOutgoing, type MessageQueue, type QueueHold, type QueuedMessage, type QueuedOutgoing } from './messageQueue.ts'
import { outgoingPrompt } from './outgoingPrompt.ts'
import type { QueuedPicks } from './queuedPicks.ts'

export interface BackgroundSend {
  message: QueuedOutgoing
  prompt: string
  /** The run's engine, which the stored picks were checked against. */
  engine: string
  picks: QueuedPicks
}

export interface QueueAutoSendDeps {
  queue: {
    get(runId: string): MessageQueue
    takeBackgroundDue(runId: string, end: { runEngine: string; overBudget: boolean }): {
      send: QueuedMessage | null
      outcome: 'none' | 'legacy' | 'engine' | 'budget' | 'send'
    }
    take(runId: string, id: string): QueuedMessage | null
    requeue(runId: string, item: QueuedMessage, hold: QueueHold | null): void
    markTurnEnd(runId: string, status: string): void
  }
  /** This window is the one that writes the run's composer state (no session pop-out has it). */
  ownsQueue(runId: string): Promise<boolean>
  /** A composer of this window shows the run: its own due watcher sends. */
  composerShowsRun(runId: string): boolean
  /** The engine the run is on now; throws when it can't be told. */
  runEngine(runId: string, projectId: string): Promise<string>
  budgetIsOver(engine: string, runId: string, projectId: string): Promise<boolean>
  readImage(path: string): Promise<string>
  isRunning(runId: string): boolean
  /** Resume the run with the stored picks and send the message; throws when it was not sent. */
  send(runId: string, projectId: string, out: BackgroundSend): Promise<void>
  sessionName(runId: string, projectId: string): string
  toastError(text: string): void
  t(key: string, params?: Record<string, unknown>): string
  /**
   * Blocks the prompt gets after the text (the PRs and sessions it names), as the
   * composer adds them; `runId` is the session sending, which it never references.
   */
  referenceBlocks?(projectId: string, text: string, runId: string): string[] | Promise<string[]>
}

export function createQueueAutoSend(deps: QueueAutoSendDeps) {
  const { queue, t } = deps

  /** A turn of `runId` ended (the main window heard it and marked the queue). */
  async function turnEnded(runId: string, projectId: string, status: string): Promise<void> {
    if (status !== 'done' || !isDueToSend(queue.get(runId), false)) return
    if (!(await deps.ownsQueue(runId)) || deps.composerShowsRun(runId)) return
    const head = queue.get(runId).items[0]
    if (!head?.picks) return // legacy: waits for the composer, its due mark kept
    let engine: string
    try {
      engine = await deps.runEngine(runId, projectId)
    } catch (e) {
      // Opened meanwhile: that composer sends with its own engine. Else the
      // head is taken off its due mark and held, so nothing sends past the hold.
      if (deps.composerShowsRun(runId) || !isDueToSend(queue.get(runId), false)) return
      const item = queue.take(runId, head.id)
      if (item) holdFailed(runId, projectId, item, e)
      return
    }
    const overBudget = await deps.budgetIsOver(engine, runId, projectId)
    if (deps.composerShowsRun(runId)) return // opened meanwhile: that composer sends
    const { send, outcome } = queue.takeBackgroundDue(runId, { runEngine: engine, overBudget })
    if (outcome === 'engine') deps.toastError(t('run.queueEngineChanged', { session: deps.sessionName(runId, projectId) }))
    if (send?.picks) await sendItem(runId, projectId, engine, send, send.picks)
  }

  async function sendItem(runId: string, projectId: string, engine: string, item: QueuedMessage, picks: QueuedPicks) {
    const { message, missing } = await queuedOutgoing(item, deps.readImage)
    if (!message) {
      // Only images whose files are gone: dropped, so this turn end sends the next one.
      if (missing) deps.toastError(t('run.queueImageOnlyDropped'))
      queue.markTurnEnd(runId, 'done')
      return turnEnded(runId, projectId, 'done')
    }
    // Read before the checks below, so no wait sits between them and the send.
    const refs = await deps.referenceBlocks?.(projectId, message.text, runId)
    // Another send (typed, remote, a conductor wake) already started the next
    // turn: this one waits for that turn to end.
    if (deps.isRunning(runId)) {
      queue.requeue(runId, item, null)
      return
    }
    // The session was opened while the images were read: its composer sends it.
    if (deps.composerShowsRun(runId)) {
      queue.requeue(runId, item, null)
      queue.markTurnEnd(runId, 'done')
      return
    }
    const prompt = outgoingPrompt(message, t('run.attachFileLabel'), refs)
    try {
      await deps.send(runId, projectId, { message, prompt, engine, picks })
    } catch (e) {
      holdFailed(runId, projectId, item, e)
      return
    }
    if (missing) deps.toastError(t('run.queueImageMissing'))
  }

  function holdFailed(runId: string, projectId: string, item: QueuedMessage, e: unknown) {
    queue.requeue(runId, item, 'failed')
    deps.toastError(t('run.queueAutoSendFailed', { session: deps.sessionName(runId, projectId), error: String(e) }))
  }

  return { turnEnded }
}
