# Quitting while runs are live

How the app stops running sessions when you quit, and why Windows differs. Modules: `src-tauri/src/procs/quit.rs` (`procs::quit::stop_runs`), `src-tauri/src/procs/win_ps/mod.rs` (`procs::win_ps::terminate_blocking`).

## Why
A `claude` or `codex` CLI left running after the app exits keeps spending tokens with nobody listening, so quit stops every run. The CLI also writes its transcript as it goes, so the order of the signals matters.

## What happens per OS
- **macOS and Linux: stop softly, then force.** `stop_runs` sends SIGTERM to each run's process group, waits up to `QUIT_GRACE` (1.5 s) for the processes to exit, and only then sends SIGKILL to what is left. The CLI gets that time to finish its transcript.
- **Windows: no grace.** There is no SIGTERM. `terminate_blocking` ends the run's job object and terminates its processes at once, then waits (at most `QUIT_GRACE`) only for them to be gone. The wait does not give the CLI time to finish anything.

Both paths run from the same quit cleanup, after the run entries are taken out of the registry, so a stopped run ends as *stopped*, not as *failed*.

## Risk
On Windows the last JSONL line of a transcript can be cut short, because the CLI is ended in the middle of a write. This is a possible effect, not one we have reproduced; the signal order itself is read from the code.

## What to do
On Windows, stop a run (or let it finish) before you quit.

## Not covered here
A softer Windows stop (close the sidecar's stdin, wait briefly, then terminate) is not built. It waits for evidence that transcripts really break, and for a Windows machine to test on. The startup sweep of runs left by an earlier session is in `procs::startup_sweep`.
