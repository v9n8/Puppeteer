import { defineStore } from 'pinia'
import { reactive } from 'vue'
import {
  dropDue as dropDueOf, dropLateWatch as dropLateWatchOf, editQueued, emptyQueue, enqueue as enqueueMessage, fireWatch as fireWatchOf,
  markTurnEnd as markTurnEndOf, onTurnEnd, removeQueued, requeue as requeueMessage, scheduleQueued, sendDue,
  setHeadWatch as setHeadWatchOf, setQueuedImages, takeBackgroundDue as takeBackgroundDueOf, takeQueued, unwatchQueued,
  withdrawLateSteer, type MessageQueue, type QueueHold,
  type QueuedDraft, type QueuedImage, type QueuedMessage, type TurnEnd,
} from '@/lib/messageQueue'
import { createQueueStorage, type QueueBackend } from '@/lib/messageQueueStorage'
import type { QueuedPicks } from '@/lib/queuedPicks'

/**
 * Messages queued while a turn runs (UX-25), keyed by SESSION (run id) like
 * chatDrafts, and mirrored to localStorage the same way so switching sessions
 * or reloading keeps them. The rules live in lib/messageQueue.
 *
 * Every webview has its own copy of this store over the one shared
 * localStorage (a session pop-out and the main window can show the same run).
 * Each change therefore reads the stored queues first and writes back from
 * there, so it never overwrites what the other window changed meanwhile, and a
 * `storage` event brings the other window's changes into the chips here. Which
 * window SENDS from a queue is the composer's call (useRunComposer: only the
 * window that takes the run's quotes, see lib/quoteAppend).
 *
 * While a write fails (quota exceeded), the run it changed lives in this
 * window's memory only (lib/messageQueueStorage): other windows don't see that
 * run's queue, and this window still follows theirs for every other run. Sync
 * of that run resumes with the next write that succeeds. Meanwhile:
 * - two windows changing that same run: the last successful write wins;
 * - if the other window is the one that sends from this run's queue, it never
 *   sees the message, so nothing is sent at turn end: the chip stays here
 *   until a write works again (or the user sends it from here).
 */
const STORAGE_KEY = 'puppeteer.messageQueues'

function newId(): string {
  return typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
    ? crypto.randomUUID()
    : `q-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`
}

/** localStorage, or (where even touching it throws) one that never saves. */
function localBackend(): QueueBackend {
  try {
    return localStorage
  } catch (e) {
    console.warn('[messageQueue] localStorage unavailable, queues are kept in memory only', e)
    return {
      getItem: () => null,
      setItem: () => { throw new Error('localStorage unavailable') },
    }
  }
}

