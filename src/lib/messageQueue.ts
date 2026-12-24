// Messages queued while a turn is running (UX-25): the pure state machine behind
// the composer's Queue button and the chips above it. The store
// (stores/messageQueue) keeps one queue per run and persists it; the composer
// sends what `onTurnEnd` hands back.
//
// A queued item is a snapshot of the composer draft at the moment it was queued
// (text, pasted images, attached files, structured quotes — UX-29). Its pasted
// images are saved to files first (`save_pasted_image`), so the persisted queue
// holds paths, not megabytes of base64 that overflow localStorage; they are read
// back when the message is sent.
import type { ChatDraft, DraftImage } from '@/stores/chatDrafts'
import { sanitizeDraftQuotes } from './quote.ts'
import { sanitizePicks, type QueuedPicks } from './queuedPicks.ts'

/**
 * A pasted image of a queued message: a file under the app's paste folder, or
 * inline base64 when saving it failed (and in queues stored before files).
 */
export type QueuedImage = { media_type: string; path: string } | DraftImage

export type QueuedDraft = Omit<ChatDraft, 'images'> & { images: QueuedImage[] }

export interface QueuedMessage {
  id: string
  draft: QueuedDraft
  /**
   * The steer this chip holds a copy of, once the engine refused it (or its
   * answer timed out): the backend names it if it delivers that steer late
   * (`withdrawLateSteer`). An edit makes it the user's own message, so it goes.
   */
  steerId?: string
  /**
   * The composer's picks when it was queued (UX-172): it goes out with them on
   * every path. None on items queued before them: those wait for the composer.
   */
  picks?: QueuedPicks
  /** Its schedule for the quota reset (SE-15); none: never looked at yet. */
  watch?: QueueWatch
}

/**
 * A message held for the budget goes out by itself a minute after the quota
 * resets (SE-15): the user sent it, the app only waits. The main window's
 * timer (lib/queueWatch) fires it by marking the queue due, so it goes out on
 * the usual path, which checks the budget again.
 */
export interface QueueWatch {
  /** When it goes out (ISO UTC): the reset + 60 s. Null: no schedule, `off` says why. */
  at: string | null
  /** No reset known, the user's Unschedule, more than 24 h late, or still over after its fire. */
  off?: 'unknown' | 'user' | 'late' | 'over'
  /** This `at` fired once already: it never fires again. */
  fired?: true
  /** Moved to a later reset once after a refused fire, never twice. */
  rewatched?: true
}

/**
 * Why the queue did not send at the last turn end. The chips stay and the
 * composer says why; the next successful turn end, or a manual send, clears it.
 * `steer`: a steer came back unsent (its turn ended first); a manual send, or
 * dropping the returned chip, clears it, so no turn end sends it behind the
 * user's back.
 */
export type QueueHold = 'failed' | 'cancelled' | 'budget' | 'steer'

export interface MessageQueue {
  items: QueuedMessage[]
  hold: QueueHold | null
  /**
   * A turn ended well while no composer could send (the run was not on
   * screen): the head goes out once the run is shown again (`sendDue`).
   */
  due?: true
}

export function emptyQueue(): MessageQueue {
  return { items: [], hold: null }
}

function draftIsEmpty(d: QueuedDraft): boolean {
  return !d.text.trim() && d.images.length === 0 && d.files.length === 0 && !d.quotes?.length
}

function copyDraft(d: QueuedDraft): QueuedDraft {
  const quotes = d.quotes?.length ? d.quotes.map((q) => ({ ...q })) : undefined
  return { text: d.text, images: [...d.images], files: [...d.files], ...(quotes ? { quotes } : {}) }
}

const picksOf = (picks: QueuedPicks | null | undefined) => (picks ? { picks } : {})
const watchOf = (watch: QueueWatch | undefined) => (watch ? { watch } : {})

/** Add a draft at the end. An empty draft is not a message, so it is ignored. */
export function enqueue(q: MessageQueue, id: string, draft: QueuedDraft, picks?: QueuedPicks | null): MessageQueue {
  if (draftIsEmpty(draft)) return q
  return { ...q, items: [...q.items, { id, draft: copyDraft(draft), ...picksOf(picks) }] }
}

/** Change a queued message's text. One left with nothing to send is dropped. */
export function editQueued(q: MessageQueue, id: string, text: string): MessageQueue {
  const items: QueuedMessage[] = []
  for (const item of q.items) {
    if (item.id !== id) {
      items.push(item)
      continue
    }
    const draft = { ...copyDraft(item.draft), text }
    if (!draftIsEmpty(draft)) items.push({ id, draft, ...picksOf(item.picks), ...watchOf(item.watch) })
  }
  return afterRemoval(q, items)
}

