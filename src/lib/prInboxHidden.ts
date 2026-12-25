// PRs the user hid from the review list ("Hide this PR"): pure helpers for the
// stored key list, for stores/prInbox and PrInboxView. Sibling of
// prInboxFilters.ts — same rules: no Vue, no i18n calls,
// unit-tested with `node --test src/lib/__tests__/prInboxHidden.test.mjs`.
import type { PrInboxItem, PrInboxResult } from '@/stores/prInbox'

type PrRef = Pick<PrInboxItem, 'owner' | 'repo' | 'number'>

/** Stored key of a hidden PR: the same `owner/repo#number` shape as the store's `prKey`. */
export function hiddenPrKey(item: PrRef): string {
  return `${item.owner}/${item.repo}#${item.number}`
}

/** Validate the stored list: non-empty strings, each once; anything else → []. */
export function sanitizeHiddenPrKeys(raw: unknown): string[] {
  if (!Array.isArray(raw)) return []
  return [...new Set(raw.filter((k): k is string => typeof k === 'string' && k !== ''))]
}

/** The round's PRs minus the hidden ones, order kept. */
export function withoutHiddenPrs<T extends PrRef>(items: readonly T[], hidden: readonly string[]): T[] {
  if (hidden.length === 0) return [...items]
  const keys = new Set(hidden)
  return items.filter(i => !keys.has(hiddenPrKey(i)))
}

/** Hidden PRs present in the round, once each (a reviewer-account round can
 * list one PR per account) — what the restore list can name. */
export function hiddenPrsIn<T extends PrRef>(items: readonly T[], hidden: readonly string[]): T[] {
  const keys = new Set(hidden)
  const seen = new Set<string>()
  return items.filter((i) => {
    const key = hiddenPrKey(i)
    if (!keys.has(key) || seen.has(key)) return false
    seen.add(key)
    return true
  })
}

/** Forget the keys of PRs that left the list. Only after a round where every
 * account answered: a failing account's PRs are missing from the round, and
 * pruning then would un-hide them on the next good round. */
export function pruneHiddenPrKeys(
  hidden: readonly string[],
  round: Pick<PrInboxResult, 'items' | 'errors'>,
): readonly string[] {
  if (round.errors.length > 0) return hidden
  const listed = new Set(round.items.map(hiddenPrKey))
  return hidden.filter(k => listed.has(k))
}
