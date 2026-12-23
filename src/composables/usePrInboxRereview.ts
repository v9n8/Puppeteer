// "Re-review" on a PR Inbox card: the PR got new commits since its review, so
// re-fetch its task file and continue the same review session with the
// re-review prompt (lib/prInboxRereview). Works in the main window and the PR
// Inbox window alike: plain commands, and the run's status comes back through
// `run:activated`.
import { useI18n } from 'vue-i18n'
import { usePrInboxStore, prKey, type PrInboxItem } from '@/stores/prInbox'
import { useRunsStore } from '@/stores/runs'
import { useProjectsStore } from '@/stores/projects'
import { useAppSettingsStore } from '@/stores/appSettings'
import { composerDefaults } from '@/lib/composerChips'
import { errorText } from '@/lib/featureGate'
import { canRereview } from '@/lib/prInboxFilters'
import { rereviewRun } from '@/lib/prInboxRereview'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'

/**
 * `runStatus`: the linked run's effective status (live wins over the DB
 * snapshot). `noteRunning`: mark the run running in that live status, which
 * may still hold the previous turn's `done` until `run:activated` arrives.
 */
export function usePrInboxRereview(
  runStatus: (item: PrInboxItem) => string | null,
  noteRunning: (runId: string) => void,
) {
  const { t } = useI18n()
  const store = usePrInboxStore()
  const runsStore = useRunsStore()
  const projectsStore = useProjectsStore()
  const appSettings = useAppSettingsStore()
  const { toast } = useToast()
  const { toastError } = useFeatureErrorToast()

  // The mode the first review ran with (PrInboxView's startReview): a resume
  // without one falls back to a default that may be looser.
  async function permissionModeFor(projectId: string): Promise<string | undefined> {
    // This window may not have loaded the projects yet.
    if (!projectsStore.projects.some((p) => p.id === projectId)) await projectsStore.fetchProjects().catch(() => {})
    const project = projectsStore.projects.find((p) => p.id === projectId)
    return composerDefaults({ settings: appSettings.settings, project: project?.session_defaults }).permissionMode
  }

  async function rereview(item: PrInboxItem) {
    const key = prKey(item)
    if (!canRereview(item, runStatus(item), store.reviewingKeys.has(key))) return
    const runId = item.existing_run_id!
    store.setReviewing(key, true)
    try {
      await rereviewRun(runId, await permissionModeFor(item.project_id!), item.reviewed_head_sha, {
        loadPrompt: store.loadRereviewPrompt,
        resumeRun: (id, mode) => runsStore.resumeRun(id, mode),
        refetchRun: (id) => runsStore.refetchRun(id),
        sendUserMessage: (id, prompt) => runsStore.sendUserMessage(id, prompt),
        restoreReviewedHead: store.restoreReviewedHead,
        onStarted: (id) => {
          store.markRereviewStarted(key)
          noteRunning(id)
        },
      })
      toast.success(t('prInbox.rereviewStarted', { repo: item.repo, number: item.number }))
    } catch (e) {
      // The flag stays: the user can retry or open the run.
      toastError(e, { fallback: t('prInbox.rereviewFailed', { error: errorText(e, t) }) })
    } finally {
      store.setReviewing(key, false)
    }
  }

  return { rereview }
}
