// What a side chat reference does (SE-40): "Add to session" puts it in the main
// session's composer, a click on its row shows the side chat. Same window only,
// as `appendDraftQuote`: the side chat panel sits beside its main composer.
import { useChatDraftsStore } from '@/stores/chatDrafts'
import { useSideChatsStore } from '@/stores/sideChats'
import { appendRefToken, draftNamesRun } from '@/lib/sideChatRefs'

/** A session composer on screen: takes the side chat references for the run it shows. */
export interface SideChatRefComposer {
  runId: () => string | null
  add: (sideRunId: string) => 'added' | 'already'
}

const composers = new Set<SideChatRefComposer>()

/** Route references for the composer's run into it while it lives. Returns the unregister. */
export function registerSideChatRefComposer(composer: SideChatRefComposer): () => void {
  composers.add(composer)
  return () => {
    composers.delete(composer)
  }
}

/**
 * Reference side chat `sideRunId` in `mainRunId`'s composer when this window
 * shows it, else in its stored draft (a token with the full id). Nothing is
 * added when the draft names it already.
 */
export function appendSideChatRef(mainRunId: string, sideRunId: string): 'added' | 'already' {
  const composer = [...composers].find((c) => c.runId() === mainRunId)
  if (composer) return composer.add(sideRunId)
  const drafts = useChatDraftsStore()
  const d = drafts.get(mainRunId)
  if (draftNamesRun(d.text, sideRunId)) return 'already'
  drafts.set(mainRunId, { ...d, text: appendRefToken(d.text, `@session:${sideRunId}`) })
  return 'added'
}

/** Show side chat `sideRunId` in its main session's panel, its tab selected (the store parks it until tabs load). */
export function openSideChatRef(mainRunId: string, sideRunId: string): void {
  useSideChatsStore().reveal(mainRunId, sideRunId)
}
