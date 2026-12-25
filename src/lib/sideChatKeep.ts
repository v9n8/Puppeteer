// "Open as new session" of a side chat (SE-47): once kept, the session opens at
// once and a toast's Back returns to the session it came from. The main window
// always does it: the side chat window may close as its last tab goes
// (useSideChatWindow), so it hands this over with its `kept` event
// (lib/sideChatWindowHost), and the main window is the one that comes forward.
import { emit } from '@tauri-apps/api/event'
import { useToast } from '@/composables/useToast'
import { i18n } from '@/i18n'
import { WINDOW_OPEN_RUN, type WindowOpenRun } from '@/lib/sessionLinks'

export interface KeptRun {
  projectId: string
  runId: string
}

/** Show session `runId` where it lives (useMainWindowEvents `openRunFromTray`); false: the request was not sent. */
function openRun({ projectId, runId }: KeptRun): Promise<boolean> {
  return emit<WindowOpenRun>(WINDOW_OPEN_RUN, { projectId, runId }).then(() => true, (e) => {
    console.warn('side chat: opening a session failed', runId, e)
    return false
  })
}

/** Open the kept session `kept`; its toast's Back opens `from`. Not sent: the toast says it is in History. */
export async function openKeptSession(kept: KeptRun, from: KeptRun): Promise<void> {
  const { toast } = useToast()
  const t = i18n.global.t
  if (!(await openRun(kept))) return void toast.success(t('run.sideChat.kept'))
  toast.success(t('run.sideChat.keptOpened'), 6000, { label: t('common.back'), run: () => void openRun(from) })
}
