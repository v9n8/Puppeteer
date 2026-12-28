// The composer's per-session draft (UX-29 quote cards included): restored on a
// session switch, saved as it changes. Split out of useRunComposer, which
// hands in the composer state and the edit in progress (UX-30).
import { nextTick, watch, type ComputedRef, type Ref } from 'vue'
import { fileQuote, type DraftQuote, type QuoteSource } from '@/lib/quote'
import { appendDraftQuote } from '@/lib/quoteAppend'
import type { EditSession } from '@/lib/editResend'
import type { ChatDraft } from '@/stores/chatDrafts'
import type { RunSessionCore } from './useRunSessionCore'
import type { useComposerAttachments } from './useComposerAttachments'

type Attachments = ReturnType<typeof useComposerAttachments>

export interface ComposerDraftDeps {
  followUpInput: Ref<string>
  draftQuotes: Ref<DraftQuote[]>
  draftSideChats: Ref<string[]>
  sendingFollowUp: Ref<boolean>
  editing: Ref<EditSession<ChatDraft> | null>
  editingMessage: ComputedRef<EditSession<ChatDraft> | null>
  pendingImages: Attachments['pendingImages']
  pendingFiles: Attachments['pendingFiles']
  pushPendingImage: Attachments['pushPendingImage']
  addPendingFile: Attachments['addPendingFile']
  focusComposer: () => void
}

export function useComposerDraft(core: RunSessionCore, deps: ComposerDraftDeps) {
  const { draftsStore, currentRunId } = core
  const {
    followUpInput, draftQuotes, draftSideChats, sendingFollowUp, editing, editingMessage,
    pendingImages, pendingFiles, pushPendingImage, addPendingFile, focusComposer,
  } = deps

  // ── Draft persistence ─────────────────────────────────────────────────────
  // The composer's unsent draft (text, pasted images and attached files) is kept
  // PER SESSION, keyed by run id: switching between sessions — or leaving the
  // screen and coming back (the run reopens from the route / most-recent) —
  // restores exactly that session's draft instead of a shared, easily-clobbered
  // project-wide one. Mirrored to localStorage so it also survives app reloads.
  // `restoringDraft` guards the persist watcher while we swap a session's draft in.
  let restoringDraft = false

  /** Put `draft` into the composer without saving it as the session's draft. */
  function applyComposerDraft(draft: ChatDraft | null) {
    restoringDraft = true
    pendingImages.value = []
    pendingFiles.value = []
    followUpInput.value = draft?.text ?? ''
    draftQuotes.value = draft?.quotes ?? []
    draftSideChats.value = draft?.sideChats ?? []
    for (const img of draft?.images ?? []) pushPendingImage(img.media_type, img.data)
    for (const f of draft?.files ?? []) addPendingFile(f.path)
    nextTick(() => { restoringDraft = false })
  }

  function composerDraft(): ChatDraft {
    return {
      text: followUpInput.value,
      images: pendingImages.value.map(({ media_type, data }) => ({ media_type, data })),
      files: pendingFiles.value.map(({ name, path }) => ({ name, path })),
      quotes: draftQuotes.value,
      sideChats: draftSideChats.value,
    }
  }

  function restoreDraftFor(runId: string | null) {
    // An edit in progress (UX-30) ends with its session; that session's draft
    // never left the store.
    editing.value = null
    applyComposerDraft(runId ? draftsStore.get(runId) : null)
  }

  // Load the focused session's draft whenever it changes (initial open, session
  // switch, new session). The persist watcher below then tracks edits for it.
  watch(currentRunId, (id) => { draftsStore.flush(); restoreDraftFor(id) }, { immediate: true })

  // While an edit is in the composer the stored draft is the one set aside for
  // it, so a reload in the middle still finds that draft.
  watch(
    [followUpInput, pendingImages, pendingFiles, draftQuotes, draftSideChats],
    () => {
      if (restoringDraft || !currentRunId.value || editingMessage.value) return
      draftsStore.set(currentRunId.value, composerDraft())
    },
    { deep: true },
  )

  // A quote sent from a file window (lib/quoteAppend) for the run on screen goes
  // into the composer, not the stored draft the watcher above would overwrite.
  // Focus only when asked (a file tab of this window, RT-19): from a file window
  // the user is still reading there.
  function takeQuote(text: string, source: QuoteSource, note?: string, focus?: boolean) {
    if (focus) focusComposer()
    takeDraftQuote(fileQuote(crypto.randomUUID(), text, source, note))
  }
  function takeDraftQuote(q: DraftQuote) {
    if (!sendingFollowUp.value) {
      addDraftQuote(q)
      return
    }
    // The send clears the composer when it returns: add the quote after that.
    const runId = currentRunId.value
    if (!runId) return
    const stop = watch(sendingFollowUp, (busy) => {
      if (busy) return
      stop()
      if (currentRunId.value === runId) addDraftQuote(q)
      else appendDraftQuote(runId, q)
    })
  }

  function addDraftQuote(q: DraftQuote) {
    if (q.excerpt.trim()) draftQuotes.value = [...draftQuotes.value, q]
  }
  function removeDraftQuote(id: string) {
    draftQuotes.value = draftQuotes.value.filter((q) => q.id !== id)
  }
  function setDraftQuoteNote(id: string, note: string) {
    draftQuotes.value = draftQuotes.value.map((q) => (q.id === id ? { ...q, note } : q))
  }

  return { applyComposerDraft, composerDraft, takeQuote, takeDraftQuote, addDraftQuote, removeDraftQuote, setDraftQuoteNote }
}
