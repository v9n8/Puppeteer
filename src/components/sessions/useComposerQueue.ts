// Messages parked while a turn runs and sent one per turn end (UX-25); the
// rules are in the comment below. Split out of useRunComposer, which hands in
// the draft, the send and the composer state this needs.
import { ref, computed, onUnmounted, watch, type ComputedRef, type Ref } from 'vue'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { invoke } from '@/lib/tauri'
import { backendErrorText } from '@/lib/backendError'
import type { DraftQuote } from '@/lib/quote'
import { composerWindowLabel } from '@/lib/quoteAppend'
import { useQueueSender } from './useQueueSender'
import {
  emptyQueue, hasLiveWatch, isDueToSend, liveWatchAt, queuedOutgoing, queuedPreview, saveQueuedImages,
  withSteerId, type QueuedDraft, type QueuedImage, type QueuedMessage,
} from '@/lib/messageQueue'
import type { QueuedPicks } from '@/lib/queuedPicks'
import { composerEmptyBesides, returnedDraft, returnPlace } from '@/lib/steerReturn'
import { picksLabel, steerFits } from '@/lib/steerPicks'
import {
  AGENT_WAIT_GRACE_MS, agentWaitGraceDue, agentWaitStep, runningAgentCount, waitsOnAgents, type AgentWait,
} from '@/lib/agentWait'
import { codexUnsupportedSlash, puppeteerOwnedSlash, sideChatSlash, type OwnedSlash } from '@/lib/slashCommand'
import type { EditSession } from '@/lib/editResend'
import { shouldNoticeQuota, timeLabel, type LimitResumeInfo } from '@/lib/limitResume'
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
  /** The composer's side chat chips (SE-46): they go with the message like its quotes. */
  draftSideChats: Ref<string[]>
  sendMessage: (
    id: string, take: () => OutgoingMessage, steer?: boolean, picks?: QueuedPicks,
  ) => Promise<'sent' | 'declined' | 'failed' | 'returned'>
  budgetIsOver: (engine: string) => Promise<boolean>
  showQuotaNotice: (engine: string, runId?: string, info?: LimitResumeInfo | null) => Promise<boolean>
  focusComposer: () => void
  /** The composer's picks for a message queued on `runId` now (UX-172); null when not known. */
  queuePicks: (runId: string) => QueuedPicks | null
  /** Put a draft into the composer without saving it as the session's draft. */
  applyComposerDraft: (draft: ChatDraft) => void
  /** Open the model picker for a typed `/model` or `/effort` (useRunSettingsSlash); false: not yet (loading). */
  openForSlash: (cmd: OwnedSlash) => boolean
  /** Hand a typed `/btw` to the side chat (useSideChatSlash). */
  askFromSlash: (text: string) => void
}

