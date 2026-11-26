// Messages parked while a turn runs and sent one per turn end (UX-25); the
// rules are in the comment below. Split out of useRunComposer, which hands in
// the draft, the send and the composer state this needs.
import { ref, computed, onUnmounted, watch, type ComputedRef, type Ref } from 'vue'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import type { DraftQuote } from '@/lib/quote'
import { composerWindowLabel } from '@/lib/quoteAppend'
import { emptyQueue, queuedPreview, type QueuedMessage } from '@/lib/messageQueue'
import { turnJustEnded } from '@/lib/backgroundTasks'
import type { EditSession } from '@/lib/editResend'
import { useMessageQueueStore } from '@/stores/messageQueue'
import type { ChatDraft } from '@/stores/chatDrafts'
import type { RunSessionCore } from './useRunSessionCore'
import type { OutgoingMessage } from './useRunComposer'
import type { useComposerAttachments } from './useComposerAttachments'

type Attachments = ReturnType<typeof useComposerAttachments>

export interface ComposerQueueDeps {
  turnBusy: ComputedRef<boolean>
  sendingFollowUp: Ref<boolean>
  editingMessage: ComputedRef<EditSession<ChatDraft> | null>
  mentionOpen: Ref<boolean>
  slashOpen: Ref<boolean>
  followUpInput: Ref<string>
  pendingImages: Attachments['pendingImages']
  pendingFiles: Attachments['pendingFiles']
  draftQuotes: Ref<DraftQuote[]>
  sendMessage: (id: string, take: () => OutgoingMessage) => Promise<'sent' | 'declined' | 'failed'>
  budgetIsOver: (engine: string) => Promise<boolean>
  showQuotaNotice: (engine: string) => Promise<boolean>
  focusComposer: () => void
}