export function removeQueued(q: MessageQueue, id: string): MessageQueue {
  return afterRemoval(q, q.items.filter((i) => i.id !== id))
}

/**
 * A `steer` hold stands for the returned steer, which `requeue` always puts at
 * the head: once the user drops that chip, the rest go out at the next good
 * turn end again. A due mark set before the return goes with the hold, or the
 * next chip would go out at once. Removing any other chip leaves the steer, so
 * the hold stays. The hold is the queue's, not a chip's: an older returned steer
 * further down then goes like any chip, as it does once a later return holds the
 * queue `failed`.
 */
function afterRemoval(q: MessageQueue, items: QueuedMessage[]): MessageQueue {
  const head = q.items[0]?.id
  if (q.hold === 'steer' && !items.some((i) => i.id === head)) return { items, hold: null }
  return { ...q, items }
}

/**
 * The engine took steer `steerId` after its answer timed out (backend
 * `run:steer_late`): the chip holding its copy goes, as if dropped, so it is
 * not sent twice. A copy edited, sent again, or back in the composer is not a
 * chip with that id any more and stays. `withdrawn`: whether a chip went.
 */
export function withdrawLateSteer(q: MessageQueue, steerId: string): { queue: MessageQueue; withdrawn: boolean } {
  const item = q.items.find((i) => i.steerId === steerId)
  return item ? { queue: removeQueued(q, item.id), withdrawn: true } : { queue: q, withdrawn: false }
}

/** `item` holding a copy of steer `steerId` (none: not a steer's copy any more). */
export function withSteerId(item: QueuedMessage, steerId: string | undefined): QueuedMessage {
  return { id: item.id, draft: item.draft, ...(steerId ? { steerId } : {}), ...picksOf(item.picks), ...watchOf(item.watch) }
}

/**
 * Take one message out to send it now (the chip's Send button). Sending by hand
 * answers whatever held the queue, so the hold goes too.
 */
export function takeQueued(q: MessageQueue, id: string): { queue: MessageQueue; item: QueuedMessage | null } {
  const item = q.items.find((i) => i.id === id) ?? null
  if (!item) return { queue: q, item: null }
  return { queue: { items: q.items.filter((i) => i.id !== id), hold: null }, item }
}

/**
 * Put a message that was not sent back at the head: held for `hold`, or (null)
 * waiting for the next turn end, e.g. when another send got there first.
 */
export function requeue(q: MessageQueue, item: QueuedMessage, hold: QueueHold | null): MessageQueue {
  return { ...q, items: [item, ...q.items.filter((i) => i.id !== item.id)], hold }
}

/** Swap a queued message's images (once saved to files); one no longer queued is left alone. */
export function setQueuedImages(q: MessageQueue, id: string, images: QueuedImage[]): MessageQueue {
  if (!q.items.some((i) => i.id === id)) return q
  return { ...q, items: q.items.map((i) => (i.id === id ? { ...i, draft: { ...copyDraft(i.draft), images: [...images] } } : i)) }
}

export interface TurnEnd {
  /** The run's status from `run:done`: done / failed / cancelled. */
  status: string
  /** The budget guard would refuse the next turn right now. */
  overBudget: boolean
}

/**
 * A turn of the run ended. A successful turn sends the head of the queue, one
 * per turn end, as a normal follow-up; the rest wait for the turn it starts. A
 * failed or cancelled turn, or a blocked budget, keeps every message and holds
 * the queue so the user decides. A `steer` hold stays whatever the turn end.
 */
export function onTurnEnd(q: MessageQueue, end: TurnEnd): { queue: MessageQueue; send: QueuedMessage | null } {
  if (!q.items.length) return { queue: q.hold ? emptyQueue() : q, send: null }
  if (q.hold === 'steer') return { queue: q, send: null }
  let hold: QueueHold | null
  if (end.status === 'failed') hold = 'failed'
  else if (end.status === 'cancelled') hold = 'cancelled'
  else if (end.status !== 'done') return { queue: q, send: null }
  else if (end.overBudget) hold = 'budget'
  else {
    const [send, ...rest] = q.items
    return { queue: { items: rest, hold: null }, send }
  }
  return { queue: { items: q.items, hold }, send: null }
}

/**
 * A turn of the run ended, heard app-wide whether or not the run is on screen.
 * Nothing is sent here: a successful end marks the queue due, and the composer
 * showing the run, else the main window in the background
 * (`takeBackgroundDue`), sends from that mark once. A failed or cancelled end
 * holds the queue, as `onTurnEnd` would.
 */
