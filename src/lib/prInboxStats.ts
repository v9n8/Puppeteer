// Pure display helpers for a PR's GitHub facts (size, CI, review decision) and
// the "reviewed with another own account" split, for PrInboxCard / PrInboxView.
// Sibling of prInboxFilters.ts — same rules: no Vue, no i18n calls,
// unit-tested with `node --test src/lib/__tests__/prInboxStats.test.mjs`.
import type { PrInboxItem } from '@/stores/prInbox'

type StatsFields = Pick<PrInboxItem, 'additions' | 'deletions' | 'changed_files'>

/** `+add −del · count files`, or null while any of the three is unknown (0 is known). */
export function prSize(item: StatsFields): { add: number, del: number, count: number } | null {
  const { additions: add, deletions: del, changed_files: count } = item
  if (add == null || del == null || count == null) return null
  return { add, del, count }
}

export type CiTone = 'success' | 'danger' | 'pending'

// Maps, not object literals: a state such as `toString` must not hit the prototype.
const CI_TONES = new Map<string, CiTone>([
  ['SUCCESS', 'success'],
  ['FAILURE', 'danger'],
  ['ERROR', 'danger'],
  ['PENDING', 'pending'],
  ['EXPECTED', 'pending'],
])

/** Colour of the CI dot; null (no dot) for no checks or a state GitHub adds later. */
export function ciTone(state: string | null | undefined): CiTone | null {
  return (state && CI_TONES.get(state)) || null
}

const CI_LABEL_KEYS: Record<CiTone, string> = {
  success: 'prInbox.ci.success',
  danger: 'prInbox.ci.failure',
  pending: 'prInbox.ci.pending',
}

/** i18n key of the CI dot's tooltip, or null when there is no dot. */
export function ciLabelKey(state: string | null | undefined): string | null {
  const tone = ciTone(state)
  return tone ? CI_LABEL_KEYS[tone] : null
}

type DecisionTone = 'success' | 'error' | 'neutral'

const DECISIONS = new Map<string, { label: string, tone: DecisionTone }>([
  ['APPROVED', { label: 'prInbox.decision.approved', tone: 'success' }],
  ['CHANGES_REQUESTED', { label: 'prInbox.decision.changesRequested', tone: 'error' }],
  ['REVIEW_REQUIRED', { label: 'prInbox.decision.reviewRequired', tone: 'neutral' }],
])

/** i18n key of the review-decision badge; null for none or an unknown value. */
export function decisionLabelKey(decision: string | null | undefined): string | null {
  return (decision && DECISIONS.get(decision)?.label) || null
}

/** `Badge` tone of the review-decision badge; null when there is no badge. */
export function decisionTone(decision: string | null | undefined): DecisionTone | null {
  return (decision && DECISIONS.get(decision)?.tone) || null
}

/** Another of the user's accounts already reviewed it: hidden by default, never in the badge. */
export function isReviewedElsewhere(item: Pick<PrInboxItem, 'reviewed_elsewhere_by'>): boolean {
  return !!item.reviewed_elsewhere_by
}

/** The PRs to list, and how many reviewed-elsewhere ones were held back (0 when shown).
 * One with new commits since its review stays listed: "New commits" must be seen. */
export function splitReviewedElsewhere<T extends Pick<PrInboxItem, 'reviewed_elsewhere_by' | 'needs_rereview'>>(
  items: readonly T[],
  show: boolean,
): { visible: T[], hiddenCount: number } {
  if (show) return { visible: [...items], hiddenCount: 0 }
  const visible = items.filter(i => !isReviewedElsewhere(i) || i.needs_rereview)
  return { visible, hiddenCount: items.length - visible.length }
}
