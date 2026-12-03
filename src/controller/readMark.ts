// FX-22: tell the Host this phone showed the end of a turn, so the run is read
// there, as when a window shows it. Only from a visible page for the run on
// screen: a page iOS froze runs no code, so a turn nobody saw is never claimed.
// Only to a Host that advertised `read_mark` (an older one refuses the action).
import { hostHas, type CmdPayload, type StreamPayload } from './protocol.ts'

export function readMarkCmd(
  p: StreamPayload,
  activeRunId: string | null,
  visible: boolean,
  hostFeatures: readonly string[] | null,
): CmdPayload | null {
  if (p.kind !== 'done' || !visible || p.run_id !== activeRunId || !hostHas(hostFeatures, 'read_mark')) return null
  return { kind: 'cmd', action: 'mark_run_read', run_id: p.run_id }
}
