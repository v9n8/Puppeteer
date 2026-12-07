// When a session shows the agents panel on the right (UX-109, UX-111), its
// worker section, and where it goes once it has its own window (UX-119). Kept
// pure so the rule is testable.

export interface WorkerSectionInput {
  /** The `run.conductorPanel` feature gate. */
  gateOn: boolean
  /** Workers of the session the panel is anchored to. */
  workerCount: number
}

export interface AgentsPanelInput extends WorkerSectionInput {
  /** Sub-agents of the run on screen (lib/subagentList). */
  subagentCount: number
}

/** Workers are Conductor's: listed only while its panel feature is on. */
export function workerSectionVisible({ gateOn, workerCount }: WorkerSectionInput): boolean {
  return gateOn && workerCount > 0
}

/**
 * Only a session that has agents spends width on the panel — even its rail.
 * Sub-agents are the CLI's own, so they show whatever the Conductor feature says.
 */
export function agentsPanelVisible(input: AgentsPanelInput): boolean {
  return workerSectionVisible(input) || input.subagentCount > 0
}

export interface AgentsPanelPlaceInput {
  /** `agentsPanelVisible` for the run on screen. */
  visible: boolean
  /** This window is the run's agents window (lib/sessionWindow `openAgentsWindow`). */
  isAgentsWindow: boolean
  /** The run's agents window is open. */
  detached: boolean
}

/**
 * `side`: beside the session; `away`: beside the session too, but only a
 * stand-in that brings the agents window forward (UX-120), so the list is not
 * shown twice; `window`: the whole window, which is the agents window (it stays
 * up with no agent yet, so it never closes under the user); `none`: hidden.
 */
export function agentsPanelPlace({ visible, isAgentsWindow, detached }: AgentsPanelPlaceInput): 'side' | 'away' | 'window' | 'none' {
  if (isAgentsWindow) return 'window'
  if (!visible) return 'none'
  return detached ? 'away' : 'side'
}

/**
 * The run on screen changed while the panel of `pending` waits to open (its
 * agents window came back, UX-121): open it when that run is shown; drop it
 * when another one is. No run on screen yet keeps it waiting.
 */
export function dockedPanelStep(pending: string | null, runId: string | null): { open: boolean; pending: string | null } {
  if (!pending) return { open: false, pending: null }
  if (!runId) return { open: false, pending }
  return { open: runId === pending, pending: null }
}
