// Windows: passphrase keys reach a run through the user's "OpenSSH Authentication
// Agent" service (AU-30). It ships disabled, so the server editor warns when it does
// not answer. The OS is decided by the backend: off Windows the status is
// `not_applicable` and nothing is shown.

export type SshAgentState = 'not_applicable' | 'available' | 'unavailable'

export interface SshAgentStatus {
  state: SshAgentState
  reason: string | null
}

/** What an administrator runs once to enable and start the service. */
export const ENABLE_AGENT_COMMAND = 'Set-Service ssh-agent -StartupType Automatic; Start-Service ssh-agent'

/** Show the warning for a key server with a passphrase (stored or being typed) when
 *  the agent service does not answer. A failed status lookup (`null`) shows nothing. */
export function showAgentWarning(
  status: SshAgentStatus | null,
  form: { isKey: boolean; hasStoredPassphrase: boolean; typedPassphrase: string },
): boolean {
  if (status?.state !== 'unavailable' || !form.isKey) return false
  return form.hasStoredPassphrase || form.typedPassphrase.length > 0
}

/** Whether the editor should ask for the status (again): for key auth, until the
 *  backend says it does not apply here. The service can be enabled or stopped while
 *  the editor is open, so it is asked again when the window regains focus. */
export function agentStatusWanted(status: SshAgentStatus | null, isKey: boolean): boolean {
  return isKey && status?.state !== 'not_applicable'
}
