// Messages parked while a turn runs and sent one per turn end (UX-25); the
// rules are in the comment below. Split out of useRunComposer, which hands in
// the draft, the send and the composer state this needs.
import { ref, computed, onUnmounted, watch, type ComputedRef, type Ref } from 'vue'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { invoke } from '@/lib/tauri'
import type { DraftQuote } from '@/lib/quote'
import { composerWindowLabel } from '@/lib/quoteAppend'
import {
  emptyQueue, isDueToSend, loadQueuedImages, queuedPreview, saveQueuedImages, withSteerId, type QueuedDraft,
  type QueuedImage, type QueuedMessage,
} from '@/lib/messageQueue'
import { composerEmptyBesides, returnedDraft, returnPlace } from '@/lib/steerReturn'
import { turnJustEnded } from '@/lib/backgroundTasks'
import { codexUnsupportedSlash } from '@/lib/slashCommand'
import type { EditSession } from '@/lib/editResend'
import { shouldNoticeQuota, type LimitResumeInfo } from '@/lib/limitResume'
import { useMessageQueueStore } from '@/stores/messageQueue'
import type { ChatDraft } from '@/stores/chatDrafts'
import type { RunSessionCore } from './useRunSessionCore'
import type { OutgoingMessage } from './useComposerDelivery'
import type { useComposerAttachments } from './useComposerAttachments'

type Attachments = ReturnType<typeof useComposerAttachments>

// An image that can't be saved to a file is queued inline; say so once per window.
let toldImageNotSaved = false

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
  sendMessage: (id: string, take: () => OutgoingMessage, steer?: boolean) => Promise<'sent' | 'declined' | 'failed' | 'returned'>
  budgetIsOver: (engine: string) => Promise<boolean>
  showQuotaNotice: (engine: string, runId?: string, info?: LimitResumeInfo | null) => Promise<boolean>
  focusComposer: () => void
  /** Put a draft into the composer without saving it as the session's draft. */
  applyComposerDraft: (draft: ChatDraft) => void
}

