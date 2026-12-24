// The composer's `#` PR mentions over the cached PR lists (lib/prMentions):
// the popup's rows and empty state, the chips, the reference rows under the
// textarea and the prompt's reference block. Split out of useComposerMention.
// The lists are the PR Inbox's review items and My PRs as the backend last
// fetched them: reading them never asks GitHub.
import { computed, type Ref } from 'vue'
import { usePrInboxStore } from '@/stores/prInbox'
import { useMyPrsStore } from '@/stores/myPrs'
import { PR_INBOX_PATH } from '@/lib/prInboxWindow'
import {
  cachedPrOf, findPrRefs, isForeignAccount, matchPrMentions, mentionPopupView, prReferenceBlocks,
  prToken, usableCachedPrs, type CachedPr,
} from '@/lib/prMentions'
import type { RunSessionCore } from './useRunSessionCore'

/** A row under the textarea for a reference the message makes. */
export interface ComposerRefRow {
  key: string
  label: string
  title: string
  /** Shown as a warning icon's tooltip when set. */
  warning?: string
  /** A button after the row (a blocked session's "Attach summary"). */
  action?: { label: string; run: () => void }
  /** The title opens what the row names (a side chat's tab). */
  open?: { label: string; run: () => void }
}

export function useComposerPrMention(core: RunSessionCore, open: Ref<boolean>, mode: Ref<'at' | 'pr'>) {
  const { t, router, project, features } = core
  const prInbox = usePrInboxStore()
  const myPrs = useMyPrsStore()
  // Both only read the backend's cached round (a session pop-out has no sidebar
  // that starts the inbox); each runs once per window.
  void prInbox.startSync()
  void myPrs.startSync()

  const featureOn = computed(() => features.isOn('code_hosting.pr_inbox'))
  const cachedPrs = computed<CachedPr[]>(() => usableCachedPrs(featureOn.value, prInbox.items, myPrs.items))

  function prItems(query: string): CachedPr[] {
    return matchPrMentions(cachedPrs.value, query)
  }

  function isPrRef(token: string): boolean {
    return cachedPrOf(token, cachedPrs.value) !== null
  }

  function isForeignPr(pr: CachedPr): boolean {
    return isForeignAccount(pr.account_id, project.value)
  }

  function refRows(text: string): ComposerRefRow[] {
    return findPrRefs(text, cachedPrs.value).map((pr) => ({
      key: `pr:${prToken(pr).toLowerCase()}`,
      label: prToken(pr),
      title: pr.title,
      warning: isForeignPr(pr)
        ? t('run.prMention.foreignAccount', { account: pr.account_label })
        : undefined,
    }))
  }

  function referenceBlocks(text: string): string[] {
    return prReferenceBlocks(text, cachedPrs.value, project.value)
  }

  /** What the popup shows for `rowCount` rows. */
  function popupView(rowCount: number) {
    return mentionPopupView(open.value, mode.value, rowCount, featureOn.value, cachedPrs.value.length)
  }

  function openPrInbox() {
    open.value = false
    void router.push(PR_INBOX_PATH)
  }

  return { prItems, isPrRef, isForeignPr, refRows, referenceBlocks, popupView, openPrInbox }
}
