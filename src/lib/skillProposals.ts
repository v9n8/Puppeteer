// Skill changes an agent asked for in a session nobody watched (commands/skill_proposals.rs,
// sidecar-mcp/lib/skill-proposals.mjs): they wait under Library › Skills until the user
// approves or rejects them. Pure helpers of components/library/SkillProposals.vue.

/** Remote-callable: the pending changes, oldest first. */
export const CMD_SKILL_PROPOSALS_LIST = 'skill_proposals_list'
/** Both local-only (remote/guard.rs). */
export const CMD_SKILL_PROPOSAL_APPROVE = 'skill_proposal_approve'
export const CMD_SKILL_PROPOSAL_REJECT = 'skill_proposal_reject'

export type SkillProposalAction = 'create' | 'update' | 'delete' | 'write_file' | 'delete_file'

export interface SkillProposal {
  id: string
  action: SkillProposalAction
  skill_id: string | null
  /** The skill's name now; null for a create, or when the skill is gone. */
  skill_name: string | null
  /** The tool's arguments as the agent sent them (null = not sent). */
  name: string | null
  description: string | null
  target: string | null
  path: string | null
  content: string | null
  run_id: string | null
  run_title: string | null
  created_at: string
  /** The text the change replaces or removes: SKILL.md, or the file at `path`. */
  current: string | null
}

export interface SkillProposalApproved {
  action: SkillProposalAction
  skill_id: string | null
  /** Projects whose links to the skill could not be refreshed. */
  failures: string[]
}

/** The skill a proposal is about, as the user knows it. */
export function proposalSkill(p: SkillProposal): string {
  return p.skill_name ?? p.name ?? p.skill_id ?? '?'
}

/** The file it touches: SKILL.md unless a reference file is named. */
export function proposalFile(p: SkillProposal): string {
  return p.path ?? 'SKILL.md'
}

/**
 * The two sides of its diff, or null when it changes no file text (an update of the
 * description, target or name only). A delete diffs what goes against nothing.
 */
export function proposalDiff(p: SkillProposal): { before: string; after: string } | null {
  switch (p.action) {
    case 'create':
    case 'write_file':
      return { before: p.current ?? '', after: p.content ?? '' }
    case 'update':
      return p.content == null ? null : { before: p.current ?? '', after: p.content }
    case 'delete':
    case 'delete_file':
      return { before: p.current ?? '', after: '' }
  }
}

/** The metadata it changes besides file text: [field, value] pairs. */
export function proposalFields(p: SkillProposal): [string, string][] {
  const fields: [string, string][] = []
  if (p.action === 'update' && p.name != null && p.name !== p.skill_name) fields.push(['name', p.name])
  if (p.description != null) fields.push(['description', p.description])
  if (p.target != null) fields.push(['target', p.target])
  return fields
}
