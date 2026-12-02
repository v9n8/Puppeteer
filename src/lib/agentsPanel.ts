// When a session shows the agents panel on the right (UX-109). Kept pure so the
// rule is testable and the sub-agent section can widen it without touching the
// caller.

export interface AgentsPanelInput {
  /** The `run.conductorPanel` feature gate. */
  gateOn: boolean
  /** Workers of the session the panel is anchored to. */
  workerCount: number
}

/** Only a session that has agents spends width on the panel — even its rail. */
export function agentsPanelVisible({ gateOn, workerCount }: AgentsPanelInput): boolean {
  return gateOn && workerCount > 0
}
