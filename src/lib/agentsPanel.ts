// When a session shows the agents panel on the right (UX-109, UX-111) and its
// worker section. Kept pure so the rule is testable.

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
