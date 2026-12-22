# Warm sidecar

Why a Claude session keeps its sidecar process alive after a turn, and the rules that make that safe. Modules: `src-tauri/src/runs/warm_idle.rs`, `src-tauri/src/runs/warm_reconfigure.rs`, `sidecar/reconfigure.mjs`.

## Why
Every message used to start a new sidecar and a new `claude` CLI. That start-up is the slowest part of a short follow-up. Keeping the process for a short while (120 seconds, `IDLE`) lets the next message reuse it.

## Decisions worth knowing
- **The run is "done" everywhere while parked.** At the end of a qualifying turn the app writes the final row and announces `run:done` exactly as an exit would, then moves the process handles into a table (*parked*). Every "is it live?" check keeps reading the run as finished, so nothing else in the app needed to learn about warm processes. The next resume takes the handles back (*lease*).
- **Reuse only when the spawn would be the same.** A parked process carries a key (account, model, effort, permission mode, working directory, MCP map, a list of spawn env values). The next resume compares keys: same means reuse, a difference in model, effort or mode means switch in place, anything else means close and spawn anew. A new process always wins over a process that would run a turn with stale settings.
- **Switching in place never runs a turn on old settings.** The sidecar applies the change with the SDK's setters and answers `_puppeteer_reconfigured`. A refusal, an error or no answer within 5 s closes the process and spawns a new one. Clearing a model or effort back to the default, and crossing `bypassPermissions` (its permission callback is wired at spawn), cannot be done in place.
- **Only turns that ended well park.** Claude engine only, a user turn with a `success` result, not a Stop, in a session somebody watches. Anything else closes as before.
- **A parked process closes at once** on an account switch, archive, trash, rewind, fork, app quit, or engine traffic while parked. Its drain then ends quietly because the park already said everything.
- **Kill switch:** `PUPPETEER_CLAUDE_KEEP_WARM=0` in the environment, or the setting `claude_keep_warm` set to `0`. There is no UI toggle.

## Not covered here
Codex sessions are not parked. Rules for the queue and steer on a warm process are in `src-tauri/src/runs/queued_turn.rs` and `steer_turns.rs`.
