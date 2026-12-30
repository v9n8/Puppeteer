# Rewind and Fork

## What it is for
- **Rewind** takes a stopped session's *conversation* back to just before one of your messages.
- **Fork** starts a new session that begins with another session's conversation (all of it, or up to the end of one answer) and leaves the original untouched.

Neither one changes your files. Rewind never creates, writes or deletes a workspace file. A fork works on the project files as they are now.

## Video

Fork and Rewind (Vietnamese captions):

https://github.com/user-attachments/assets/e9d506bf-b60b-4544-af06-f03c52cd05b0

## How to use
**Rewind**
1. Stop the session if it is running.
2. On one of your messages choose **Rewind to here**. The dialog reads the session log and tells you whether it can go back.
3. Confirm with **Rewind**. The messages after that one are removed and the agent will not remember them.

**Fork**
1. Stop the session if it is running.
2. Use **Fork session** (whole conversation) or fork from one answer (**Fork from here**), then confirm.
3. The new session copies the engine, model, effort, response style, Claude account and MCP settings. A "Forked from …" link leads back to the source.

## Limits
- Rewind is refused when the engine cannot take the conversation back, when a new agent session was started after that point, or when the message is not in the log. Nothing changes in that case.
- Editing and resending a message uses the same rewind and stops with "Nothing was sent" if rewind is refused.
- Fork works on Claude and Codex sessions only. It is refused for a running session, a session in the Trash, a session that has not run yet, and Conductor workers.
- If the engine's own session is gone, the fork shows the history but the agent starts afresh.

## Related settings
**Settings → Features → Sessions & chat → Rewind** turns Rewind off.

## Claude and Codex, and OS
Both engines support both actions, with different mechanics: see the module docs in `src-tauri/src/runs/rewind.rs` and `src-tauri/src/runs/fork.rs`. No OS difference.
