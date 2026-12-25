// "Send at HH:MM" in the budget dialog of a follow-up (SE-15): over the quota,
// the user may keep the message for the reset instead of overriding. It
// becomes a queue chip held for the budget, with its time (lib/messageQueue);
// the main window sends it then (composables/useQueueWatch). Nothing is
// echoed and no turn starts now.
import type { Ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { invoke } from '@/lib/tauri'
import type { DraftQuote } from '@/lib/quote'
import { canSchedule, saveQueuedImages } from '@/lib/messageQueue'
import { timeLabel, type LimitResumeInfo } from '@/lib/limitResume'
import { budgetDialogResult, resolveReset, watchAtFromReset } from '@/lib/queueWatch'
import { runBudgetStatus } from '@/lib/runBudget'
import { sameSelection } from '@/lib/sessionSelection'
import { returnedDraft } from '@/lib/steerReturn'
import { useConfirm } from '@/composables/useConfirm'
import { useMessageQueueStore } from '@/stores/messageQueue'
import type { RunSessionCore } from './useRunSessionCore'
import type { useComposerChips } from './useComposerChips'
import type { OutgoingMessage } from './useComposerDelivery'

export function useQueueSchedule(
  core: RunSessionCore,
  chips: Pick<ReturnType<typeof useComposerChips>, 'picksNow'>,
  draftQuotes: Ref<DraftQuote[]>,
  draftSideChats: Ref<string[]>,
) {
  const { t, toast, currentRunId, currentStatus, projectId, selection } = core
  const { locale } = useI18n()
  const { choose } = useConfirm()
  const queueStore = useMessageQueueStore()

  /**
   * Over the budget with a known reset: ask Send at / Send now / Cancel.
   * Undefined when no reset is known (the caller asks as before); else the
   * override flag, or null when nothing is to be sent now (declined, or kept
   * for the reset, `take` then already called).
   */
  async function offerSchedule(
    engine: string, over: string | null, take: () => OutgoingMessage,
  ): Promise<boolean | null | undefined> {
    const runId = currentRunId.value
    const choice = selection.value
    // A fetched session's first message launches it: there is no session to queue on yet.
    if (!runId || currentStatus.value === 'fetched') return undefined
    // A returned steer or a failed send waits for the user: a time must not send it behind their back.
    if (!canSchedule(queueStore.get(runId))) return undefined
    const at = watchAtFromReset(await resolveReset({
      limitResume: () => invoke<LimitResumeInfo>('get_limit_resume', { runId }),
      budget: () => runBudgetStatus(engine, runId, projectId.value),
    }, Date.now()))
    if (!at) return undefined
    const time = timeLabel(at, locale.value)
    const pick = await choose({
      title: t('run.budgetExceededTitle'),
      message: `${over ?? t('queueWatch.dialogMessage')}\n${t('queueWatch.dialogHint', { time })}`,
      confirmLabel: t('queueWatch.sendAt', { time }),
      altLabel: t('queueWatch.sendNow'),
      variant: 'primary',
    })
    const result = budgetDialogResult(pick, at)
    if (result === true || result === null) return result
    // Another session meanwhile: the composer holds its draft now, not this one.
    // Or the queue came to wait for the user meanwhile: the draft stays in the composer.
    if (!sameSelection(choice, selection.value) || !canSchedule(queueStore.get(runId))) return null
    await scheduleMessage(runId, take(), result.at)
    return null
  }

  async function scheduleMessage(runId: string, message: OutgoingMessage, at: string) {
    const draft = returnedDraft(message)
    const id = queueStore.schedule(runId, draft, chips.picksNow(runId), at)
    // Its quote cards and side chat chips leave the composer with it.
    const kept = new Set(message.quotes.map((q) => q.id))
    draftQuotes.value = draftQuotes.value.filter((q) => !kept.has(q.id))
    draftSideChats.value = draftSideChats.value.filter((s) => !message.sideChats?.includes(s))
    // The user's own message goes at the reset: TR-06's fixed "Continue" must not go too.
    invoke('cancel_limit_resume', { runId }).catch((e) => console.warn('[queueSchedule] could not cancel the continue', runId, e))
    if (!draft.images.length) return
    // Queued first with its images inline, then saved to files, as a returned steer is.
    const saved = await saveQueuedImages(draft.images, (image) =>
      invoke<string>('save_pasted_image', { runId, mediaType: image.media_type, data: image.data }))
    if (saved.failed) toast.error(t('run.queueImageNotSaved'))
    queueStore.setImages(runId, id, saved.images)
  }

  return { offerSchedule }
}
