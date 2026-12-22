# Continue after a quota reset

Why the app offers (or performs) a "Continue" only under strict conditions. Modules: `src-tauri/src/runs/limit_detect.rs`, `src-tauri/src/runs/limit_resume.rs`; the setting is `quota_auto_resume` (off by default).

## Why it is built this way
- **The reset time is always something the app saw, never a guess.** `limit_detect` reads the stream as the run goes: for Claude a `rate_limit_event` with status `rejected` (and its `resetsAt`) or a usage-limit error text with a `|<epoch>` suffix; for Codex the sidecar marks the failed turn `limit_blocked` and parses the "Try again at" time. No time means no offer and no arm.
- **The client sends only a run id.** The command cannot be handed a time, so a UI bug or a remote caller cannot make the app send a continue early.
- **One timer loop, fire once.** An arm is a column on the run (`runs.limit_resume_at`). The loop claims it with a conditional UPDATE *before* sending, so two paths cannot both send. The message is fixed English text, `Continue where you left off.`, sent a minute after the reset through the normal send path, so the budget guard and account selection still apply.
- **Any other send wins.** A message from you, a steer, another automatic send, an archive or the chip's Cancel clears the arm.
- **The mode is pinned.** The run's last mode is stored with the arm (`runs.limit_resume_mode`) and used for the resume, because the defaults may be wider than what the user allowed. If the mode is unknown, the continue is skipped with a notification instead of running in a wider one.
- **Offer first, automate second.** The default is a button ("Continue at HH:MM") because an unattended agent run costs quota and can edit files.

## Not covered here
Account choice and balancing: `src-tauri/src/commands/account_balance.rs`.
