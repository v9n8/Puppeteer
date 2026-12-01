// Writing the composer drafts (stores/chatDrafts) to localStorage. Pasted images
// are base64 and can push the drafts over the storage quota; the typed text is
// what matters after a reload, so a failed write is tried again without images.
// The drafts in memory keep their images either way.
import type { ChatDraft } from '@/stores/chatDrafts'

export type DraftsBackend = Pick<Storage, 'setItem'>

/** 'saved', 'textOnly' (saved without the images) or 'failed' (nothing saved). */
export type DraftsSaveResult = 'saved' | 'textOnly' | 'failed'

export function saveDrafts(backend: DraftsBackend, key: string, drafts: Record<string, ChatDraft>): DraftsSaveResult {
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
