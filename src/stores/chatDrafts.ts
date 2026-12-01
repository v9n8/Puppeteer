import { defineStore } from 'pinia'
import { reactive } from 'vue'
import { sanitizeDraftQuotes, type DraftQuote } from '@/lib/quote'
import { saveDrafts, type DraftsSaveResult } from '@/lib/chatDraftStorage'
import { useToast } from '@/composables/useToast'
import { i18n } from '@/i18n'

/**
 * Unsent chatbox drafts, keyed by SESSION (run id). Switching between sessions,
 * leaving RunView and coming back, or a full app reload would otherwise wipe
 * whatever the user was composing. Keying by run id means each session keeps its
 * own draft instead of sharing one project-wide slot that the next session would
 * clobber. Persisting here — and mirroring to localStorage — lets the composer
 * survive session switches and reloads. We keep the typed text, pasted images
 * (base64), attached files (by path) and structured quotes (UX-29, lib/quote).
 * The key is an opaque string, so any stable id works.
 */
export interface DraftImage {
  media_type: string
  data: string // raw base64 (no data: prefix)
}

export interface DraftFile {
  name: string
  path: string
}

export interface ChatDraft {
  text: string
  images: DraftImage[]
  files: DraftFile[]
  /** Quote cards above the composer; absent = none. */
  quotes?: DraftQuote[]
}

const STORAGE_KEY = 'puppeteer.chatDrafts'

function emptyDraft(): ChatDraft {
  return { text: '', images: [], files: [] }
}

function isEmpty(d: ChatDraft): boolean {
  return !d.text && d.images.length === 0 && d.files.length === 0 && !d.quotes?.length
}

function copy(d: ChatDraft): ChatDraft {
  const quotes = d.quotes?.length ? d.quotes.map((q) => ({ ...q })) : undefined
  return { text: d.text, images: [...d.images], files: [...d.files], ...(quotes ? { quotes } : {}) }
}

function sanitize(raw: unknown): ChatDraft | null {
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
  const draft: ChatDraft = { text, images, files, ...(quotes.length ? { quotes } : {}) }
  return isEmpty(draft) ? null : draft
}

function load(): Record<string, ChatDraft> {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    const obj = raw ? JSON.parse(raw) : {}
    if (!obj || typeof obj !== 'object' || Array.isArray(obj)) return {}
    const out: Record<string, ChatDraft> = {}
    for (const [k, v] of Object.entries(obj)) {
      const d = sanitize(v)
      if (typeof k === 'string' && d) out[k] = d
    }
    return out
  } catch {
    return {}
  }
}

export const useChatDraftsStore = defineStore('chatDrafts', () => {
  const drafts = reactive<Record<string, ChatDraft>>(load())
  // Told once per window: images left out of storage, or nothing saved at all.
  const told = new Set<DraftsSaveResult>()

  // In-memory drafts always keep everything; storage may get them without
  // images (quota) or not at all.
  function persist() {
    const result = saveDrafts(localStorage, STORAGE_KEY, { ...drafts })
    if (result === 'saved' || told.has(result)) return
    told.add(result)
    if (result === 'textOnly') useToast().toast.info(i18n.global.t('run.draftImagesNotSaved'))
    else console.warn('[chatDrafts] could not save the drafts, they are kept in memory only')
  }

  function get(key: string): ChatDraft {
    const d = key && drafts[key]
    return d ? copy(d) : emptyDraft()
  }

  /** Save (or clear, when empty) the draft for a session/key. */
  function set(key: string, draft: ChatDraft) {
    if (!key) return
    if (isEmpty(draft)) {
      if (!(key in drafts)) return
      delete drafts[key]
    } else {
      drafts[key] = copy(draft)
    }
    persist()
  }

  function clear(key: string) {
    set(key, emptyDraft())
  }

  return { drafts, get, set, clear }
})
