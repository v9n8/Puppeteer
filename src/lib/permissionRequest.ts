// A pending permission prompt as the backend sends it. Lives in lib/ so stores and
// libs can type it without importing a `.vue` component.
import type { BrokerPromptInfo } from './brokerCommand.ts'
import type { PermissionAgent } from './permissionOrigin.ts'
import type { ProtectedTarget } from './permissionImpact.ts'

export interface PermissionRequest {
  run_id: string
  request_id: string
  tool_name: string
  tool_input: unknown
  session_id?: string | null
  cwd?: string | null
  /** Bridge-rendered prompt sentence (e.g. "Claude wants to edit foo.ts"). */
  title?: string | null
  /** Bridge-rendered subtitle describing the effect. */
  description?: string | null
  /** Short noun phrase for the action (e.g. "Edit file"). */
  display_name?: string | null
  /** A broker prompt (gh / ssh / aws …), or an engine prompt such as an MCP sign-in URL: answered once, never Always. */
  once_only?: boolean
  /** The run's engine ("claude" / "codex"); absent for a broker prompt. */
  engine?: string | null
  /** Model id from the run's latest `system.init`. */
  model?: string | null
  /** Which agent asked; absent when the engine cannot tell (a broker prompt, a Codex question or MCP input). */
  agent?: PermissionAgent | null
  /** RFC 3339 UTC. */
  requested_at?: string | null
  /** A broker prompt's argv and reason codes, for its action title. */
  broker?: BrokerPromptInfo | null
  /** The main session when the run is a side chat: notifications follow the main session. */
  side_of_run_id?: string | null
  /** A command on a server with Production protection: once only, red label. */
  protected_server?: ProtectedTarget | null
}