export function useComposerQueue(core: RunSessionCore, deps: ComposerQueueDeps) {
  const { t, toast, live, features, currentRunId, currentRun, loadedRunEngine, effectiveEngine, session } = core
  const {
    turnBusy, sendingFollowUp, editingMessage, mentionOpen, slashOpen, followUpInput, pendingImages, pendingFiles,
    draftQuotes, sendMessage, budgetIsOver, showQuotaNotice, focusComposer, applyComposerDraft,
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
  // the run, because the send uses this composer's model / permission picks.
  // So a turn end only marks the queue (the main window hears every run's
  // `run:done`, useMainWindowEvents): due, or held. This composer sends a due
  // queue's first message once it shows the run, at once or when the user
  // comes back to it. A remote controller doesn't see or drain this queue.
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
    if (hold === 'steer') return t('run.queueHeldSteer')
    return t('run.queueWaiting')
  })

  // A typed command Codex cannot run (/init, /clear) is not sent or queued: a
  // notice says so and the text stays in the composer.
  function refusedSlash(text: string): boolean {
    const engine = loadedRunEngine.value || currentRun.value?.engine || effectiveEngine.value
    const cmd = codexUnsupportedSlash(engine, text)
    if (cmd) toast.info(t('run.codexSlashUnsupported', { cmd }))
    return !!cmd
  }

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
    if (refusedSlash(draft.text)) return
    // One at a time, so a message without images can't overtake one still saving.
    parking = parking.then(() => park(id, draft)).catch((e) => { toast.error(String(e)) })
    followUpInput.value = ''
    pendingImages.value = []
    pendingFiles.value = []
    draftQuotes.value = []
  }

  // Queue a draft once its pasted images are saved to files under the run's
  // paste folder: the queue in localStorage keeps their paths, not the base64.
  let parking = Promise.resolve()
  async function park(runId: string, draft: QueuedDraft) {
    queueStore.enqueue(runId, { ...draft, images: await savedImages(runId, draft.images) })
  }

  async function savedImages(runId: string, images: QueuedImage[]): Promise<QueuedImage[]> {
    const saved = await saveQueuedImages(images, (image) =>
      invoke<string>('save_pasted_image', { runId, mediaType: image.media_type, data: image.data }))
    if (saved.failed && !toldImageNotSaved) {
      toldImageNotSaved = true
      toast.error(t('run.queueImageNotSaved'))
    }
    return saved.images
  }

  // A message that was not sent comes back, never lost: a steer the engine
  // refused (its turn ended first), or one whose fallback follow-up failed.
  // Typed in the composer: back into it while this run is on screen and the
  // composer is empty, else the run's first chip. From a chip (`item`): that
  // chip, first. The queue is held, so no turn end sends it by itself.
  async function returnMessage(runId: string, message: OutgoingMessage, hold: 'steer' | 'failed', item?: QueuedMessage) {
    const sameRunOnScreen = currentRunId.value === runId
    const sentQuoteIds = new Set(message.quotes.map((q) => q.id))
    const composerEmpty = composerEmptyBesides(
      { text: followUpInput.value, images: pendingImages.value, files: pendingFiles.value, quotes: draftQuotes.value },
      sentQuoteIds,
    )
    if (returnPlace({ fromQueue: !!item, sameRunOnScreen, composerEmpty }) === 'composer') {
      applyComposerDraft(returnedDraft(message))
      if (hold === 'steer') toast.info(t('run.steerReturnedComposer'))
      return
    }
    // Its quote cards leave the composer with it.
    if (!item && sameRunOnScreen) draftQuotes.value = draftQuotes.value.filter((q) => !sentQuoteIds.has(q.id))
    const back = withSteerId(item ?? { id: crypto.randomUUID(), draft: returnedDraft(message) }, message.steerId)
    // First and held at once, its images still inline: saving them takes an
    // IPC, and a turn end meanwhile would send an older chip ahead of it.
    queueStore.requeue(runId, back, hold)
    if (hold === 'steer') toast.info(t('run.steerReturnedQueue'))
    if (!item && back.draft.images.length) queueStore.setImages(runId, back.id, await savedImages(runId, back.draft.images))
  }

  // The message to send, its saved images read back from their files. An image
  // whose file is gone is left out; null when nothing is left. The toast waits
  // for the send (tellMissing): an item put back in the queue would tell twice.
  async function outgoingOf(item: QueuedMessage): Promise<{ message: OutgoingMessage | null; missing: number }> {
    const loaded = await loadQueuedImages(item.draft.images, async (path) =>
      (await invoke<{ data: string }>('read_file_base64', { path })).data)
    const message = {
      text: item.draft.text.trim(),
      images: loaded.images,
      filePaths: item.draft.files.map((f) => f.path),
      quotes: item.draft.quotes ?? [],
    }
    const empty = !message.text && !message.images.length && !message.filePaths.length && !message.quotes.length
    return { message: empty ? null : message, missing: loaded.missing }
  }

  function tellMissing(missing: number, dropped: boolean) {
    if (missing) toast.error(t(dropped ? 'run.queueImageOnlyDropped' : 'run.queueImageMissing'))
  }

  async function ownsQueue(runId: string): Promise<boolean> {
    try {
      return getCurrentWebviewWindow().label === (await composerWindowLabel(runId))
    } catch {
      return true // outside the Tauri shell: this is the only window
    }
  }

  // `due`: the turn end is the one the main window marked; it is spent here, once.
  async function drainQueue(runId: string, status: string, due = false) {
    await parking // a message queued just before the turn ended may still be saving its images
    if (!queueStore.get(runId).items.length || !(await ownsQueue(runId))) return
    const engine = loadedRunEngine.value || currentRun.value?.engine || effectiveEngine.value
    const overBudget = status === 'done' && (await budgetIsOver(engine))
    if (currentRunId.value !== runId) return // switched away meanwhile: the chips wait
    if (editingQueuedId.value) saveQueuedEdit() // send what the chip shows, not the old text
    const item = due ? queueStore.takeDue(runId, overBudget) : queueStore.turnEnded(runId, { status, overBudget })
    if (!item) return
    // Another send (typed, remote, a conductor wake) already started the next
    // turn: this one waits for that turn to end.
    if (sendingFollowUp.value || turnBusy.value) {
      queueStore.requeue(runId, item, null)
      return
    }
    const { message, missing } = await outgoingOf(item)
    // Reading the images took a moment: wait again if a send or a switch came first.
    if (sendingFollowUp.value || turnBusy.value || currentRunId.value !== runId) {
      queueStore.requeue(runId, item, null)
      return
    }
    if (!message) {
      // Only images whose files are gone: dropped, so this turn end sends the next one.
      tellMissing(missing, true)
      return drainQueue(runId, status)
    }
    const result = await sendMessage(runId, () => message)
    if (result === 'sent') tellMissing(missing, false)
    else if (result === 'declined') queueStore.requeue(runId, item, 'budget')
    else if (result === 'failed') queueStore.requeue(runId, item, 'failed')
  }
  watch(
    () => (currentRunId.value && isDueToSend(runQueue.value, turnBusy.value || sendingFollowUp.value) ? currentRunId.value : null),
    (id) => { if (id) void drainQueue(id, 'done', true) },
    { immediate: true },
  )
  onUnmounted(live.onAnyDone((runId, _projectId, status) => {
    if (runId === currentRunId.value) void noticeQuota(runId, status)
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
    if (status !== 'done' && status !== 'cancelled' && status !== 'failed') return
    if (!(await ownsQueue(runId))) return
    const engine = loadedRunEngine.value || currentRun.value?.engine || effectiveEngine.value
    // The reset the app detected at the sidecar's exit, before this `run:done` (TR-06).
    const info = await invoke<LimitResumeInfo>('get_limit_resume', { runId }).catch(() => null)
    const over = status !== 'failed' && (await budgetIsOver(engine))
    if (!shouldNoticeQuota(status, over, info) || currentRunId.value !== runId) return
    if (await showQuotaNotice(engine, runId, info)) focusComposer()
  }

  // A chip's Send: now. While a turn runs it goes into that turn as a steer,
  // like the composer's Steer; with Steer off it waits for the turn to end.
  // `turnBusy`, not a bare `running`: a turn over with background tasks left
  // has nothing to steer (Codex refuses it) and takes a follow-up instead.
  async function sendQueuedNow(itemId: string) {
    const runId = currentRunId.value
    if (!runId || sendingFollowUp.value) return
    const item = queueStore.take(runId, itemId)
    if (!item) return
    const { message, missing } = await outgoingOf(item)
    if (sendingFollowUp.value || currentRunId.value !== runId) {
      queueStore.requeue(runId, item, null)
      return
    }
    if (!message) return tellMissing(missing, true)
    const steer = turnBusy.value && features.isOn('sessions.steer')
    const result = await sendMessage(runId, () => message, steer)
    if (result === 'sent') tellMissing(missing, false)
    else if (result === 'declined') queueStore.requeue(runId, item, 'budget')
    else if (result === 'failed') queueStore.requeue(runId, item, 'failed')
    else if (result === 'returned') await returnMessage(runId, message, 'steer', item)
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
    queuedEditText, startQueuedEdit, saveQueuedEdit, cancelQueuedEdit, refusedSlash, returnMessage,
  }
}
