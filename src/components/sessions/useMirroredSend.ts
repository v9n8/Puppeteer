// A prompt typed on a session synced from the CLI goes to a fork (Fork and
// send): the app never writes into the CLI's session (the backend refuses to
// resume it, lib/mirroredSession). One confirm, then the fork is made with the
// whole conversation, opened (the main window; a session pop-out stays on its
// one session, as for any fork), and gets the prompt through the same send a
// follow-up takes. The synced card keeps receiving the CLI's turns; its draft
// is emptied once the prompt left it. Split out of useRunComposer, which calls
// `intercept` on a send and `refusesCommand` before a session command.
import type { Ref } from 'vue'
import { useConfirm } from '@/composables/useConfirm'
import { continuedDialog, continuedElsewhere, forkSendMessage, isMirroredRun } from '@/lib/mirroredSession'
import { outgoingPrompt } from '@/lib/outgoingPrompt'
import { resumeArgsOf, type QueuedPicks } from '@/lib/queuedPicks'
import type { DraftQuote } from '@/lib/quote'
import { forkErrorKey } from '@/lib/runFork'
import { backendErrorText } from '@/lib/backendError'
import type { StreamEntry } from '@/lib/streamEvents'
import type { ForkOutcome, RunRecord } from '@/stores/runs'
import { useComposerDelivery, type OutgoingMessage } from './useComposerDelivery'
import type { useComposerChips } from './useComposerChips'
import type { RunLog } from './useRunLog'
import type { RunSessionCore } from './useRunSessionCore'

export interface MirroredSendDeps {
  /** The budget check a send makes first; null = the user declined. */
  preflightBudget: (engine: string) => Promise<boolean | null>
  /** Give a message that was not sent back (useComposerQueue): into the composer, else the run's first chip. */
  returnMessage: (runId: string, message: OutgoingMessage, hold: 'failed') => Promise<void>
  draftQuotes: Ref<DraftQuote[]>
  draftSideChats: Ref<string[]>
  /** The composer's busy flag: set for the whole fork-and-send, as for any send. */
  sendingFollowUp: Ref<boolean>
  mentionRefs: {
    referenceBlocks: (text: string, opts?: { sideChats?: boolean }) => string[]
    sideChatRefCount: (text: string, sideChats?: readonly string[]) => number
  }
}

