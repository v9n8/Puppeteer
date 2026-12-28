// A click on a session or side chat chip of a sent prompt (SE-48,
// lib/sentPromptRefs): shown where it lives. A side chat opens in its main
// session's panel (or its own window); one kept as a session since opens as
// that session. One this device does not have (a synced copy of a prompt sent
// elsewhere, a closed or trashed one) says so instead of doing nothing.
// Desktop only: provided to the run log by components/streamLogDesktopParts.
import { emit } from '@tauri-apps/api/event'
import { useToast } from '@/composables/useToast'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { WINDOW_OPEN_RUN, type WindowOpenRun } from '@/lib/sessionLinks'
import type { SentRunRef } from '@/lib/sentPromptRefs'
import { openSideChatRefAnywhere } from '@/lib/sideChatWindowHost'
import { useRunsStore } from '@/stores/runs'
import { useSideChatsStore } from '@/stores/sideChats'

/** The project of the log's run `fromRunId`: a side chat (its own window's log) is not in `runMeta`. */
async function logProject(fromRunId: string | null): Promise<string | null> {
  if (!fromRunId) return null
  const known = useRunsStore().runMeta.get(fromRunId)?.project_id
  if (known) return known
  const [side] = await useSideChatsStore().byIds([fromRunId])
  return side?.project_id ?? null
}

/** The project of session `runId`, loading the project of the log's run once when it is not known yet. */
async function sessionProject(runId: string, fromRunId: string | null): Promise<string | null> {
  const runs = useRunsStore()
  const known = runs.runMeta.get(runId)?.project_id
  if (known) return known
  const project = await logProject(fromRunId)
  if (!project) return null
  await runs.refreshMeta(project)
  return runs.runMeta.get(runId)?.project_id ?? null
}

async function open(ref: SentRunRef, fromRunId: string | null): Promise<void> {
  if (ref.sideChat) {
    const [side] = await useSideChatsStore().byIds([ref.runId])
    if (side) return openSideChatRefAnywhere(side.main_run_id, side.id, side.project_id)
  }
  const projectId = await sessionProject(ref.runId, fromRunId)
  if (projectId) return emit<WindowOpenRun>(WINDOW_OPEN_RUN, { projectId, runId: ref.runId })
  useToast().toast.info(i18n.global.t(ref.sideChat ? 'run.sessionDrop.sideChatGone' : 'run.sessionDrop.sessionGone'), 4000)
}

export function openSentRunRef(ref: SentRunRef, fromRunId: string | null): void {
  open(ref, fromRunId).catch((e) => {
    console.warn('sent prompt: opening a referenced run failed', ref.runId, e)
    useToast().toast.error(i18n.global.t('errors.openSessionFailed'), undefined, undefined, backendErrorText(e, i18n.global.t))
  })
}