export const useMessageQueueStore = defineStore('messageQueue', () => {
  const storage = createQueueStorage(localBackend(), STORAGE_KEY)
  const queues = reactive<Record<string, MessageQueue>>(storage.read() ?? {})

  function replaceAll(next: Record<string, MessageQueue>) {
    for (const k of Object.keys(queues)) if (!(k in next)) delete queues[k]
    Object.assign(queues, next)
  }

  window.addEventListener('storage', (e) => {
    if (e.key !== STORAGE_KEY) return
    const stored = storage.readMerged(queues)
    if (stored) replaceAll(stored)
  })

  /** The run's queue as stored now (this window's copy while its writes fail). */
  function fresh(runId: string): MessageQueue {
    const stored = storage.readMerged(queues)
    if (stored) replaceAll(stored)
    return queues[runId] ?? emptyQueue()
  }

  function write(runId: string, q: MessageQueue) {
    if (q.items.length) queues[runId] = q
    else if (runId in queues) delete queues[runId]
    else return
    storage.write({ ...queues }, runId)
  }

  function get(runId: string): MessageQueue {
    return queues[runId] ?? emptyQueue()
  }

  /** `picks`: the composer's, to send it with (UX-172); none makes a legacy item. */
  function enqueue(runId: string, draft: QueuedDraft, picks?: QueuedPicks | null) {
    if (runId) write(runId, enqueueMessage(fresh(runId), newId(), draft, picks))
  }

  function edit(runId: string, id: string, text: string) {
    write(runId, editQueued(fresh(runId), id, text))
  }

  function remove(runId: string, id: string) {
    write(runId, removeQueued(fresh(runId), id))
  }

  /** Take one message out to send it by hand. */
  function take(runId: string, id: string): QueuedMessage | null {
    const { queue, item } = takeQueued(fresh(runId), id)
    if (item) write(runId, queue)
    return item
  }

  /** Put a message that was not sent back at the head. */
  function requeue(runId: string, item: QueuedMessage, hold: QueueHold | null) {
    write(runId, requeueMessage(fresh(runId), item, hold))
  }

  function setImages(runId: string, id: string, images: QueuedImage[]) {
    const q = fresh(runId)
    const next = setQueuedImages(q, id, images)
    if (next !== q) write(runId, next)
  }

  /** A turn of the run ended: the message to send now, if any (already dequeued). */
  function turnEnded(runId: string, end: TurnEnd): QueuedMessage | null {
    const { queue, send } = onTurnEnd(fresh(runId), end)
    write(runId, queue)
    return send
  }

  /**
   * A turn of the run ended, heard by the main window for every run: mark the
   * queue due, or hold it. The window that shows the run sends (`takeDue`).
   */
  function markTurnEnd(runId: string, status: string) {
    const q = fresh(runId)
    const next = markTurnEndOf(q, status)
    if (next !== q) write(runId, next)
  }

  /** The run is shown again after a turn ended well: the message that turn end sends, once (already dequeued). */
  function takeDue(runId: string, overBudget: boolean): QueuedMessage | null {
    const q = fresh(runId)
    const { queue, send } = sendDue(q, overBudget)
    if (queue !== q) write(runId, queue)
    return send
  }

  /** A refused save of the chip edit that held this turn end spends it: nothing sends the head by itself. */
  function dropDue(runId: string) {
    change(runId, dropDueOf)
  }

  /**
   * No composer shows the run: the main window's take of the message a turn
   * end left due, in the same one step as `takeDue`, so only one of them gets
   * it (UX-172). `outcome` says why nothing was taken.
   */
  function takeBackgroundDue(runId: string, end: { runEngine: string; overBudget: boolean }) {
    const q = fresh(runId)
    const taken = takeBackgroundDueOf(q, end)
    if (taken.queue !== q) write(runId, taken.queue)
    return { send: taken.send, outcome: taken.outcome }
  }

  /**
   * A new launch of the app (not a reload): drop every due mark, so a session
   * restored on screen at launch sends nothing by itself. The main window calls
   * this in setup, before any composer reads the marks.
   */
  function clearDueMarks() {
    const stored = storage.readMerged(queues)
    if (stored) replaceAll(stored)
    for (const [runId, q] of Object.entries(queues)) if (q.due) write(runId, dropDueOf(q))
  }

  // ── Sent at the quota reset (SE-15): rules in lib/messageQueue ──────────
  /** "Send at" in the budget dialog: queued last, held, to go out at `at`. The new chip's id. */
  function schedule(runId: string, draft: QueuedDraft, picks: QueuedPicks | null, at: string): string {
    const id = newId()
    write(runId, scheduleQueued(fresh(runId), id, draft, picks, at))
    return id
  }

  function change(runId: string, next: (q: MessageQueue) => MessageQueue): boolean {
    const q = fresh(runId)
    const changed = next(q)
    if (changed !== q) write(runId, changed)
    return changed !== q
  }

  function unwatch(runId: string, id: string) {
    change(runId, (q) => unwatchQueued(q, id))
  }

  /** The reset worked out for the head `itemId`: `over` when its schedule ended and the user should hear it. */
  function setHeadWatch(runId: string, itemId: string, kind: 'new' | 'refused', at: string | null): 'over' | null {
    let tell: 'over' | null = null
    change(runId, (q) => {
      const r = setHeadWatchOf(q, itemId, kind, at)
      tell = r.tell
      return r.queue
    })
    return tell
  }

  /** The head's time came: marked due, once. True when it fired here. */
  function fireWatch(runId: string, itemId: string): boolean {
    return change(runId, (q) => fireWatchOf(q, itemId))
  }

  function dropLateWatch(runId: string, itemId: string): boolean {
    return change(runId, (q) => dropLateWatchOf(q, itemId))
  }

  /** The engine took steer `steerId` late: its held chip goes. True when one went. */
  function withdrawSteer(runId: string, steerId: string): boolean {
    const { queue, withdrawn } = withdrawLateSteer(fresh(runId), steerId)
    if (withdrawn) write(runId, queue)
    return withdrawn
  }

  return {
    queues, get, enqueue, edit, remove, take, requeue, setImages, turnEnded, markTurnEnd, takeDue, dropDue,
    takeBackgroundDue, clearDueMarks, withdrawSteer, schedule, unwatch, setHeadWatch, fireWatch, dropLateWatch,
  }
})
