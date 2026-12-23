// `/btw <question>` typed in the composer, on either engine: the question goes
// to the side chat (useSideChat.ask), never to the engine. Only the command's
// text leaves the composer; images, files and quotes stay. Split out of
// useComposerQueue, whose refusedSlash routes the command here.
import type { Ref } from 'vue'
import { sideChatSlash } from '@/lib/slashCommand'
import { sideChatAskBlock } from '@/lib/sideChat'
import type { RunSessionCore } from './useRunSessionCore'

/** True when the question was sent, held, or there was nothing to send; false: not sent (the user was told). */
export type SideChatAsk = (question: string) => Promise<boolean>

export function useSideChatSlash(core: RunSessionCore, followUpInput: Ref<string>) {
  const { t, toast, currentRun, currentRunId, isSessionWindow } = core
  // RunView provides the side chat after it created the session (and this
  // composer), so the side chat binds its ask here instead of being injected.
  let askSideChat: SideChatAsk | null = null
  function bindSideChatAsk(ask: SideChatAsk | null) {
    askSideChat = ask
  }

  /** A typed `/btw`: refused with a toast (the draft stays), or its text cleared and the question handed over. */
  function askFromSlash(text: string): void {
    const btw = sideChatSlash(text)
    if (!btw) return
    const ask = askSideChat
    const block = sideChatAskBlock(currentRun.value, isSessionWindow)
    if (block || !ask) {
      toast.error(t(block ?? 'run.sideChat.errors.popout'))
      return
    }
    const id = currentRunId.value
    // Cleared now, not after the ask: opening the side chat can take a while.
    followUpInput.value = ''
    void ask(btw.question)
      .catch((e) => {
        console.warn('[side chat] /btw failed', e)
        return false
      })
      .then((ok) => {
        // Not sent: back into the composer, unless the user typed or moved on meanwhile.
        if (!ok && btw.question && currentRunId.value === id && !followUpInput.value.trim()) followUpInput.value = text
      })
  }

  return { bindSideChatAsk, askFromSlash }
}
