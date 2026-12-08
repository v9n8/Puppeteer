// Plan review for Codex (AU-37), the twin of Claude's `ExitPlanMode` prompt.
//
// A Plan-mode turn that ends with a `plan` item raises an `ExitPlanMode`
// permission request, the very shape the app shows Claude's plan review with
// (Approve / Keep planning). It goes out just before the turn's `result`, once
// codex has completed the turn: the broker keeps the session open while it is
// pending (`runs::codex_plan_mode`), so the answer can still reach us.
//   - Approve: one new turn, in Manual (`default`), asks codex to implement
//     the plan; the timeline shows it as an injected row, not a typed message.
//   - Keep planning: nothing here; the broker ends the session as after any turn.
//   - A new message, a steer, an interrupt or an abort withdraws the prompt
//     (`_puppeteer_permission_cancelled`); a late answer to it finds no waiter.
// Nothing answers it but the user: no standing choice, mode or schedule does.

export const IMPLEMENT_TEXT = 'The user approved your plan. Permission mode is now Manual: implement the approved plan.'
const TARGET_MODE = 'default'

/**
 * `waiters`: the sidecar's open permission requests (requestId → waiter); the
 * prompt sits there with `kind: 'plan'`. `startTurn(text, mode, onStarted)`
 * starts the implementing turn; `onStarted` runs once codex took it.
 */
export function createPlanApproval({ ctrl, out, nonce, waiters, startTurn }) {
  let planText = ''
  let raised = 0
  return {
    // An item of this thread finished: keep the turn's latest plan.
    noteItem(item) {
      if (item?.type === 'plan') planText = String(item.text ?? '')
    },
    // The turn's `result` is about to go out. `canAsk`: Plan mode, a session
    // that stays open and can still be answered, and no message waiting.
    beforeResult(result, canAsk) {
      const plan = planText
      planText = ''
      if (!canAsk || result?.subtype !== 'success' || !plan.trim()) return
      const requestId = `codex-${nonce}-plan-${++raised}`
      waiters.set(requestId, { kind: 'plan', toolName: 'ExitPlanMode' })
      ctrl('_puppeteer_permission_request', { requestId, tool_name: 'ExitPlanMode', tool_input: { plan } })
    },
    // The user answered (the waiter is already dropped).
    settle(accept) {
      if (!accept) return
      startTurn(IMPLEMENT_TEXT, TARGET_MODE, () =>
        out({ type: 'user', isSynthetic: true, message: { role: 'user', content: IMPLEMENT_TEXT } }))
    },
    // The user moved on before answering: close the prompt everywhere.
    withdraw(why) {
      for (const [requestId, w] of waiters) {
        if (w.kind !== 'plan') continue
        waiters.delete(requestId)
        ctrl('_puppeteer_permission_cancelled', { requestId, level: 'info', text: `The plan review was withdrawn: ${why}.` })
      }
    },
  }
}
