// "Reading guide" on a PR Inbox card: a new run that guides the user through
// the PR (lib/prInboxGuide), started in plan mode in the background while the
// inbox stays on screen. Works in the main window and the PR Inbox window
// alike: plain commands, and the run's status comes back through `run:activated`.
import { useI18n } from 'vue-i18n'
import { usePrInboxStore, prKey, type PrInboxItem } from '@/stores/prInbox'
import { useRunsStore } from '@/stores/runs'
import { useConductorStore } from '@/stores/conductor'
import { errorText } from '@/lib/featureGate'
import { canStartGuide, startGuideRun } from '@/lib/prInboxGuide'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'

export function usePrInboxGuide() {
  const { t } = useI18n()
  const store = usePrInboxStore()
  const runsStore = useRunsStore()
  const conductorStore = useConductorStore()
  const { toast } = useToast()
  const { toastError } = useFeatureErrorToast()

  async function startGuide(item: PrInboxItem) {
    const key = prKey(item)
    if (!canStartGuide(item, store.guidingKeys.has(key))) return
    store.setGuiding(key, true)
    try {
      await startGuideRun(item, {
        loadPrompt: store.loadGuidePrompt,
        fetchGuide: (req) =>
          runsStore.fetchPr(req.projectId, req.repoId, req.number, undefined, true, req.title, req.accountId, req.purpose),
        onLinked: (runId) => store.linkGuide(key, runId),
        start: (runId, prompt, permissionMode) =>
          conductorStore.start(runId, prompt, { permissionModeOverride: permissionMode }),
      })
      toast.success(t('prInbox.guide.started', { repo: item.repo, number: item.number }))
    } catch (e) {
      toastError(e, { fallback: t('prInbox.guide.failed', { error: errorText(e, t) }) })
    } finally {
      store.setGuiding(key, false)
    }
  }

  return { startGuide }
}
