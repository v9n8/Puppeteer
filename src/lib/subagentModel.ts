// What a sub-agent runs on (UX-140), for its Agent card and the agents panel.
// The model is the one its own messages name (lib/streamEvents `agentModel`),
// else the one its Agent call asked for. The effort is only what the call
// asked for: the CLI reports none, so a call that named none shows none.
// Free of Vue / `@/` imports so it can be unit-tested with `node --test`.
import { shortModelId } from './runDisplay.ts'

interface AgentCallLike {
  input?: unknown
  agentModel?: string
}

export interface SubagentTier {
  model?: string
  effort?: string
}

const str = (v: unknown) => (typeof v === 'string' && v ? v : undefined)

export function subagentTier(e: AgentCallLike): SubagentTier {
  const input = (e.input && typeof e.input === 'object' ? e.input : {}) as Record<string, unknown>
  const model = e.agentModel ?? str(input.model)
  const effort = str(input.effort)
  return { ...(model ? { model } : {}), ...(effort ? { effort } : {}) }
}

/** `sonnet-5-5 · medium`; '' when neither is known. */
export function tierLabel(t: SubagentTier): string {
  return [t.model && shortModelId(t.model), t.effort].filter(Boolean).join(' · ')
}

/** The label of an Agent card's call. */
export const agentTierLabel = (e: AgentCallLike) => tierLabel(subagentTier(e))
