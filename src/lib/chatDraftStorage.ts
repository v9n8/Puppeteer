// Writing the composer drafts (stores/chatDrafts) to localStorage. Pasted images
// are base64 and can push the drafts over the storage quota; the typed text is
// what matters after a reload, so a failed write is tried again without images.
// The drafts in memory keep their images either way.
//
// Every webview (main window, session pop-outs) has its own copy of the drafts
// over the one shared key, so a write reads the stored drafts first and replaces
// only the key it changed: writing back this window's whole map would drop the
// drafts other windows saved meanwhile, or bring back ones they cleared. A key
// whose last write did not land in full (images left out, or nothing saved) is
// memory-only here until a write works again, as in lib/messageQueueStorage.
import type { ChatDraft, DraftFile, DraftImage } from '@/stores/chatDrafts'
import { sanitizeSideChatIds, sideChatsField } from './draftSideChats.ts'
import { sanitizeDraftQuotes } from './quote.ts'

export type DraftsBackend = Pick<Storage, 'getItem' | 'setItem'>

/** 'saved', 'textOnly' (saved without the images) or 'failed' (nothing saved). */
export type DraftsSaveResult = 'saved' | 'textOnly' | 'failed'

export function isEmptyDraft(d: ChatDraft): boolean {
  return !d.text && d.images.length === 0 && d.files.length === 0 && !d.quotes?.length && !d.sideChats?.length
}

/** The well-formed parts of a stored draft, even when nothing is left. */
function normalizeDraft(raw: unknown): ChatDraft | null {
  if (!raw || typeof raw !== 'object') return null
  const obj = raw as Record<string, unknown>
  const text = typeof obj.text === 'string' ? obj.text : ''
  const images = Array.isArray(obj.images)
    ? obj.images
        .filter(
          (i): i is DraftImage =>
            !!i && typeof (i as DraftImage).media_type === 'string' && typeof (i as DraftImage).data === 'string',
        )
        .map((i) => ({ media_type: i.media_type, data: i.data }))
    : []
  const files = Array.isArray(obj.files)
    ? obj.files
        .filter(
          (f): f is DraftFile =>
            !!f && typeof (f as DraftFile).name === 'string' && typeof (f as DraftFile).path === 'string',
        )
        .map((f) => ({ name: f.name, path: f.path }))
    : []
  const quotes = sanitizeDraftQuotes(obj.quotes)
  return { text, images, files, ...(quotes.length ? { quotes } : {}), ...sideChatsField(sanitizeSideChatIds(obj.sideChats)) }
}

/** A stored draft with only its well-formed parts, or null when nothing is left. */
export function sanitizeDraft(raw: unknown): ChatDraft | null {
  const draft = normalizeDraft(raw)
  return draft && !isEmptyDraft(draft) ? draft : null
}

export function saveDrafts(backend: Pick<Storage, 'setItem'>, key: string, drafts: Record<string, ChatDraft>): DraftsSaveResult {
  try {
    backend.setItem(key, JSON.stringify(drafts))
    return 'saved'
  } catch {
    // Most likely the quota: retry below without the images.
  }
  const textOnly: Record<string, ChatDraft> = {}
  for (const [k, d] of Object.entries(drafts)) textOnly[k] = { ...d, images: [] }
  try {
    backend.setItem(key, JSON.stringify(textOnly))
    return 'textOnly'
  } catch {
    return 'failed' // storage unavailable: the caller says so
  }
}

/** True when `stored` is `memory` as a `textOnly` write left it: the same draft minus its images. */
function isStrippedCopy(stored: ChatDraft, memory: ChatDraft): boolean {
  if (stored.images.length || !memory.images.length) return false
  const rest = (d: ChatDraft) => JSON.stringify([d.text, d.files, d.quotes ?? [], d.sideChats ?? []])
  const mem = normalizeDraft(memory)
  return !!mem && rest(stored) === rest(mem)
}

export interface DraftStorage {
  /** The stored drafts, or null when storage can't be read. */
  read(): Record<string, ChatDraft> | null
  /**
   * The stored drafts with this window's memory-only keys taken from `memory`
   * (a key missing there was cleared), or null when storage can't be read.
   */
  readMerged(memory: Record<string, ChatDraft>): Record<string, ChatDraft> | null
  /**
   * What this window's drafts become after another window wrote: `readMerged`,
   * except that a draft stored without the images it has here (a write hit the
   * quota) keeps them, as it would without that write. Writes start from it too.
   */
  readSynced(memory: Record<string, ChatDraft>): Record<string, ChatDraft> | null
  /** Store the draft of `changed` (missing from `memory` = cleared) over the other keys as `readSynced` sees them. */
  write(memory: Record<string, ChatDraft>, changed: string): DraftsSaveResult
}

export function createDraftStorage(backend: DraftsBackend, key: string): DraftStorage {
  const memoryOnly = new Set<string>()
  // The parsed entries before sanitizing: an images-only draft saved without
  // its images is an empty entry, which sanitizing drops but readSynced needs.
  function readRaw(): Record<string, unknown> | null {
    try {
      const raw = backend.getItem(key)
      const obj = raw ? JSON.parse(raw) : {}
      return obj && typeof obj === 'object' && !Array.isArray(obj) ? obj : {}
    } catch {
      return null
    }
  }
  function sanitizeAll(raw: Record<string, unknown>): Record<string, ChatDraft> {
    const out: Record<string, ChatDraft> = {}
    for (const [k, v] of Object.entries(raw)) {
      const d = sanitizeDraft(v)
      if (k && d) out[k] = d
    }
    return out
  }
  function merged(raw: Record<string, unknown>, memory: Record<string, ChatDraft>): Record<string, ChatDraft> {
    const out = sanitizeAll(raw)
    for (const k of memoryOnly) {
      if (k in memory) out[k] = memory[k]
      else delete out[k]
    }
    return out
  }
  function readMerged(memory: Record<string, ChatDraft>): Record<string, ChatDraft> | null {
    const raw = readRaw()
    return raw && merged(raw, memory)
  }
  function readSynced(memory: Record<string, ChatDraft>): Record<string, ChatDraft> | null {
    const raw = readRaw()
    if (!raw) return null
    const out = merged(raw, memory)
    for (const [k, d] of Object.entries(memory)) {
      const stored = normalizeDraft(raw[k])
      if (stored && isStrippedCopy(stored, d)) out[k] = d
    }
    return out
  }
  return {
    read() {
      const raw = readRaw()
      return raw && sanitizeAll(raw)
    },
    readMerged,
    readSynced,
    write(memory, changed) {
      // From readSynced, so a write that fits puts back the images an earlier
      // quota write left out of the other drafts (as a whole-map write did).
      // Unreadable storage: nothing to merge with, so write this window's drafts.
      const next = readSynced(memory) ?? { ...memory }
      if (changed in memory) next[changed] = memory[changed]
      else delete next[changed]
      const result = saveDrafts(backend, key, next)
      if (result === 'saved') memoryOnly.clear()
      else memoryOnly.add(changed)
      return result
    },
  }
}