export function markTurnEnd(q: MessageQueue, status: string): MessageQueue {
  if (!q.items.length || q.hold === 'steer') return q
  if (status === 'done') return { items: q.items, hold: null, due: true }
  if (status === 'failed' || status === 'cancelled') return { items: q.items, hold: status }
  return q
}

/** The composer shows the run again and nothing runs: send what that turn end left due, once. */
export function isDueToSend(q: MessageQueue, busy: boolean): boolean {
  return !!q.due && !q.hold && q.items.length > 0 && !busy
}

/** The turn end the due mark stands for, now that the run is shown. */
export function sendDue(q: MessageQueue, overBudget: boolean): { queue: MessageQueue; send: QueuedMessage | null } {
  if (!q.due) return { queue: q, send: null }
  return onTurnEnd(q, { status: 'done', overBudget })
}

/**
 * Whether the head can go out on `runEngine`: `legacy`, it has no stored picks
 * (only the composer sends it, with its own); `engine`, it was queued for
 * another engine (a handoff since), so it must not go out by itself.
 */
export function headPicksCheck(q: MessageQueue, runEngine: string): 'legacy' | 'engine' | 'ok' {
  const picks = q.items[0]?.picks
  if (!picks) return 'legacy'
  return picks.engine === runEngine ? 'ok' : 'engine'
}

/** Hold every message for `hold`; a due mark goes with it. */
export function holdQueue(q: MessageQueue, hold: QueueHold): MessageQueue {
  return { items: q.items, hold }
}

/**
 * The main window sends a due queue whose run no composer shows (UX-172). A
 * legacy head waits for the composer, its mark kept; another engine holds the
 * queue `failed`; a blocked budget holds it `budget`. Else the head is taken,
 * once: the mark is spent, so the composer's `sendDue` gets nothing after it.
 */
export function takeBackgroundDue(
  q: MessageQueue,
  end: { runEngine: string; overBudget: boolean },
): { queue: MessageQueue; send: QueuedMessage | null; outcome: 'none' | 'legacy' | 'engine' | 'budget' | 'send' } {
  if (!isDueToSend(q, false)) return { queue: q, send: null, outcome: 'none' }
  const check = headPicksCheck(q, end.runEngine)
  if (check === 'legacy') return { queue: q, send: null, outcome: 'legacy' }
  if (check === 'engine') return { queue: holdQueue(q, 'failed'), send: null, outcome: 'engine' }
  const { queue, send } = sendDue(q, end.overBudget)
  return { queue, send, outcome: send ? 'send' : 'budget' }
}

/**
 * Drop the due mark; the messages and any hold stay. A new launch (a mark left
 * from before the quit is not the user coming back to the session), or a refused
 * save of the chip edit that held that turn end (the store's `dropDue`).
 */
export function dropDue(q: MessageQueue): MessageQueue {
  return q.due ? { items: q.items, hold: q.hold } : q
}

/** When `item` goes out by itself, if it still will (a schedule not fired yet). */
export function liveWatchAt(item: QueuedMessage | undefined): string | null {
  return item?.watch?.at && !item.watch.fired ? item.watch.at : null
}

/**
 * The queue goes out by itself: only its head fires, and only while held for
 * the budget (lib/queueWatch `dueWatches`); a hold for the user stops it.
 */
export function hasLiveWatch(q: MessageQueue): boolean {
  return q.hold === 'budget' && liveWatchAt(q.items[0]) !== null
}

/** "Send at" is offered: not on a queue already waiting for the user's own decision. */
export function canSchedule(q: MessageQueue): boolean {
  return q.hold === null || q.hold === 'budget'
}

/**
 * What the main window still has to work out for a queue held for the budget:
 * `new`, its head was never looked at (a refused head, a message queued while
 * over); `refused`, its head fired and the budget held it again. Null: nothing.
 */
export function pendingWatch(q: MessageQueue): 'new' | 'refused' | null {
  const head = q.items[0]
  if (!head || q.hold !== 'budget') return null
  if (!head.watch) return 'new'
  return head.watch.at && head.watch.fired ? 'refused' : null
}

function withHeadWatch(q: MessageQueue, watch: QueueWatch): MessageQueue {
  const [head, ...rest] = q.items
  return { ...q, items: [{ ...head, watch }, ...rest] }
}

/**
 * "Send at" in the budget dialog: the message goes last, held for the budget,
 * to go out at `at`. A head with no live schedule gets the same time, even one
 * the user took off (this is a new request), or this one could never go.
 */
