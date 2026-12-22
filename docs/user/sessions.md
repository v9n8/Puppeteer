# Sessions

## What it is for
A session is one conversation with an agent in a project. Claude and Codex sessions run side by side, and both support plan approval, mode switch, `/compact` and `/review` (see the project README).

## How to use
1. Open a project and start a session; pick the engine, model, effort and response style in the composer chips.
2. Pick a **Permission mode** chip: Manual, Accept edits, Plan, Auto, Bypass or Don't ask. Which of them an engine takes is decided by that engine; the chip shows what is available.
3. While a turn runs, type the next message and choose:
   - **Queue** (Enter): it waits above the composer and is sent when the turn ends. You can edit it, remove it, or use **Send now**.
   - **Steer**: it is added to the running turn and the agent reads it at its next step, without a new turn.
4. Use **Compact context** in the status bar to compress a long conversation (it sends `/compact`).
5. To change engine mid-way, use the hand-off choices: start a new session with the other engine (fresh conversation), or continue in the same session, where the current engine writes a context summary and the other one carries on.

## Limits
- A queued message is **held**, not sent, when the turn failed, was cancelled, or the budget is exceeded; it stays in the Queue until you send it.
- If the turn ends before a steer reaches it, the steer goes back to the composer or the Queue instead of being lost.
- If a session's engine changes, its queued messages are not sent.
- A message sent from the Queue to a session that was not open stays "not sent yet" until you send it.

## Related settings
- **Settings → Features → Sessions & chat**: Steer, Board, Rewind, hand-off, search, mirrored CLI sessions can each be turned off.
- Defaults for new sessions (engine, model, effort, mode) are in **Settings → New sessions**; a project can override the engine and model.
- Sessions started by the `claude` or `codex` CLI outside the app are mirrored into History (separate switches per engine).

## Claude and Codex, and OS
- Engine and model chips, modes and hand-off work for both engines.
- Claude keeps its process warm for a short time after a turn so the next message starts faster: see [Warm sidecar](../internals/warm-sidecar.md). Codex does not.
- Nothing on this page differs between macOS, Windows and Linux.

Code: `src-tauri/src/runs/` (queue: `queued_turn.rs`, steer: `steer_turns.rs`, hand-off: `handoff.rs`), `src/views/RunView.vue`.
