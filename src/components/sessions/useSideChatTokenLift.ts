// Old drafts (SE-40) and pasted text name a side chat with a `@session:` token;
// the session composer shows side chats as chips (SE-46). Converted once per
// session when its side chat list is in, and on paste, never while typing: a
// token cut out mid-word would yank the text under the caret
// (lib/sideChatRefs `liftSideChatTokens`).
import { nextTick, watch, type ComputedRef, type Ref } from 'vue'
import { liftSideChatTokens } from '@/lib/sideChatRefs'
import type { SessionMention } from '@/lib/sessionMentions'

export function useSideChatTokenLift(deps: {
  composerEl: Ref<HTMLTextAreaElement | null>
  followUpInput: Ref<string>
  /** The sessions and side chats a token resolves against. */
  list: ComputedRef<SessionMention[]>
  /** The backend's side chat list of the session on screen is in. */
  loaded: ComputedRef<boolean>
  currentRunId: Ref<string | null>
  addChip: (id: string) => unknown
}): void {
  const { composerEl, followUpInput, list, loaded, currentRunId } = deps
  // Sessions whose draft was converted already: a token typed later stays text.
  const lifted = new Set<string>()

  /** Take the side chat tokens out of the text as chips; `caret` stays after the same text. */
  function lift(caret: number | null) {
    const text = followUpInput.value
    const out = liftSideChatTokens(text, list.value)
    if (!out.ids.length) return
    followUpInput.value = out.text
    for (const id of out.ids) deps.addChip(id)
    if (caret == null) return
    const pos = liftSideChatTokens(text.slice(0, caret), list.value).text.length
    void nextTick(() => composerEl.value?.setSelectionRange(pos, pos))
  }

  watch([currentRunId, loaded], ([id, ok]) => {
    if (!id || !ok || lifted.has(id)) return
    lifted.add(id)
    lift(null)
  }, { immediate: true })

  function onInput(e: Event) {
    if ((e as InputEvent).inputType !== 'insertFromPaste' || !loaded.value) return
    lift(composerEl.value?.selectionStart ?? null)
  }
  watch(composerEl, (el, _old, onCleanup) => {
    el?.addEventListener('input', onInput)
    onCleanup(() => el?.removeEventListener('input', onInput))
  }, { immediate: true })
}