export function scheduleQueued(
  q: MessageQueue, id: string, draft: QueuedDraft, picks: QueuedPicks | null | undefined, at: string,
): MessageQueue {
  if (draftIsEmpty(draft)) return q
  const items = q.items.map((item, i) =>
    (i === 0 && !liveWatchAt(item) ? { ...item, watch: { at } } : item))
  return { items: [...items, { id, draft: copyDraft(draft), ...picksOf(picks), watch: { at } }], hold: 'budget' }
}

/**
 * The chip's Unschedule: back to a plain budget hold, never scheduled by itself
 * again. On the head, the ones behind it too: they could only go after it.
 */
export function unwatchQueued(q: MessageQueue, id: string): MessageQueue {
  if (!q.items.some((i) => i.id === id)) return q
  const all = q.items[0].id === id
  const off = (i: QueuedMessage) => i.id === id || (all && liveWatchAt(i) !== null)
  return { ...q, items: q.items.map((i) => (off(i) ? { ...i, watch: { at: null, off: 'user' as const } } : i)) }
}

/**
 * The main window worked out the reset for `pendingWatch`'s head `itemId`
 * (`at`: the reset + 60 s, null when none is known). A refused fire moves to a
 * later reset once; else the schedule ends and `tell` asks to say so. Nothing
 * changes when the queue moved on meanwhile.
 */
export function setHeadWatch(
  q: MessageQueue, itemId: string, kind: 'new' | 'refused', at: string | null,
): { queue: MessageQueue; tell: 'over' | null } {
  if (q.items[0]?.id !== itemId || pendingWatch(q) !== kind) return { queue: q, tell: null }
  if (kind === 'new') return { queue: withHeadWatch(q, at ? { at } : { at: null, off: 'unknown' }), tell: null }
  const old = q.items[0].watch
  if (at && !old?.rewatched && old?.at && Date.parse(at) > Date.parse(old.at)) {
    return { queue: withHeadWatch(q, { at, rewatched: true }), tell: null }
  }
  return { queue: withHeadWatch(q, { at: null, off: 'over' }), tell: 'over' }
}

/**
 * Its time came: the head goes out on the usual due path, once. The schedule
 * is marked fired, so a second window, a reload or a restart never fires it
 * again. The ones behind lose their time, now past: they go at the next turn
 * ends, and one held for the budget again gets the next reset (`pendingWatch`).
 */
export function fireWatch(q: MessageQueue, itemId: string): MessageQueue {
  const head = q.items[0]
  const at = liveWatchAt(head)
  if (head?.id !== itemId || q.hold !== 'budget' || !at) return q
  const rest = q.items.slice(1).map((i) => (liveWatchAt(i) ? { ...i, watch: undefined } : i))
  return { items: [{ ...head, watch: { ...head.watch, at, fired: true } }, ...rest], hold: null, due: true }
}

/** More than 24 h late (the app was closed): not sent, still held for the budget. */
export function dropLateWatch(q: MessageQueue, itemId: string): MessageQueue {
  if (q.items[0]?.id !== itemId || !liveWatchAt(q.items[0])) return q
  return withHeadWatch(q, { at: null, off: 'late' })
}

const WATCH_OFF: readonly string[] = ['unknown', 'user', 'late', 'over']

function sanitizeWatch(raw: unknown): QueueWatch | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const { at, off, fired, rewatched } = raw as Record<string, unknown>
  const time = typeof at === 'string' && !Number.isNaN(Date.parse(at)) ? at : null
  if (at != null && !time) return undefined
  return {
    at: time,
    ...(typeof off === 'string' && WATCH_OFF.includes(off) ? { off: off as QueueWatch['off'] } : {}),
    ...(fired === true ? { fired } : {}),
    ...(rewatched === true ? { rewatched } : {}),
  }
}

const HOLDS: readonly string[] = ['failed', 'cancelled', 'budget', 'steer']

function sanitizeImage(raw: unknown): QueuedImage | null {
  if (!raw || typeof raw !== 'object') return null
  const { media_type, path, data } = raw as Record<string, unknown>
  if (typeof media_type !== 'string') return null
  if (typeof path === 'string' && path) return { media_type, path }
  return typeof data === 'string' ? { media_type, data } : null
}

function sanitizeDraft(raw: unknown): QueuedDraft | null {
  if (!raw || typeof raw !== 'object') return null
  const obj = raw as Record<string, unknown>
  const images = Array.isArray(obj.images)
    ? obj.images.map(sanitizeImage).filter((i): i is QueuedImage => i !== null)
    : []
  const files = Array.isArray(obj.files)
    ? obj.files.filter(
        (f): f is ChatDraft['files'][number] => !!f && typeof f.name === 'string' && typeof f.path === 'string',
      ).map((f) => ({ name: f.name, path: f.path }))
    : []
  const quotes = sanitizeDraftQuotes(obj.quotes)
  const draft = { text: typeof obj.text === 'string' ? obj.text : '', images, files, ...(quotes.length ? { quotes } : {}) }
  return draftIsEmpty(draft) ? null : draft
}

