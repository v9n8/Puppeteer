// PR Inbox "Re-review": continue the PR's own review session instead of
// starting a new one. Pure orchestration (deps injected), unit-tested with
// `node --test src/lib/__tests__/prInboxRereview.test.mjs`.
//
// Same chain as a follow-up to a finished session (useComposerDelivery /
// useQueueAutoSend): `send_user_message` alone refuses a run that isn't live,
// so the run is resumed first. resume_run / send_user_message branch on the
// run's engine and account, so a Codex review stays on Codex.
//
// The task file's `head_sha` is what flags the PR "New commits": it may only
// move once the prompt is on its way, else a failed re-review reads as done.

/** Setting keys (src-tauri/src/pr_inbox/rereview.rs `REREVIEW_PROMPT_MODE_KEY`, `REREVIEW_PROMPT_KEY`). */
export const REREVIEW_PROMPT_MODE_SETTING = 'pr_inbox.rereview_prompt_mode'
export const REREVIEW_PROMPT_SETTING = 'pr_inbox.rereview_prompt'

export const REREVIEW_PROMPT_MODES = ['default', 'custom'] as const
export type RereviewPromptMode = (typeof REREVIEW_PROMPT_MODES)[number]

/** The stored mode as a choice: anything but `custom` reads as `default`, like the backend. */
export function parseRereviewMode(raw: string | null | undefined): RereviewPromptMode {
  return (raw ?? '').trim() === 'custom' ? 'custom' : 'default'
}

export interface RereviewDeps {
  /** The prompt to send (`get_pr_inbox_rereview_prompt`: the user's or the default). */
  loadPrompt: () => Promise<string>
  resumeRun: (runId: string, permissionMode: string | undefined) => Promise<void>
  /** Re-fetch the run's task file: new diff, comments and `head_sha`. */
  refetchRun: (runId: string) => Promise<unknown>
  sendUserMessage: (runId: string, prompt: string) => Promise<unknown>
  /** Write the reviewed `head_sha` back into the task file (`restore_pr_task_head_sha`). */
  restoreReviewedHead: (runId: string, headSha: string) => Promise<unknown>
  /** The prompt was sent: show the run as reviewing. */
  onStarted: (runId: string) => void
}

/**
 * Re-review in the same session: prompt first (a settings error costs
 * nothing), then resume (every refusal — budget, no session id, a model no
 * longer offered — leaves the task file alone), then re-fetch (so the agent
 * reads the new file) and send. The first failing step rejects and stops the
 * chain; one failing after the re-fetch first puts `reviewedHeadSha` back, so
 * the next inbox round still flags the PR.
 */
export async function rereviewRun(
  runId: string,
  permissionMode: string | undefined,
  reviewedHeadSha: string | null,
  deps: RereviewDeps,
): Promise<void> {
  const prompt = await deps.loadPrompt()
  await deps.resumeRun(runId, permissionMode)
  try {
    await deps.refetchRun(runId)
    await deps.sendUserMessage(runId, prompt)
  } catch (e) {
    if (reviewedHeadSha) {
      await deps.restoreReviewedHead(runId, reviewedHeadSha).catch((err) => {
        console.warn('[prInbox] could not restore the reviewed head of run', runId, err)
      })
    }
    throw e
  }
  deps.onStarted(runId)
}
