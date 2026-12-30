// "Edit and resend" (UX-30): a sent message back into the composer, then a
// rewind to just before it and the edit sent. Split out of useRunComposer,
// which hands in the edit state, the draft and the send.
import type { ComputedRef, Ref } from 'vue'
import {
  beginEdit, editDraftOf, editResendRefusal, endEdit, rewindErrorKey,
  type EditSession, type SentMessage,
} from '@/lib/editResend'
import type { ChatDraft } from '@/stores/chatDrafts'
import { draftsDiffer } from '@/lib/draftDiff'
import type { DraftQuote } from '@/lib/quote'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import type { RunSessionCore } from './useRunSessionCore'
import type { RunLog } from './useRunLog'
import type { ComposerQueueDeps } from './useComposerQueue'
import type { useComposerAttachments } from './useComposerAttachments'

type Attachments = ReturnType<typeof useComposerAttachments>

export interface ComposerEditResendDeps {
  editing: Ref<EditSession<ChatDraft> | null>
  editingMessage: ComputedRef<EditSession<ChatDraft> | null>
  rewindingEdit: Ref<boolean>
  sendingFollowUp: Ref<boolean>
  mentionOpen: Ref<boolean>
  slashOpen: Ref<boolean>
  followUpInput: Ref<string>
  draftQuotes: Ref<DraftQuote[]>
  draftSideChats: Ref<string[]>
  takePendingImages: Attachments['takePendingImages']
  takePendingFilePaths: Attachments['takePendingFilePaths']
  composerDraft: () => ChatDraft
  applyComposerDraft: (draft: ChatDraft | null) => void
  hasComposerInput: () => boolean
  focusComposer: () => void
  sendMessage: ComposerQueueDeps['sendMessage']
}

export function useComposerEditResend(core: RunSessionCore, log: Pick<RunLog, 'promptNumber' | 'onRewound'>, deps: ComposerEditResendDeps) {
  const { t, toast, runsStore, draftsStore, currentRunId } = core
  const { promptNumber, onRewound } = log
  const { toastError } = useFeatureErrorToast()
  const {
    editing, editingMessage, rewindingEdit, sendingFollowUp, mentionOpen, slashOpen, followUpInput, draftQuotes,
    draftSideChats, takePendingImages, takePendingFilePaths, composerDraft, applyComposerDraft, hasComposerInput,
    focusComposer, sendMessage,
  } = deps

  // ── Edit and resend (UX-30) ───────────────────────────────────────────────
  // The message goes into the composer; the draft waits in the store. Send
  // rewinds to just before it, then sends the edit. A refused or failed rewind
  // sends nothing and keeps the edit; Cancel puts the old draft back.
  function startEditResend(runId: string, turn: number, promptAt: number, sent: SentMessage) {
    if (currentRunId.value !== runId || sendingFollowUp.value || rewindingEdit.value) return
    if (!editingMessage.value) draftsStore.set(runId, composerDraft())
    editing.value = beginEdit(editing.value, { runId, turn, number: promptNumber(promptAt) }, composerDraft())
    const edit = editDraftOf(sent, () => crypto.randomUUID())
    applyComposerDraft({ text: edit.text, images: edit.images, files: [], quotes: edit.quotes })
    mentionOpen.value = false
    slashOpen.value = false
    focusComposer()
  }

  function cancelEditResend() {
    const edit = editingMessage.value
    if (!edit || sendingFollowUp.value || rewindingEdit.value) return
    editing.value = null
    applyComposerDraft(endEdit(edit, draftsStore.get(edit.runId), draftsDiffer))
  }

  // True once the conversation went back to just before the message.
  async function rewindForEdit(runId: string, turn: number): Promise<boolean> {
    try {
      const preview = await runsStore.previewRewind(runId, turn)
      const refused = editResendRefusal(preview, t)
      if (refused) {
        toast.error(refused)
        return false
      }
      const outcome = await runsStore.rewindRun(runId, turn, preview.fingerprint)
      let rewound = false
      await onRewound(outcome, { runId, turn, settle: (ok) => { rewound = ok } })
      return rewound
    } catch (e) {
      const key = rewindErrorKey(e)
      if (key) toastError(e, { fallback: t(key) })
      else toastError(e, { summary: t('errors.session.rewindFailed') })
      return false
    }
  }

  async function sendEditResend(edit: EditSession<ChatDraft>) {
    mentionOpen.value = false
    if (!hasComposerInput() || sendingFollowUp.value || rewindingEdit.value) return
    const runId = edit.runId
    if (!edit.rewound) {
      rewindingEdit.value = true
      let rewound = false
      try {
        rewound = await rewindForEdit(runId, edit.turn)
      } finally {
        rewindingEdit.value = false
      }
      if (!rewound || editing.value !== edit) return
      // Not rewound again if the send below fails or is declined.
      edit.rewound = true
    }
    if (currentRunId.value !== runId) return
    const text = followUpInput.value.trim()
    const quotes = draftQuotes.value
    const result = await sendMessage(
      runId,
      () => ({ text, images: takePendingImages(), filePaths: takePendingFilePaths(), quotes, sideChats: draftSideChats.value }),
    )
    if (result === 'sent' && editing.value === edit) {
      editing.value = null
      applyComposerDraft(endEdit(edit, draftsStore.get(edit.runId), draftsDiffer))
    }
  }

  return { startEditResend, cancelEditResend, sendEditResend }
}
