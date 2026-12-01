// Persistence of the message queues (stores/messageQueue) in one shared
// localStorage key. A failed write (quota exceeded, storage disabled) leaves
// storage behind memory for the run that write changed: that run stays
// memory-only until a write works again. Reads keep every other run in step
// with storage (other windows' changes), with the memory-only runs laid on
// top, so neither a reload drops the message that failed to save nor the next
// successful write puts back a stale copy of another window's runs.
import { sanitizeQueue, type MessageQueue } from './messageQueue.ts'

export type QueueBackend = Pick<Storage, 'getItem' | 'setItem'>

export interface QueueStorage {
  /** The stored queues, or null when storage can't be read. */
  read(): Record<string, MessageQueue> | null
  /**
   * The stored queues with this window's memory-only runs taken from `memory`
   * (a run missing there was emptied), or null when storage can't be read.
   */
  readMerged(memory: Record<string, MessageQueue>): Record<string, MessageQueue> | null
  /** Store every queue; `runId` is the run that changed, memory-only if this fails. */
  write(queues: Record<string, MessageQueue>, runId: string): void
  /** True from a failed write until the next successful one. */
  readonly unsaved: boolean
}

export function createQueueStorage(backend: QueueBackend, key: string): QueueStorage {
  const memoryOnly = new Set<string>()
  function read(): Record<string, MessageQueue> | null {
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
  }
  return {
    read,
    readMerged(memory) {
      const stored = read()
      if (!stored) return null
      for (const runId of memoryOnly) {
        if (runId in memory) stored[runId] = memory[runId]
        else delete stored[runId]
      }
      return stored
    },
    write(queues, runId) {
      try {
        backend.setItem(key, JSON.stringify(queues))
        memoryOnly.clear()
      } catch (e) {
        if (!memoryOnly.size) console.warn('[messageQueue] save failed, the queue is kept in memory only', e)
        memoryOnly.add(runId)
      }
    },
    get unsaved() {
      return memoryOnly.size > 0
    },
  }
}
