// Persistence of the message queues (stores/messageQueue) in one shared
// localStorage key. A failed write (quota exceeded, storage disabled) leaves
// storage behind the in-memory queues; `unsaved` says so until a write works
// again, and the store must not reload from storage meanwhile, or the reload
// would drop the message it just failed to save.
import { sanitizeQueue, type MessageQueue } from './messageQueue.ts'

export type QueueBackend = Pick<Storage, 'getItem' | 'setItem'>

export interface QueueStorage {
  /** The stored queues, or null when storage can't be read. */
  read(): Record<string, MessageQueue> | null
  write(queues: Record<string, MessageQueue>): void
  /** True from a failed write until the next successful one. */
  readonly unsaved: boolean
}

export function createQueueStorage(backend: QueueBackend, key: string): QueueStorage {
  let unsaved = false
  return {
    read() {
      try {
        const raw = backend.getItem(key)
        const obj = raw ? JSON.parse(raw) : {}
        if (!obj || typeof obj !== 'object' || Array.isArray(obj)) return {}
        const out: Record<string, MessageQueue> = {}
        for (const [k, v] of Object.entries(obj)) {
          const q = sanitizeQueue(v)
          if (k && q) out[k] = q
        }
        return out
      } catch {
        return null
      }
    },
    write(queues) {
      try {
        backend.setItem(key, JSON.stringify(queues))
        unsaved = false
      } catch (e) {
        if (!unsaved) console.warn('[messageQueue] save failed, the queue is kept in memory only', e)
        unsaved = true
      }
    },
    get unsaved() {
      return unsaved
    },
  }
}
