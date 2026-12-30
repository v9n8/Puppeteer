// The session composer's side chats (SE-40, lib/sideChatRefs): the ones a chip
// (SE-46) or a `@session:` token may name, read from the panel's live tabs and
// from the backend (`side_chat_refs`: closed ones too, and with the panel never opened).
// Also the "Attach summary" fallback when the agent cannot read a referenced
// side chat: its finished turns as one quote card, as "Add to session" made.
import { computed, ref, watch, type ComputedRef } from 'vue'
import { attachFileLabels } from '@/i18n/attachFileLabels'
import { appendDraftQuote } from '@/lib/quoteAppend'
import { sideChatDigestText, sideChatEntries, sideChatQuote, sideChatVisibleEntries } from '@/lib/sideChat'
import { readLogFrom, SIDE_CHAT_PAGE_LIMIT } from '@/lib/sideChatHistory'
import { createSideChatRefLoader, sideChatRefSources, withSideChats, type SideChatRef } from '@/lib/sideChatRefs'
import { backendErrorText } from '@/lib/backendError'
import type { SessionMention } from '@/lib/sessionMentions'
import { useSideChatsStore } from '@/stores/sideChats'
import type { RunSessionCore } from './useRunSessionCore'

/**
 * The side chats of the session on screen a reference may name; none when not
 * `enabled`. `loaded`: the backend's list for that session is in.
 */
export function useSideChatRefs(
  core: RunSessionCore, enabled: boolean,
): { sources: ComputedRef<SideChatRef[]>; loaded: ComputedRef<boolean> } {
  const { currentRunId } = core
  const store = useSideChatsStore()
  // A panel in its own window (SE-41): its mirror here still names its side chats.
  const tabsOf = (id: string) => store.byMain.get(id)?.tabs ?? store.away.get(id)?.tabs ?? []
  const listed = ref<{ mainRunId: string; refs: SideChatRef[] } | null>(null)
  // A tab made, closed or kept changes what the backend lists.
  const tabIds = computed(() => {
    const id = currentRunId.value
    return id ? tabsOf(id).map((tab) => tab.side?.id ?? '').join(',') : ''
  })

  // A failed read leaves the live tabs resolving; a closed side chat waits for the next read.
  const loader = createSideChatRefLoader(
    (mainRunId) => store.refs(mainRunId),
    (mainRunId, refs) => { listed.value = { mainRunId, refs } },
    (e) => console.warn('side chat refs: could not list', e),
  )
  if (enabled) {
    watch([currentRunId, tabIds], ([id]) => {
      if (id) void loader.refresh(id)
    }, { immediate: true })
  }

  const sources = computed<SideChatRef[]>(() => {
    const id = currentRunId.value
    if (!enabled || !id) return []
    const refs = listed.value?.mainRunId === id ? listed.value.refs : []
    return sideChatRefSources(tabsOf(id), refs)
  })
  const loaded = computed(() => enabled && !!currentRunId.value && listed.value?.mainRunId === currentRunId.value)
  return { sources, loaded }
}

/**
 * `sessions` with the side chats of `mainRunId` when the message has a chip or
 * its `text` may name one, read afresh: a queued send (its composer may not be
 * on screen, its panel never opened), or a composer send the shown list cannot
 * serve (lib/sideChatRefs `sessionBlocksFor`).
 */
export async function sessionsWithSideChats(
  sessions: SessionMention[], mainRunId: string, text: string, sideChats: readonly string[] = [],
): Promise<SessionMention[]> {
  if (!sideChats.length && !text.includes('@session:')) return sessions
  const store = useSideChatsStore()
  let listed: SideChatRef[] = []
  try {
    listed = await store.refs(mainRunId)
  } catch (e) {
    console.warn('side chat refs: could not list for a queued send', e)
  }
  const tabs = store.byMain.get(mainRunId)?.tabs ?? store.away.get(mainRunId)?.tabs ?? []
  return withSideChats(sessions, sideChatRefSources(tabs, listed), mainRunId, attachFileLabels()).list
}

/** "Attach summary" for a referenced side chat the agent cannot read. */
export function useSideChatDigest(core: RunSessionCore): { attach: (m: SessionMention, from: number) => Promise<void> } {
  const { t, toast, runsStore, currentRunId } = core
  // Side chats whose summary is being read: a second click adds no second card.
  const reading = new Set<string>()

  async function attach(m: SessionMention, from: number) {
    // The card goes to the session the click was made in, even if the user moves on during the read.
    const runId = currentRunId.value
    if (!runId || reading.has(m.id)) return
    reading.add(m.id)
    try {
      const records = await readLogFrom((after) => runsStore.getRunLogForward(m.id, after, SIDE_CHAT_PAGE_LIMIT), from)
      const labels = { question: t('run.digest.question'), answer: t('run.digest.answer') }
      const text = sideChatDigestText(sideChatVisibleEntries(sideChatEntries(records)), labels, t('run.sideChat.addToSessionCut'))
      if (!text) {
        toast.info(t('run.sideChat.nothingToSummarize'))
        return
      }
      appendDraftQuote(runId, sideChatQuote(crypto.randomUUID(), text, m.id, null), true)
    } catch (e) {
      toast.error(t('errors.session.quoteFailed'), undefined, undefined, backendErrorText(e, t))
    } finally {
      reading.delete(m.id)
    }
  }
  return { attach }
}
