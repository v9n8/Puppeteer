// A project's own Claude settings (.claude/settings.json, settings.local.json)
// can approve tools, set env or run commands. Before the first run of content
// the user has not approved, the composer asks once (runs::project_trust on the
// backend); an edit to the files asks again. The dialog lists, per file and key,
// what they grant: env names only, commands redacted by the backend. Split out of
// useRunComposer, which calls the preflight right after the budget's.
import { invoke } from '@/lib/tauri'
import { backendErrorText } from '@/lib/backendError'
import { useConfirm } from '@/composables/useConfirm'
import { toConfirmDetails, type KeyDetail } from '@/lib/projectTrustDetails'
import type { RunSessionCore } from './useRunSessionCore'

/** `project_settings_status`; `must_ask` carries what the dialog shows and the hash it approves. */
type SettingsCheck =
  | { state: 'no_question' | 'trusted' | 'unreadable' }
  | { state: 'must_ask'; keys: string[]; files: string[]; hash: string; details: KeyDetail[] }

export function useProjectSettingsTrust(core: RunSessionCore) {
  const { t, toast } = core
  const { choose } = useConfirm()

  /** undefined = start as usual; 'decline' = start without the repo's configuration; null = the user cancelled. */
  async function preflightProjectSettings(projectId: string, engine: string): Promise<'decline' | undefined | null> {
    // The files are Claude Code's; Codex runs are not gated.
    if (engine !== 'claude') return undefined
    let status: SettingsCheck
    try {
      status = await invoke<SettingsCheck>('project_settings_status', { projectId })
    } catch (e) {
      // The start's own gate still refuses unapproved content, with a message.
      console.warn('[projectTrust] reading the project settings failed', projectId, e)
      return undefined
    }
    if (status.state !== 'must_ask') return undefined
    const picked = await choose({
      title: t('projectTrust.title'),
      message: t('projectTrust.message'),
      details: toConfirmDetails(status.details, {
        broad: t('projectTrust.broad'),
        more: (n) => t('projectTrust.more', { n }),
        envNote: t('projectTrust.envNote'),
      }),
      confirmLabel: t('projectTrust.trust'),
      altLabel: t('projectTrust.decline'),
      variant: 'primary',
      focusCancel: true,
    })
    if (picked === 'alt') return 'decline'
    if (picked !== 'confirm') return null
    try {
      await invoke('approve_project_settings', { projectId, contentHash: status.hash })
      return undefined
    } catch (e) {
      toast.error(t('errors.session.projectSettingsApproveFailed'), undefined, undefined, backendErrorText(e, t))
      return null
    }
  }

  return { preflightProjectSettings }
}
