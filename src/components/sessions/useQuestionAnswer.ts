// The answer to a Codex async question card (AsyncQuestionCard.vue). Codex
// takes it as an ordinary user message: into the running turn as a steer, like
// a queued chip's Send now (useComposerQueue `sendQueuedNow`), else a new
// message that resumes a finished session. Split out of useRunComposer, which
// hands in its state and send.
import type { ComputedRef, Ref } from 'vue'
import { answerRoute } from '@/lib/asyncQuestion'
import type { RunSessionCore } from './useRunSessionCore'
import type { ComposerQueueDeps } from './useComposerQueue'

export interface QuestionAnswerDeps {
  turnBusy: ComputedRef<boolean>
  sendingFollowUp: Ref<boolean>
  sendMessage: ComposerQueueDeps['sendMessage']
}

export function useQuestionAnswer(core: RunSessionCore, deps: QuestionAnswerDeps) {
  const { features, currentRunId } = core
  const { turnBusy, sendingFollowUp, sendMessage } = deps

  /** Sends `text` to the run on screen; true once it went out. */
  async function answerQuestion(runId: string, text: string): Promise<boolean> {
    if (runId !== currentRunId.value || sendingFollowUp.value) return false
    const steer = answerRoute(turnBusy.value, features.isOn('sessions.steer')) === 'steer'
    const result = await sendMessage(runId, () => ({ text, images: [], filePaths: [], quotes: [] }), steer)
    return result === 'sent'
  }

  return { answerQuestion }
}
