// The first sealed frame of every gate (first pairing and each reconnect).
import { CLIENT_FEATURES, listRunsCmd, requestHistoryCmd, type AuthMode, type CmdPayload } from './protocol.ts'
import type { GateAction } from '@/lib/controllerResync'

/** The Host reads `auth_mode` and `client_features` from the gate frame whatever its
 * action (the only place it reads capabilities), then runs it as a normal command. */
export function gateFrameCmd(action: GateAction, linkRunId: string, authMode: AuthMode): CmdPayload {
  const cmd = action === 'history' ? requestHistoryCmd(linkRunId) : listRunsCmd()
  return { ...cmd, auth_mode: authMode, client_features: CLIENT_FEATURES }
}
