// An agent's proposal card on the Schedules list (ScheduleProposalCard.vue): its rules, tested
// in __tests__/scheduleProposal.test.mjs. No Vue / i18n / Tauri imports (invoke is passed in),
// so node loads it.

import { formatDateTime } from './dateFormat.ts'
import { CMD_PREVIEW_SCHEDULE, type Schedule, type Timing } from './schedules.ts'
import type { Invoke } from './trashKinds.ts'

/** Where a proposal came from, as the card shows it. */
export type ProposalSource =
  /** The Session still exists: a link to it; `title` null when it has none. */
  | { kind: 'session'; title: string | null; route: string }
  /** It was deleted or is in the Trash: plain text, no link. */
  | { kind: 'gone' }

/** The proposing Session, or null when none is known (an old proposal, one made outside a Session). */
export function proposalSource(s: Pick<Schedule, 'project_id' | 'proposed_by_run_id' | 'proposed_by_run_title'>): ProposalSource | null {
  const runId = s.proposed_by_run_id
  if (!runId) return null
  // The backend reads '' for an untitled Session and null for one that is gone.
  if (s.proposed_by_run_title === null) return { kind: 'gone' }
  return { kind: 'session', title: s.proposed_by_run_title.trim() || null, route: `/projects/${s.project_id}/run/${runId}` }
}

export interface ProposalMeta {
  /** i18n keys of its permission mode's label and of that mode's risk, shown "<mode> (<risk>)". */
  modeKey: string
  riskKey: string
  /** When it would run first (`dd/MM/yyyy HH:mm`); null while unknown or when nothing is left. */
  firstRun: string | null
}

/** The first slot of `timing` (`preview_schedule`, which writes nothing); [] when nothing is left. */
export function previewFirstRun({ invoke }: { invoke: Invoke }, timing: Timing): Promise<string[]> {
  return invoke<string[]>(CMD_PREVIEW_SCHEDULE, { timing, count: 1 })
}

/** The mode and first run of the card's summary line; `preview` is `preview_schedule`'s answer, null until it came. */
export function proposalMeta(s: Pick<Schedule, 'permission_mode'>, preview: readonly string[] | null): ProposalMeta {
  const first = preview?.[0]
  return {
    modeKey: `schedules.mode.${s.permission_mode}`,
    riskKey: `schedules.permission.risk.${s.permission_mode}`,
    firstRun: first ? formatDateTime(first) : null,
  }
}

/**
 * "Discard proposal": when the drawer shows this proposal it is left first (its unsaved-changes
 * ask runs there), then the proposal goes to the Trash. False when the user kept the drawer.
 */
export async function dismissProposal(
  { openId, leaveDrawer, trash }: { openId: string | null; leaveDrawer: () => Promise<boolean>; trash: () => Promise<void> },
  s: Pick<Schedule, 'id'>,
): Promise<boolean> {
  if (openId === s.id && !(await leaveDrawer())) return false
  await trash()
  return true
}

/** The values of the toast after "Switch this on": its name and next run. */
export function approvedToast(s: Pick<Schedule, 'name' | 'next_run_at'>): { name: string; at: string } {
  return { name: s.name, at: s.next_run_at ? formatDateTime(s.next_run_at) : '—' }
}
