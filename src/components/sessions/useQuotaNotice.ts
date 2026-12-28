// Quota reached (V3-36): the app only tells which window is over and which
// other account is still usable; the user switches in the model picker's
// Account menu. The facts come from the stored plan snapshots
// (lib/quotaNotice); this file adds the run's accounts and the sentences.
// TR-06: when the app knows when the quota resets, the notice offers
// "Continue at HH:MM" (lib/limitResume).
import type { Ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { invoke } from '@/lib/tauri'
import { usageWindows } from '@/lib/usageRing'
import { runBudgetIsOver } from '@/lib/runBudget'
import { noticeChoice, timeLabel, type LimitResumeInfo } from '@/lib/limitResume'
import { quotaAlternatives, quotaNoticeText, type QuotaAccount, type QuotaNoticeParts } from '@/lib/quotaNotice'
import { isMirroredRun } from '@/lib/mirroredSession'
import { backendErrorText } from '@/lib/backendError'
import { useConfirm } from '@/composables/useConfirm'
import type { DraftQuote } from '@/lib/quote'
import type { RunSessionCore } from './useRunSessionCore'
import type { useComposerChips } from './useComposerChips'
import type { OutgoingMessage } from './useComposerDelivery'
import { useQueueSchedule } from './useQueueSchedule'

interface QuotaFacts {
  account: string
  parts: QuotaNoticeParts
}

export function useQuotaNotice(
  core: RunSessionCore,
  chips: ReturnType<typeof useComposerChips>,
  /** Usage row of the account the session runs `engine` on (the chip's account). */
  runUsageKey: (engine: string) => string,
  /** The composer's quote cards: a message kept for the quota reset takes its own (SE-15). */
  draftQuotes: Ref<DraftQuote[]>,
  /** Its side chat chips, taken the same way (SE-46). */
  draftSideChats: Ref<string[]>,
) {
  const { t, currentRun, currentRunId, projectId, runsStore, claudeStore, codexStore, toast } = core
  const { notify, confirm } = useConfirm()
  const { locale } = useI18n()
  const { offerSchedule } = useQueueSchedule(core, chips, draftQuotes, draftSideChats)

  // Only the run's own engine: a started run cannot move to another engine's account.
  async function quotaFacts(engine: string): Promise<QuotaFacts | null> {
    if (!currentRun.value || currentRun.value.engine !== engine) return null
    const accounts: QuotaAccount[] = engine === 'codex'
      ? codexStore.accounts.map((acc) => ({ value: acc.id, label: acc.label, usageKey: `codex:${acc.id}` }))
      : claudeStore.accounts.map((acc) => ({ value: acc.id, label: acc.label, usageKey: `claude:${acc.id}` }))
    const currentKey = runUsageKey(engine)
    await Promise.all([...new Set([currentKey, ...accounts.map((acc) => acc.usageKey)])].map(chips.loadUsage))
    const snapshots = chips.usageSnapshots.value
    const thresholds = chips.usageThresholds.value
    const now = Date.now()
    const best = quotaAlternatives(accounts, currentKey, snapshots, thresholds, now)[0]
    const parts = quotaNoticeText(
      usageWindows(snapshots[currentKey], now),
      best ? { account: best, windows: usageWindows(snapshots[best.usageKey], now) } : null,
      thresholds,
    )
    if (!parts) return null
    const account = accounts.find((acc) => acc.usageKey === currentKey)?.label
      ?? (engine === 'codex' ? t('run.globalCodexAccount') : t('run.globalClaudeAccount'))
    return { account, parts }
  }

  function usedSentence({ account, parts }: QuotaFacts): string {
    return t('run.quotaNotice.used', { account, percent: parts.percent, window: windowName(parts) })
  }
  const windowName = (parts: QuotaNoticeParts) => t(parts.window === '5h' ? 'run.accountMenu.fiveHour' : 'run.accountMenu.week')

  function alternativeSentence({ account, parts }: QuotaFacts): string {
    if (!parts.other) return ''
    const key = parts.other.percent == null ? 'run.quotaNotice.alternativeNoFigure' : 'run.quotaNotice.alternative'
    return t(key, { other: parts.other.label, percent: parts.other.percent, account })
  }

  // Body of the "Budget exceeded" confirm; null when no window explains it.
  async function budgetOverMessage(engine: string): Promise<string | null> {
    const facts = await quotaFacts(engine)
    if (!facts) return null
    const { account, parts } = facts
    return t(parts.limit > 0 ? 'run.budgetOverMessage' : 'run.budgetOverMessageNoLimit', {
      account,
      percent: parts.percent,
      window: windowName(parts),
      limit: parts.limit,
      alternative: parts.other ? ` ${alternativeSentence(facts)}` : '',
    })
  }

  // Preflight the run-blocking guardrail for `engine` BEFORE the UI echoes the
  // user's message or flips a run into "running". Returns the override flag to
  // pass to the backend (false = under budget, true = user chose to proceed
  // anyway), or `null` when the user declines — in which case the caller must
  // abort without touching the timeline. The dialog says which window is over
  // and which other account is usable; switching is the user's own move (V3-36).
  // `take` (a follow-up's message): with a known reset the dialog also offers
  // to send it then (useQueueSchedule); kept for the reset, it returns null too.
  async function preflightBudget(engine: string, take?: false | (() => OutgoingMessage)): Promise<boolean | null> {
    if (!(await runBudgetIsOver(engine, currentRunId.value, projectId.value))) return false
    const over = await budgetOverMessage(engine)
    const scheduled = take ? await offerSchedule(engine, over, take) : undefined
    if (scheduled !== undefined) return scheduled
    const proceed = await confirm({
      title: t('run.budgetExceededTitle'),
      message: over ?? t('run.budgetConfirmMessage'),
      confirmLabel: t('run.continue'),
      variant: 'primary',
    })
    return proceed ? true : null
  }

  // After a turn tipped the account over, or the plan quota blocked it: tell,
  // with a single Close, or with "Continue at HH:MM" when the reset is known
  // and not armed yet. Resolves once closed; false when nothing was shown.
  async function showQuotaNotice(engine: string, runId?: string, info?: LimitResumeInfo | null): Promise<boolean> {
    const facts = await quotaFacts(engine)
    // A synced session never continues in the app (its prompts go to a fork): nothing to arm.
    const resumable = runId && !isMirroredRun(runsStore.runs.find((r) => r.id === runId))
    const choice = resumable ? noticeChoice(info) : 'none'
    if (!facts && choice === 'none') return false
    const time = timeLabel(info?.resume_at ?? info?.reset_at, locale.value)
    const title = facts ? t('run.quotaNotice.title', { account: facts.account }) : t('limitResume.blockedTitle')
    const told = facts
      ? [usedSentence(facts), alternativeSentence(facts)].filter(Boolean).join(' ')
      : t('limitResume.blockedMessage', { time })
    if (choice === 'offer' && runId) {
      const take = await confirm({
        title,
        message: told,
        confirmLabel: t('limitResume.continueAt', { time }),
        cancelLabel: t('common.close'),
        variant: 'primary',
      })
      if (take) await invoke('arm_limit_resume', { runId }).catch((e) => toast.error(t('errors.session.limitResumeArmFailed'), undefined, undefined, backendErrorText(e, t)))
      return true
    }
    await notify({
      title,
      message: choice === 'armed' ? `${told} ${t('limitResume.armedSentence', { time })}` : told,
      closeLabel: t('common.close'),
      variant: 'primary',
    })
    return true
  }

  return { budgetOverMessage, preflightBudget, showQuotaNotice }
}