export function useComposerQueue(core: RunSessionCore, deps: ComposerQueueDeps) {
  const { t, live, currentRunId, currentRun, loadedRunEngine, effectiveEngine, session } = core
  const {
    turnBusy, sendingFollowUp, editingMessage, mentionOpen, slashOpen, followUpInput, pendingImages, pendingFiles,
    draftQuotes, sendMessage, budgetIsOver, showQuotaNotice, focusComposer,
  } = deps

  // ── Message queue (UX-25) ─────────────────────────────────────────────────
  // While a turn runs, Queue (and Enter) parks the whole draft as a chip above
  // the composer instead of sending it. When the turn ends well, the first chip
  // goes out as a normal follow-up, one per turn end; a failed or cancelled
  // turn, or a blocked budget, keeps them all. Rules: lib/messageQueue; storage:
  // stores/messageQueue.
  //
  // Only the window that takes this run's quotes sends from its queue (the
  // session pop-out when open, else the main window), and only while it shows
  // the run, because the send uses this composer's model / permission picks. A
  // turn that ends while the run is not on screen there leaves the chips for
  // the user to send. A remote controller doesn't see or drain this queue.
  const queueStore = useMessageQueueStore()
  const runQueue = computed(() => (currentRunId.value ? queueStore.get(currentRunId.value) : emptyQueue()))
  const queuedMessages = computed(() =>
    runQueue.value.items.map((item) => ({
      id: item.id,
      text: item.draft.text,
      label: queuedPreview(item),
      attachments: item.draft.images.length + item.draft.files.length,
    })),
  )
  // Why the chips are still waiting, shown above them once no turn is running.
  const queueNotice = computed(() => {
    if (!runQueue.value.items.length || turnBusy.value || sendingFollowUp.value) return ''
    const hold = runQueue.value.hold
    if (hold === 'failed') return t('run.queueHeldFailed')
    if (hold === 'cancelled') return t('run.queueHeldCancelled')
    if (hold === 'budget') return t('run.queueHeldBudget')
    return t('run.queueWaiting')
  })

  function handleQueue() {
    mentionOpen.value = false
    slashOpen.value = false
    const id = currentRunId.value
    // An edit is sent by rewinding first, never queued behind a running turn.
    if (!id || sendingFollowUp.value || editingMessage.value) return
    const draft = {
      text: followUpInput.value,
      images: pendingImages.value.map(({ media_type, data }) => ({ media_type, data })),
      files: pendingFiles.value.map(({ name, path }) => ({ name, path })),
      quotes: draftQuotes.value,
    }
    if (!draft.text.trim() && !draft.images.length && !draft.files.length && !draft.quotes.length) return
    queueStore.enqueue(id, draft)
    followUpInput.value = ''
    pendingImages.value = []
    pendingFiles.value = []
    draftQuotes.value = []
  }

  function outgoingOf(item: QueuedMessage): OutgoingMessage {
    return {
      text: item.draft.text.trim(),
      images: item.draft.images,
      filePaths: item.draft.files.map((f) => f.path),
      quotes: item.draft.quotes ?? [],
    }
  }

  async function ownsQueue(runId: string): Promise<boolean> {
    try {
      return getCurrentWebviewWindow().label === (await composerWindowLabel(runId))
    } catch {
      return true // outside the Tauri shell: this is the only window
    }
  }

  async function drainQueue(runId: string, status: string) {
    if (!queueStore.get(runId).items.length || !(await ownsQueue(runId))) return
    const engine = loadedRunEngine.value || currentRun.value?.engine || effectiveEngine.value
    const overBudget = status === 'done' && (await budgetIsOver(engine))
    if (currentRunId.value !== runId) return // switched away meanwhile: the chips wait
    if (editingQueuedId.value) saveQueuedEdit() // send what the chip shows, not the old text
    const item = queueStore.turnEnded(runId, { status, overBudget })
    if (!item) return
    // Another send (typed, remote, a conductor wake) already started the next
    // turn: this one waits for that turn to end.
    if (sendingFollowUp.value || turnBusy.value) {
      queueStore.requeue(runId, item, null)
      return
    }
    const result = await sendMessage(runId, () => outgoingOf(item))
    if (result === 'declined') queueStore.requeue(runId, item, 'budget')
    else if (result === 'failed') queueStore.requeue(runId, item, 'failed')
  }
  onUnmounted(live.onAnyDone((runId, _projectId, status) => {
    if (runId !== currentRunId.value) return
    void drainQueue(runId, status)
    void noticeQuota(runId, status)
  }))
  // A turn that ends while background tasks keep the session up sends no
  // `run:done`: the backend's snapshot says the turn is over (BG-03). Only a
  // flip on the run already on screen, not a switch to one that waits.
  watch([currentRunId, () => session.value?.background], ([id, bg], [prevId, prevBg]) => {
    if (id && id === prevId && turnJustEnded(prevBg, bg)) void drainQueue(id, 'done')
  })

  // A turn of the run on screen ended with its account over the quota: the
  // turn tipped it over (`run:budget_exceeded`), or the quota stop cancelled
  // the session (UX-14). Tell, once, with a Close; nothing switches or sends
  // (V3-36). Only the window that drains the queue tells, so a pop-out doesn't
  // tell twice. The queued message stays held.
  async function noticeQuota(runId: string, status: string) {
    if (status !== 'done' && status !== 'cancelled') return
    if (!(await ownsQueue(runId))) return
    const engine = loadedRunEngine.value || currentRun.value?.engine || effectiveEngine.value
    if (!(await budgetIsOver(engine)) || currentRunId.value !== runId) return
    if (await showQuotaNotice(engine)) focusComposer()
  }

  // A chip's Send: now, as a follow-up. While a turn runs the engine starts it
  // right after that turn, as a typed Send used to.
  async function sendQueuedNow(itemId: string) {
    const runId = currentRunId.value
    if (!runId || sendingFollowUp.value) return
    const item = queueStore.take(runId, itemId)
    if (!item) return
    const result = await sendMessage(runId, () => outgoingOf(item))
    if (result === 'declined') queueStore.requeue(runId, item, 'budget')
    else if (result === 'failed') queueStore.requeue(runId, item, 'failed')
  }

  function removeQueuedMessage(itemId: string) {
    if (currentRunId.value) queueStore.remove(currentRunId.value, itemId)
  }

  // Inline edit of one chip's text (its attachments stay).
  const editingQueuedId = ref<string | null>(null)
  const queuedEditText = ref('')
  function startQueuedEdit(itemId: string) {
    const msg = queuedMessages.value.find((m) => m.id === itemId)
    if (!msg) return
    editingQueuedId.value = itemId
    queuedEditText.value = msg.text
  }
  function saveQueuedEdit() {
    const itemId = editingQueuedId.value
    editingQueuedId.value = null
    if (itemId && currentRunId.value) queueStore.edit(currentRunId.value, itemId, queuedEditText.value)
  }
  function cancelQueuedEdit() {
    editingQueuedId.value = null
  }
  watch(currentRunId, () => { editingQueuedId.value = null })

  return {
    queueStore, queuedMessages, queueNotice, handleQueue, sendQueuedNow, removeQueuedMessage, editingQueuedId,
    queuedEditText, startQueuedEdit, saveQueuedEdit, cancelQueuedEdit,
  }
}