/**
 * Save each inline image with `save` (it returns the file's path) and keep the
 * path instead. One that fails stays inline, so the message keeps it; `failed`
 * counts those.
 */
export async function saveQueuedImages(
  images: QueuedImage[],
  save: (image: DraftImage) => Promise<string>,
): Promise<{ images: QueuedImage[]; failed: number }> {
  const out: QueuedImage[] = []
  let failed = 0
  for (const image of images) {
    if (!('data' in image)) {
      out.push(image)
      continue
    }
    try {
      out.push({ media_type: image.media_type, path: await save(image) })
    } catch (e) {
      console.warn('[messageQueue] could not save a queued image, it stays inline', e)
      out.push(image)
      failed++
    }
  }
  return { images: out, failed }
}

/**
 * The images to send: a saved one read back from its file with `read` (the
 * base64). One whose file can't be read (cleaned up, deleted by hand) is left
 * out; `missing` counts those.
 */
export async function loadQueuedImages(
  images: QueuedImage[],
  read: (path: string) => Promise<string>,
): Promise<{ images: DraftImage[]; missing: number }> {
  const out: DraftImage[] = []
  let missing = 0
  for (const image of images) {
    if ('data' in image) {
      out.push({ media_type: image.media_type, data: image.data })
      continue
    }
    try {
      out.push({ media_type: image.media_type, data: await read(image.path) })
    } catch (e) {
      console.warn('[messageQueue] a queued image could not be read back, sending without it', image.path, e)
      missing++
    }
  }
  return { images: out, missing }
}

/** A queued item as it goes out, never sent before (no steer id). */
export interface QueuedOutgoing {
  text: string
  images: DraftImage[]
  filePaths: string[]
  quotes: NonNullable<QueuedDraft['quotes']>
}

/**
 * The message to send, its saved images read back with `read`. An image whose
 * file is gone is left out (`missing`); null when nothing is left. The caller
 * tells about the missing ones once it knows whether the message went.
 */
export async function queuedOutgoing(
  item: QueuedMessage,
  read: (path: string) => Promise<string>,
): Promise<{ message: QueuedOutgoing | null; missing: number }> {
  const loaded = await loadQueuedImages(item.draft.images, read)
  const message = {
    text: item.draft.text.trim(),
    images: loaded.images,
    filePaths: item.draft.files.map((f) => f.path),
    quotes: item.draft.quotes ?? [],
  }
  const empty = !message.text && !message.images.length && !message.filePaths.length && !message.quotes.length
  return { message: empty ? null : message, missing: loaded.missing }
}

/** Read a persisted queue back. Null when nothing usable is left. */
export function sanitizeQueue(raw: unknown): MessageQueue | null {
  if (!raw || typeof raw !== 'object') return null
  const obj = raw as Record<string, unknown>
  const items: QueuedMessage[] = []
  if (Array.isArray(obj.items)) {
    for (const it of obj.items) {
      if (!it || typeof it !== 'object' || typeof it.id !== 'string' || !it.id) continue
      if (items.some((i) => i.id === it.id)) continue
      const draft = sanitizeDraft(it.draft)
      if (!draft) continue
      const steerId = typeof it.steerId === 'string' && it.steerId ? { steerId: it.steerId } : {}
      items.push({ id: it.id, draft, ...steerId, ...picksOf(sanitizePicks(it.picks)), ...watchOf(sanitizeWatch(it.watch)) })
    }
  }
  if (!items.length) return null
  const hold = typeof obj.hold === 'string' && HOLDS.includes(obj.hold) ? (obj.hold as QueueHold) : null
  return obj.due === true ? { items, hold, due: true } : { items, hold }
}

/**
 * One-line label for a chip: the first line the user typed, else (a message
 * that is only a quote) the first quoted line without its `>`, or the first
 * line of its first quote card.
 */
export function queuedPreview(item: QueuedMessage): string {
  const lines = item.draft.text.split('\n').map((l) => l.trim()).filter(Boolean)
  const typed = lines.find((l) => !l.startsWith('>'))
  if (typed) return typed
  const quoted = lines.map((l) => l.replace(/^>\s?/, '').trim()).find(Boolean)
  if (quoted) return quoted
  return item.draft.quotes?.[0]?.excerpt.split('\n').map((l) => l.trim()).find(Boolean) ?? ''
}
