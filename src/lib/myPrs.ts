// Pure helpers for the PR Inbox "My PRs" tab (MyPrList / MyPrRow): group order,
// label keys, the tab parser and the CI dot. Same rules as prInboxStats.ts: no
// Vue, no i18n calls, unit-tested with `node --test src/lib/__tests__/myPrs.test.mjs`.
import type { MyPrGroup, MyPrItem } from '@/stores/myPrs'
import { ciLabelKey, ciTone, type CiTone } from './prInboxStats.ts'

/** Display order: what needs the user first. */
export const MY_PR_GROUPS: readonly MyPrGroup[] = ['action', 'ready', 'waiting', 'draft']

/** The non-empty groups in display order, each newest update first. A group a
 * newer backend adds is not shown until this list knows it. */
export function groupMyPrs<T extends Pick<MyPrItem, 'group' | 'updated_at'>>(
  items: readonly T[],
): { group: MyPrGroup, items: T[] }[] {
  return MY_PR_GROUPS
    .map(group => ({
      group,
      items: items
        .filter(i => i.group === group)
        // RFC 3339 UTC strings compare as text.
        .sort((a, b) => (a.updated_at < b.updated_at ? 1 : a.updated_at > b.updated_at ? -1 : 0)),
    }))
    .filter(g => g.items.length > 0)
}

// Maps, not object literals: a value such as `toString` must not hit the prototype.
const GROUP_LABEL_KEYS = new Map<string, string>([
  ['action', 'prInbox.mine.group.action'],
  ['ready', 'prInbox.mine.group.ready'],
  ['waiting', 'prInbox.mine.group.waiting'],
  ['draft', 'prInbox.mine.group.draft'],
])

/** i18n key of a group header; null for a group this build does not know. */
export function groupLabelKey(group: string | null | undefined): string | null {
  return (group && GROUP_LABEL_KEYS.get(group)) || null
}

type ReviewTone = 'success' | 'error' | 'neutral'

const REVIEW_STATES = new Map<string, { label: string, tone: ReviewTone }>([
  ['approved', { label: 'prInbox.mine.review.approved', tone: 'success' }],
  ['approved_stale', { label: 'prInbox.mine.review.approvedStale', tone: 'neutral' }],
  ['changes_requested', { label: 'prInbox.mine.review.changesRequested', tone: 'error' }],
  ['commented', { label: 'prInbox.mine.review.commented', tone: 'neutral' }],
  ['pending', { label: 'prInbox.mine.review.pending', tone: 'neutral' }],
])

/** i18n key of a reviewer's state; null for an unknown state. */
export function reviewStateLabelKey(state: string | null | undefined): string | null {
  return (state && REVIEW_STATES.get(state)?.label) || null
}

/** `Badge` tone of a reviewer's state; null for an unknown state. */
export function reviewStateTone(state: string | null | undefined): ReviewTone | null {
  return (state && REVIEW_STATES.get(state)?.tone) || null
}

/** "{n} open threads" shows only when there is one. */
export function openThreadsShown(n: number | null | undefined): boolean {
  return typeof n === 'number' && n > 0
}

/** The PR Inbox tabs. */
export type InboxTab = 'all' | 'review' | 'mine'

/** A notification's click payload: anything but exactly `'mine'` (missing,
 * corrupt, an older backend's empty payload) is the review list. A click never
 * opens "All": the backend's tab names only the two lists. */
export function inboxTabOf(raw: unknown): Exclude<InboxTab, 'all'> {
  return raw === 'mine' ? 'mine' : 'review'
}

/** The stored tab: nothing stored yet → "All" (the default); otherwise read
 * like a click payload, so a corrupt value is the review list. */
export function storedInboxTab(raw: unknown): InboxTab {
  if (raw === null || raw === 'all') return 'all'
  return inboxTabOf(raw)
}

/** localStorage key of the tab, shared by the windows: a notification click in
 * the main window picks the tab the PR Inbox window shows. */
export const INBOX_TAB_KEY = 'puppeteer.prInbox.tab'

type TabStorage = Pick<Storage, 'getItem' | 'setItem'>

/** The remembered tab; storage unavailable → "All", the default. Takes a
 * getter: a webview that refuses storage throws on reading `localStorage` itself. */
export function readInboxTab(storage: () => TabStorage): InboxTab {
  try {
    return storedInboxTab(storage().getItem(INBOX_TAB_KEY))
  } catch {
    return 'all'
  }
}

export function writeInboxTab(storage: () => TabStorage, tab: InboxTab): void {
  try {
    storage().setItem(INBOX_TAB_KEY, tab)
  } catch {
    /* storage unavailable — keep the in-memory choice */
  }
}

/** A round finished before the one shown (event vs cache read arriving late):
 * ignore it. RFC 3339 UTC strings compare as text. */
export function isOlderRound(shownAt: string | null, fetchedAt: string): boolean {
  return shownAt !== null && fetchedAt < shownAt
}

/** The CI dot of a row: the review list's tone and tooltip key, or null (no dot). */
export function myPrCiDot(state: string | null | undefined): { tone: CiTone, labelKey: string } | null {
  const tone = ciTone(state)
  const labelKey = ciLabelKey(state)
  return tone && labelKey ? { tone, labelKey } : null
}
