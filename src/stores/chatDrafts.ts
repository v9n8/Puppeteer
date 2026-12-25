import { defineStore } from 'pinia'
import { reactive } from 'vue'
import type { DraftQuote } from '@/lib/quote'
import { createDraftStorage, isEmptyDraft, type DraftsBackend, type DraftsSaveResult } from '@/lib/chatDraftStorage'
import { sideChatsField } from '@/lib/draftSideChats'
import { useToast } from '@/composables/useToast'
import { i18n } from '@/i18n'

/**
 * Unsent chatbox drafts, keyed by SESSION (run id). Switching between sessions,
 * leaving RunView and coming back, or a full app reload would otherwise wipe
 * whatever the user was composing. Keying by run id means each session keeps its
 * own draft instead of sharing one project-wide slot that the next session would
 * clobber. Persisting here — and mirroring to localStorage — lets the composer
 * survive session switches and reloads. We keep the typed text, pasted images
 * (base64), attached files (by path), structured quotes (UX-29, lib/quote) and
 * side chat chips (SE-46, lib/draftSideChats).
 * The key is an opaque string, so any stable id works.
 *
 * Every webview (main window, session pop-outs) has its own copy of this store
 * over the one shared localStorage key. A change writes only its own key over
 * what is stored now (lib/chatDraftStorage), so it never drops or brings back
 * another window's draft, and a `storage` event brings the other windows'
 * drafts into this copy. A composer on screen keeps its own text and writes it
 * back on its next edit: for one key typed in two windows, the last edit wins.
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
  /** Side chat chips beside the attachments, full run ids (SE-46); absent = none. */
  sideChats?: string[]
}

const STORAGE_KEY = 'puppeteer.chatDrafts'

function emptyDraft(): ChatDraft {
  return { text: '', images: [], files: [] }
}

function copy(d: ChatDraft): ChatDraft {
  const quotes = d.quotes?.length ? d.quotes.map((q) => ({ ...q })) : undefined
  return { text: d.text, images: [...d.images], files: [...d.files], ...(quotes ? { quotes } : {}), ...sideChatsField(d.sideChats) }
}

/** localStorage, or (where even touching it throws) one that never saves. */
function localBackend(): DraftsBackend {
  try {
    return localStorage
  } catch (e) {
    console.warn('[chatDrafts] localStorage unavailable, drafts are kept in memory only', e)
    return {
      getItem: () => null,
      setItem: () => { throw new Error('localStorage unavailable') },
    }
  }
}

export const useChatDraftsStore = defineStore('chatDrafts', () => {
  const storage = createDraftStorage(localBackend(), STORAGE_KEY)
  const drafts = reactive<Record<string, ChatDraft>>(storage.read() ?? {})
  // Told once per window: images left out of storage, or nothing saved at all.
  const told = new Set<DraftsSaveResult>()

  // In-memory drafts always keep everything; storage may get them without
  // images (quota) or not at all.
  function persist(key: string) {
    const result = storage.write({ ...drafts }, key)
    if (result === 'saved' || told.has(result)) return
    told.add(result)
    if (result === 'textOnly') useToast().toast.info(i18n.global.t('run.draftImagesNotSaved'))
    else console.warn('[chatDrafts] could not save the drafts, they are kept in memory only')
  }

  // Fired only in the other windows, never in the one that wrote.
  window.addEventListener('storage', (e) => {
    if (e.key !== STORAGE_KEY) return
    const next = storage.readSynced(drafts)
    if (!next) return
    for (const k of Object.keys(drafts)) if (!(k in next)) delete drafts[k]
    Object.assign(drafts, next)
  })

  function get(key: string): ChatDraft {
    const d = key && drafts[key]
    return d ? copy(d) : emptyDraft()
  }

  /** Save (or clear, when empty) the draft for a session/key. */
  function set(key: string, draft: ChatDraft) {
    if (!key) return
    if (isEmptyDraft(draft)) {
      if (!(key in drafts)) return
      delete drafts[key]
    } else {
      drafts[key] = copy(draft)
    }
    persist(key)
  }

  function clear(key: string) {
    set(key, emptyDraft())
  }

  return { drafts, get, set, clear }
})