export function useMirroredSend(
  core: RunSessionCore,
  log: RunLog,
  chips: Pick<ReturnType<typeof useComposerChips>, 'picksNow' | 'carryPicks'>,
  deps: MirroredSendDeps,
) {
  const { t, toast, runsStore, draftsStore, live, projectId, currentRun, currentRunId, isSessionWindow } = core
  const { confirm, notify } = useConfirm()

  // The fork's follow-up, as the background send of a queued message goes:
  // with the picks the synced card's composer showed.
  const { deliver } = useComposerDelivery({
    live, runsStore, currentRunId, noteSentQuotes: log.noteSentQuotes, loadQuotes: log.loadQuotes,
    async resume(id, prompt, _runEngine, override, picks) {
      if (!picks) throw new Error('no picks')
      const row = runsStore.runs.find((r) => r.id === id)
      const before = row?.status ?? 'done'
      live.setStatus(id, 'running')
      if (row) row.status = 'running'
      const a = resumeArgsOf(picks, prompt)
      await runsStore.resumeRun(id, a.permissionMode, a.model, override, a.effort, a.style).catch((e) => {
        live.setStatus(id, before)
        if (row) row.status = before
        throw e
      })
    },
  })

  /**
   * A send from the composer, `take` handing over its message: true when it
   * was handled here (the session on screen is synced), so the caller sends
   * nothing itself. The caller has checked there is something to send.
   */
  async function intercept(take: () => OutgoingMessage): Promise<boolean> {
    const run = currentRun.value
    if (!run || !isMirroredRun(run)) return false
    if (deps.sendingFollowUp.value) return true
    // Busy as for any send: the composer is locked, so nothing typed or
    // quoted meanwhile is left behind or sent twice, and Send cannot fork again.
    deps.sendingFollowUp.value = true
    try {
      await forkAndSend(run, take)
    } finally {
      deps.sendingFollowUp.value = false
    }
    return true
  }

  /** A session command (e.g. Compact) on a synced session: refused with a notice, it never reaches the CLI's session. */
  function refusesCommand(): boolean {
    if (!isMirroredRun(currentRun.value)) return false
    toast.info(t('mirroredSession.commandRefused'))
    return true
  }

  // Every way out before `take` leaves the draft as it was.
  async function forkAndSend(run: RunRecord, take: () => OutgoingMessage) {
    // The picks the composer shows; none while its selection is loading.
    const picks = chips.picksNow(run.id)
    if (!picks) return
    const ok = await confirm({
      title: t('mirroredSession.confirm.title'),
      message: forkSendMessage(run, t),
      confirmLabel: t('mirroredSession.confirm.forkAndSend'),
      cancelLabel: t('common.cancel'),
      variant: 'primary',
      focusConfirm: true,
    })
    if (!ok) return
    const override = await deps.preflightBudget(picks.engine)
    if (override === null) return
    let outcome: ForkOutcome
    try {
      outcome = await runsStore.forkRun(run.id)
    } catch (e) {
      await forkRefused(e)
      return
    }
    const fork = outcome.run
    chips.carryPicks(run.id, fork.id)
    toast.success(t(outcome.conversation ? 'run.fork.done' : 'run.fork.doneWithoutConversation'))
    if (currentRunId.value !== run.id) {
      // Moved to another session meanwhile: its composer is not the one to take from.
      await refreshRuns()
      toast.info(t('mirroredSession.leftDuringFork'))
      return
    }
    // Its side chat chips stay behind: the fork cannot read them.
    const { sideChats, ...message } = take()
    // Only the quotes that went with it (as a follow-up does).
    const taken = new Set(message.quotes.map((q) => q.id))
    deps.draftQuotes.value = deps.draftQuotes.value.filter((q) => !taken.has(q.id))
    deps.draftSideChats.value = []
    // Stored too: opening the fork below switches the composer before its draft
    // watcher would save the emptied one under the synced session.
    draftsStore.clear(run.id)
    // The fork is another session: the synced session's side chats are not its own, `session_read` refuses them.
    if (deps.mentionRefs.sideChatRefCount(message.text, sideChats)) toast.info(t('run.sideChat.refDroppedOnFork'))
    const prompt = outgoingPrompt(message, t('run.attachFileLabel'), deps.mentionRefs.referenceBlocks(message.text, { sideChats: false }))
    await sendToFork(fork.id, message, prompt, override, picks)
  }

  // The fork is made either way; a failed list refresh only delays it in History.
  async function refreshRuns() {
    try {
      await runsStore.fetchRuns(projectId.value)
    } catch (e) {
      toast.error(t('errors.session.loadSessionsFailed'), undefined, undefined, backendErrorText(e, t))
    }
  }

  async function sendToFork(forkId: string, message: OutgoingMessage, prompt: string, override: boolean, picks: QueuedPicks) {
    try {
      await runsStore.fetchRuns(projectId.value)
      if (!isSessionWindow) await log.loadRunLog(forkId)
      await live.startListening(forkId, projectId.value)
      // On screen it is echoed at once, as a follow-up is; a pop-out gets the
      // backend's echo when the fork is opened.
      let sent: StreamEntry = { kind: 'user', text: prompt }
      if (currentRunId.value === forkId) {
        log.seedLiveFromHistory(forkId, live.ensure(forkId, projectId.value))
        log.clearHistoryView()
        sent = live.pushUser(forkId, projectId.value, prompt, message.images)
      }
      await deliver(forkId, {
        prompt, images: message.images, quotes: message.quotes, override, steer: false, running: false, sent,
        runEngine: picks.engine, picks,
      })
    } catch (e) {
      toast.error(t('run.sendFailed', { error: backendErrorText(e, t) }))
      // Nothing lost: it waits in the fork's composer (or first chip) for another try.
      await deps.returnMessage(forkId, message, 'failed')
    }
  }

  async function forkRefused(e: unknown) {
    const continued = continuedElsewhere(e)
    if (!continued) {
      const key = forkErrorKey(e)
      toast.error(t(key ?? 'errors.session.forkFailed'), undefined, undefined, key ? undefined : backendErrorText(e, t))
      return
    }
    const { message, openRunId } = continuedDialog(continued, !isSessionWindow)
    const title = t('mirroredSession.continued.title')
    if (!openRunId) {
      await notify({ title, message: t(message), closeLabel: t('common.close'), variant: 'primary' })
      return
    }
    const open = await confirm({
      title,
      message: t(message),
      confirmLabel: t('mirroredSession.continued.open'),
      cancelLabel: t('common.close'),
      variant: 'primary',
    })
    if (open) await log.loadRunLog(openRunId).catch((err) => toast.error(t('errors.session.loadLogFailed'), undefined, undefined, backendErrorText(err, t)))
  }

  return { intercept, refusesCommand }
}