export function useComposerQueue(core: RunSessionCore, deps: ComposerQueueDeps) {
  const {
    t, toast, live, features, currentRunId, currentRun, loadedRunEngine, effectiveEngine, session, runsStore, projectId,
  } = core
  const {
    turnBusy, sendingFollowUp, editingMessage, mentionOpen, slashOpen, followUpInput, pendingImages, pendingFiles,
    draftQuotes, draftSideChats, sendMessage, budgetIsOver, showQuotaNotice, focusComposer, applyComposerDraft, queuePicks,
    openForSlash, askFromSlash,
  } = deps

  // ── Message queue (UX-25) ─────────────────────────────────────────────────
  // While a turn runs, Queue (and Enter) parks the whole draft as a chip above
  // the composer instead of sending it. When the turn ends well, the first chip
  // goes out as a normal follow-up, one per turn end; a failed or cancelled
  // turn, or a blocked budget, keeps them all. Rules: lib/messageQueue; storage:
  // stores/messageQueue.
  //
  // Each message keeps the composer's picks from the moment it was queued
  // (model, permission mode, effort, style) and goes out with them (UX-172).
  // A turn end only marks the queue (the main window hears every run's
  // `run:done`, useMainWindowEvents): due, or held. Only the window that takes
  // this run's quotes (the session pop-out when open, else the main window)
  // sends a due queue's first message, once it shows the run; when no composer
  // shows it, the main window sends it in the background (useQueueAutoSend).
  // A message queued before picks were stored waits for this composer and goes
  // with its picks. A remote controller doesn't see or drain this queue.
  const queueStore = useMessageQueueStore()
  const runQueue = computed(() => (currentRunId.value ? queueStore.get(currentRunId.value) : emptyQueue()))
  const queuedMessages = computed(() =>
    runQueue.value.items.map((item, i) => ({
      id: item.id,
      text: item.draft.text,
      label: queuedPreview(item),
      attachments: item.draft.images.length + item.draft.files.length,
      picksLabel: picksLabel(item.picks, t),
      sendNowHeld: heldByPicks(item.picks),
      watchLabel: watchLabel(item, i),
      watched: !!shownWatchAt(item),
      sendNowStrong: !!shownWatchAt(item) && quotaBack.value,
    })),
  )

  // ── Sent at the quota reset (SE-15): the chip says when, or that the reset is unknown ──
  // Only the head fires: a time behind a head that will not go by itself is never reached.
  const shownWatchAt = (item: QueuedMessage) => (hasLiveWatch(runQueue.value) ? liveWatchAt(item) : null)
  function watchLabel(item: QueuedMessage, index: number): string {
    const at = shownWatchAt(item)
    if (at) return t('queueWatch.chipAt', { time: timeLabel(at) })
    const unknown = index === 0 && runQueue.value.hold === 'budget' && item.watch?.off === 'unknown'
    return unknown ? t('queueWatch.unknown') : ''
  }
  // The session moved to an account with quota left (its chip): Send now comes
  // first on a scheduled chip. Nothing goes out by itself before its time.
  const quotaBack = ref(false)
  watch(
    [currentRunId, () => currentRun.value?.claude_account_id, () => currentRun.value?.codex_account_id, () => hasLiveWatch(runQueue.value)],
    async () => {
      quotaBack.value = false
      const runId = currentRunId.value
      if (!runId || !hasLiveWatch(runQueue.value)) return
      const over = await budgetIsOver(loadedRunEngine.value || currentRun.value?.engine || effectiveEngine.value)
      if (currentRunId.value === runId) quotaBack.value = !over
    },
    { immediate: true },
  )
  function budgetNotice(): string {
    const at = liveWatchAt(runQueue.value.items[0])
    if (!at) return t('run.queueHeldBudget')
    return quotaBack.value ? t('queueWatch.quotaBack') : t('queueWatch.heldNotice', { time: timeLabel(at) })
  }
  // The turn end this composer's own chip edit held back (drainQueue): the chips
  // wait for that edit, not because the Session was closed. A drain past the
  // hold, a switch, a new turn or a chip sent by hand forgets it; a refused save
  // spends the mark but keeps this, so the notice stays while the run is shown.
  const editHeldTurnEnd = ref<string | null>(null)
  watch(turnBusy, (busy) => { if (busy) editHeldTurnEnd.value = null })
  // Background subagents the Queue waits for on the run on screen (BG-05), and
  // the fallback send armed once the last one ended with no turn running.
  const agentWait = ref<AgentWait>('none')
  let agentGrace: ReturnType<typeof setTimeout> | null = null
  function clearAgentGrace() {
    if (agentGrace) clearTimeout(agentGrace)
    agentGrace = null
  }
  function setAgentWait(state: AgentWait) {
    if (state === agentWait.value) return
    agentWait.value = state
    clearAgentGrace()
    if (state !== 'idle') return
    const runId = currentRunId.value
    agentGrace = setTimeout(() => {
      agentGrace = null
      if (!runId || currentRunId.value !== runId) return
      if (!agentWaitGraceDue(agentWait.value, session.value?.status, session.value?.background)) return
      agentWait.value = 'none' // first, so nothing else sends this wait's chip again
      void drainQueue(runId, 'done')
    }, AGENT_WAIT_GRACE_MS)
  }
  onUnmounted(clearAgentGrace)
  // Turn ends this composer is draining, per run: until the head goes or the drain
  // gives up, the chips are not "waiting" (the Session is open). A count, not a flag:
  // one drain can start another (drainIfDue from its own save, the missing-image
  // retry), and the first to finish must not bring the text back early.
  const drainsInFlight = ref<Record<string, number>>({})
  // Why the chips are still waiting, shown above them once no turn is running.
  const queueNotice = computed(() => {
    if (!runQueue.value.items.length || turnBusy.value || sendingFollowUp.value) return ''
    const hold = runQueue.value.hold
    if (hold === 'failed') return t('run.queueHeldFailed')
    if (hold === 'cancelled') return t('run.queueHeldCancelled')
    if (hold === 'budget') return budgetNotice()
    if (hold === 'steer') return t('run.queueHeldSteer')
    if (drainsInFlight.value[currentRunId.value ?? '']) return ''
    if (editHeldTurnEnd.value === currentRunId.value) return t('run.queueWaitingEdit')
    const bg = session.value?.background
    if (waitsOnAgents(session.value?.status, bg)) {
      const count = runningAgentCount(bg)
      return t('run.queueWaitingAgents', { count }, count)
    }
    // The last agent just ended: the chip goes at the wake turn's end or soon after.
    if (agentWait.value === 'idle') return ''
    return t('run.queueWaiting')
  })

  // A message keeps the model and effort it was sent or queued with, and a steer
  // cannot change the running turn's (UX-179): picks that differ wait for the turn
  // to end. With Steer off, Send now in a busy turn goes into the live process,
  // which cannot apply them either.
  function heldByPicks(picks: QueuedPicks | null | undefined): boolean {
    return turnBusy.value && !steerFits(currentRun.value, picks)
  }
  const composerSteerHeld = computed(() => !!currentRunId.value && heldByPicks(queuePicks(currentRunId.value)))

  /** Picks that don't fit the running turn: the draft goes to the Queue instead of steering. */
  function queueUnfitSteer(): boolean {
    if (!composerSteerHeld.value) return false
    if (handleQueue()) toast.info(t('run.steerHeldQueued'))
    return true
  }

  // Steer is checked against the turn's model and effort, which the backend writes
  // on the run's row when the turn starts (resume_run); this list only learns them
  // from list_runs. Read it again once a turn runs and no send of this composer is
  // still starting it: after our own resume (the row is written by then), a turn
  // another surface started, or a busy session shown.
  watch(
    () => (turnBusy.value && !sendingFollowUp.value ? currentRunId.value : null),
    (id) => {
      if (!id || !projectId.value) return
      runsStore.refreshMeta(projectId.value).catch((e) => console.warn('[composer] run list refresh failed', e))
    },
    { immediate: true },
  )

  // `/model` and `/effort` open the model picker instead (useRunSettingsSlash): only
  // the command text goes, images, files and quotes stay. While the session
  // loads the picker cannot open: the text stays too, and is still not sent. A typed command Codex
  // cannot run (/init, /clear, /usage) is not sent or queued: a notice says so
  // and the text stays in the composer. `/btw` goes to the side chat at once,
  // even while a turn runs, and is never queued. `fromComposer` false: a queued
  // chip's text, so the composer's draft is not touched.
  function refusedSlash(text: string, fromComposer = true): boolean {
    if (sideChatSlash(text)) {
      if (fromComposer) askFromSlash(text)
      else toast.info(t('run.sideChat.slashNotQueued'))
      return true
    }
    const owned = puppeteerOwnedSlash(text)
    if (owned) {
      if (openForSlash(owned) && fromComposer) followUpInput.value = ''
      return true
    }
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
    // A synced session is never written to: its prompts go to a fork (useMirroredSend).
    if (!id || sendingFollowUp.value || editingMessage.value || currentRun.value?.mirrored) return
    const draft = {
      text: followUpInput.value,
      images: pendingImages.value.map(({ media_type, data }) => ({ media_type, data })),
      files: pendingFiles.value.map(({ name, path }) => ({ name, path })),
      quotes: draftQuotes.value,
      sideChats: draftSideChats.value,
    }
    if (!draft.text.trim() && !draft.images.length && !draft.files.length && !draft.quotes.length && !draft.sideChats.length) return
    if (refusedSlash(draft.text)) return
    // One at a time, so a message without images can't overtake one still saving.
    // Its picks are read now: they may change while its images save.
    const picks = queuePicks(id)
    parking = parking.then(() => park(id, draft, picks)).catch((e) => { toast.error(t('errors.session.queueFailed'), undefined, undefined, backendErrorText(e, t)) })
    followUpInput.value = ''
    pendingImages.value = []
    pendingFiles.value = []
    draftQuotes.value = []
    draftSideChats.value = []
    return true
  }

  // Queue a draft once its pasted images are saved to files under the run's
  // paste folder: the queue in localStorage keeps their paths, not the base64.
  let parking = Promise.resolve()
  async function park(runId: string, draft: QueuedDraft, picks: QueuedPicks | null) {
    queueStore.enqueue(runId, { ...draft, images: await savedImages(runId, draft.images) }, picks)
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
      {
        text: followUpInput.value, images: pendingImages.value, files: pendingFiles.value, quotes: draftQuotes.value,
        sideChats: draftSideChats.value,
      },
      sentQuoteIds, new Set(message.sideChats),
    )
    if (returnPlace({ fromQueue: !!item, sameRunOnScreen, composerEmpty }) === 'composer') {
      applyComposerDraft(returnedDraft(message))
      if (hold === 'steer') toast.info(t('run.steerReturnedComposer'))
      return
    }
    // Its quote cards and side chat chips leave the composer with it.
    if (!item && sameRunOnScreen) {
      draftQuotes.value = draftQuotes.value.filter((q) => !sentQuoteIds.has(q.id))
      draftSideChats.value = draftSideChats.value.filter((s) => !message.sideChats?.includes(s))
    }
    const picks = item ? null : queuePicks(runId)
    const fresh = { id: crypto.randomUUID(), draft: returnedDraft(message), ...(picks ? { picks } : {}) }
    const back = withSteerId(item ?? fresh, message.steerId)
    // First and held at once, its images still inline: saving them takes an
    // IPC, and a turn end meanwhile would send an older chip ahead of it.
    queueStore.requeue(runId, back, hold)
    if (hold === 'steer') toast.info(t('run.steerReturnedQueue'))
    if (!item && back.draft.images.length) queueStore.setImages(runId, back.id, await savedImages(runId, back.draft.images))
  }

  // The message to send, its saved images read back from their files. The toast
  // waits for the send (tellMissing): an item put back in the queue would tell twice.
  function outgoingOf(item: QueuedMessage): Promise<{ message: OutgoingMessage | null; missing: number }> {
    return queuedOutgoing(item, async (path) => (await invoke<{ data: string }>('read_file_base64', { path })).data)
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

  // `due`: the turn end is a stored mark (the main window's, or one kept for an open edit below); it is spent here, once.
  async function drainQueue(runId: string, status: string, due = false) {
    const inFlight = drainsInFlight.value
    inFlight[runId] = (inFlight[runId] ?? 0) + 1
    try {
      await drainTurnEnd(runId, status, due)
    } finally {
      if (--inFlight[runId] <= 0) delete inFlight[runId]
    }
  }
  async function drainTurnEnd(runId: string, status: string, due: boolean) {
    await parking // a message queued just before the turn ended may still be saving its images
    if (!queueStore.get(runId).items.length || !(await ownsQueue(runId))) return
    const engine = loadedRunEngine.value || currentRun.value?.engine || effectiveEngine.value
    const overBudget = status === 'done' && (await budgetIsOver(engine))
    if (currentRunId.value !== runId) return // switched away meanwhile: the chips wait
    // An open edit the composer would refuse waits for the user to close it:
    // no menu or toast from a turn end, and not the old text the user deleted.
    // The turn end stays marked, so closing it without a refusal sends as this
    // turn end would (drainIfDue); a refused save spends it: the chips wait for the user.
    const edit = editingQueuedId.value ? queuedEditText.value : null
    if (edit !== null && (puppeteerOwnedSlash(edit) || sideChatSlash(edit) || codexUnsupportedSlash(engine, edit))) {
      if (!due) queueStore.markTurnEnd(runId, status) // the background-task turn end has no mark of its own
      // A turn started while this drain awaited its checks is not held by the edit; its own end sets this again.
      if (!turnBusy.value) editHeldTurnEnd.value = runId
      return
    }
    editHeldTurnEnd.value = null
    if (edit !== null) saveQueuedEdit() // send what the chip shows, not the old text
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
    const result = await sendMessage(runId, () => message, false, item.picks)
    if (result === 'sent') tellMissing(missing, false)
    else if (result === 'declined') queueStore.requeue(runId, item, 'budget')
    else if (result === 'failed') queueStore.requeue(runId, item, 'failed')
  }
  // The due watcher only fires when its value changes: a chip edit that held
  // back a turn end calls this once it closes. Called from inside drainQueue
  // (its save of a plain edit) it takes nothing: the caller spends the mark
  // right after, before this drain gets past `await parking`.
  function drainIfDue() {
    const id = currentRunId.value
    if (id && isDueToSend(runQueue.value, turnBusy.value || sendingFollowUp.value)) void drainQueue(id, 'done', true)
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
  // Background subagents hold that send (BG-05): their results come back as a
  // wake turn, so the chip goes at that turn's end, at `run:done` (due path), or
  // after a fallback wait when neither comes (lib/agentWait). A run opened
  // (mount, switch, reload) while its subagents run waits on them from the
  // start; that first snapshot never sends.
  watch(
    [currentRunId, () => session.value?.background, () => session.value?.status],
    ([id, bg, status], old) => {
      const [prevId, prevBg] = old ?? []
      if (!id || id !== prevId) {
        setAgentWait(id ? agentWaitStep('none', status, null, bg).state : 'none')
        return
      }
      const step = agentWaitStep(agentWait.value, status, prevBg, bg)
      setAgentWait(step.state)
      if (step.drain) void drainQueue(id, 'done')
    },
    { immediate: true },
  )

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
    // None offered while a message waits for the reset: it goes then instead (SE-15).
    const info = hasLiveWatch(queueStore.get(runId))
      ? null
      : await invoke<LimitResumeInfo>('get_limit_resume', { runId }).catch(() => null)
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
    // Held, it stays where it is and goes out by itself at the turn end.
    const queued = queueStore.get(runId).items.find((i) => i.id === itemId)
    if (queued && heldByPicks(queued.picks)) {
      toast.info(t('run.queuedHeldPicks'))
      return
    }
    const item = queueStore.take(runId, itemId)
    if (!item) return
    editHeldTurnEnd.value = null // sent by hand: the edit no longer holds the chips (take drops the mark too)
    const { message, missing } = await outgoingOf(item)
    // A turn may have started while its images were read.
    const held = heldByPicks(item.picks)
    if (held || sendingFollowUp.value || currentRunId.value !== runId) {
      queueStore.requeue(runId, item, null)
      if (held) toast.info(t('run.queuedHeldPicks'))
      return
    }
    if (!message) return tellMissing(missing, true)
    const steer = turnBusy.value && features.isOn('sessions.steer')
    const result = await sendMessage(runId, () => message, steer, item.picks)
    if (result === 'sent') tellMissing(missing, false)
    else if (result === 'declined') queueStore.requeue(runId, item, 'budget')
    else if (result === 'failed') queueStore.requeue(runId, item, 'failed')
    else if (result === 'returned') await returnMessage(runId, message, 'steer', item)
  }

  function removeQueuedMessage(itemId: string) {
    if (currentRunId.value) queueStore.remove(currentRunId.value, itemId)
  }

  // Inline edit of one chip's text (its attachments stay), only in the window that
  // sends this run's Queue (UX-210): in another one (main while the run's pop-out is
  // open) the sending window's turn end would send the old text over the edit.
  const chipsEditable = useQueueSender(currentRunId)
  const editingQueuedId = ref<string | null>(null)
  const queuedEditText = ref('')
  function startQueuedEdit(itemId: string) {
    const msg = queuedMessages.value.find((m) => m.id === itemId)
    if (!msg || !chipsEditable.value) return
    editingQueuedId.value = itemId
    queuedEditText.value = msg.text
  }
  // A chip edited to a command the composer refuses keeps its old text. When this
  // edit held the turn end, the refused save spends it: the chips wait for the user
  // (UX-192 S5), so showing the run again (a switch back, a reload, a pop-out)
  // sends nothing by itself.
  function saveQueuedEdit() {
    const itemId = editingQueuedId.value
    const runId = currentRunId.value
    editingQueuedId.value = null
    if (!itemId || !runId) return
    if (refusedSlash(queuedEditText.value, false)) {
      if (editHeldTurnEnd.value === runId) queueStore.dropDue(runId)
      return
    }
    queueStore.edit(runId, itemId, queuedEditText.value)
    drainIfDue()
  }
  function cancelQueuedEdit() {
    editingQueuedId.value = null
    drainIfDue()
  }
  watch(currentRunId, () => { editingQueuedId.value = null; editHeldTurnEnd.value = null })
  // The role moved to another window (the run popped out) with an edit open: it
  // closes as a blur would, saved or the old text kept for a refused command.
  watch(chipsEditable, (editable) => { if (!editable && editingQueuedId.value) saveQueuedEdit() })

  return {
    queueStore, queuedMessages, queueNotice, handleQueue, sendQueuedNow, removeQueuedMessage, chipsEditable,
    editingQueuedId, queuedEditText, startQueuedEdit, saveQueuedEdit, cancelQueuedEdit, refusedSlash, returnMessage,
    composerSteerHeld, queueUnfitSteer, agentWait,
  }
}
