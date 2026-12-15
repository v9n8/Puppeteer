// The reply of a Codex turn on its `result` (`result.result`), as Claude's SDK
// sends it: the app reads a worker's `Verification:` line from there for both
// engines (`runs/routing/record.rs`, `TurnEnded`) and retries a FAIL. Only the
// session's own thread counts: a sub-agent's message is not this turn's reply.
// index.mjs only bridges: its item/completed path notes, endTurn takes it.
export function createTurnReply() {
  let text = ''
  return {
    // A finished item (as shown); `ownThread`: it is the session's. Returns
    // the item, so the caller can pass it on.
    note(item, ownThread) {
      const said = ownThread && item?.type === 'agentMessage' ? String(item.text ?? '') : ''
      if (said.trim()) text = said
      return item
    },
    // The turn's `result` is about to go out: it carries the last reply kept
    // since the previous one. A held result (verify round) is not taken, so
    // the reply waits for the round's own.
    into(result) {
      if (text) result.result = text
      text = ''
    },
  }
}
