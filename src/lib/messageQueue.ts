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

/**
 * A pasted image of a queued message: a file under the app's paste folder, or
 * inline base64 when saving it failed (and in queues stored before files).
 */
export type QueuedImage = { media_type: string; path: string } | DraftImage

export type QueuedDraft = Omit<ChatDraft, 'images'> & { images: QueuedImage[] }

export interface QueuedMessage {
  id: string
  draft: QueuedDraft
}

/**
 * Why the queue did not send at the last turn end. The chips stay and the
 * composer says why; the next successful turn end, or a manual send, clears it.
 */
export type QueueHold = 'failed' | 'cancelled' | 'budget'

export interface MessageQueue {
  items: QueuedMessage[]
  hold: QueueHold | null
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

/** Add a draft at the end. An empty draft is not a message, so it is ignored. */
export function enqueue(q: MessageQueue, id: string, draft: QueuedDraft): MessageQueue {
  if (draftIsEmpty(draft)) return q
  return { ...q, items: [...q.items, { id, draft: copyDraft(draft) }] }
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
    if (!draftIsEmpty(draft)) items.push({ id, draft })
  }
  return { ...q, items }
}

export function removeQueued(q: MessageQueue, id: string): MessageQueue {
  return { ...q, items: q.items.filter((i) => i.id !== id) }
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
  return { items: [item, ...q.items.filter((i) => i.id !== item.id)], hold }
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
 * the queue so the user decides.
 */
export function onTurnEnd(q: MessageQueue, end: TurnEnd): { queue: MessageQueue; send: QueuedMessage | null } {
  if (!q.items.length) return { queue: q.hold ? emptyQueue() : q, send: null }
  let hold: QueueHold | null
  if (end.status === 'failed') hold = 'failed'
  else if (end.status === 'cancelled') hold = 'cancelled'
  else if (end.status !== 'done') return { queue: q, send: null }
  else if (end.overBudget) hold = 'budget'
  else {
    const [send, ...rest] = q.items
    return { queue: { items: rest, hold: null }, send }
  }
  return { queue: { ...q, hold }, send: null }
}

const HOLDS: readonly string[] = ['failed', 'cancelled', 'budget']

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
      if (draft) items.push({ id: it.id, draft })
    }
  }
  if (!items.length) return null
  const hold = typeof obj.hold === 'string' && HOLDS.includes(obj.hold) ? (obj.hold as QueueHold) : null
  return { items, hold }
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
