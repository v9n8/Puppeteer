# Conductor and workers

## What it is for
A **Conductor** session splits a goal into **worker** sessions that run in parallel. The conductor is an ordinary Claude session that drives workers through `session_*` tools served by a small MCP server inside the app (loopback only, one random token per conductor, and a conductor can only touch workers it spawned).

## Video

One goal split into two workers, each in its own worktree; view a worker's diff and merge it (Vietnamese captions):

https://github.com/user-attachments/assets/e6c63ec3-8bdd-44cd-9e91-9baa11cb67a9

## How to use
1. Start a Conductor session in a project and describe the goal.
2. The conductor spawns workers (each gets a role label), sends them follow-ups and can cancel them. The header shows `n/max workers`; click it to change the maximum (1–100, applies to the next spawn).
3. Watch the **Workers** list and the **Timeline** of control events (spawn, follow-up, cancel). A worker that needs permission is marked **Needs permission**.
4. When a worker ends a turn, a result card shows its status, edited files, tokens and time, with **Open worker** and **View changed files**.
5. If the worker has its own git worktree, **View diff** then **Merge** merges its branch into the project's current branch. Uncommitted work is committed on the worker branch first; a conflict aborts the merge and leaves the project as it was.

## Limits
- A worker cannot be forked and cannot be merged while its turn is running.
- A worker without a worktree worked directly in the project directory, so there is nothing to merge.
- A worker's permission mode is capped by the conductor's own mode (it gets the nearest stricter mode if the requested one is wider).
- The merge patch preview is cut at 1 MiB; the file list is complete.

## Related settings
**Settings → Features → Agent orchestration**: Conductor, and "Own git worktree for each Conductor worker" (off: workers share the project directory).

## Claude and Codex, and OS
A worker can use either engine (`engine` argument of the spawn, else the project's or global default engine). It runs on the conductor's account of that engine. Worktrees and merge use git on all three OS.

Code: `src-tauri/src/conductor/` (`tools.rs`, `worktree.rs`, `defaults.rs`), `src/components/conductor/`.
