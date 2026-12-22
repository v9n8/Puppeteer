# Accounts and quota

## What it is for
Use several Claude (Pro / Max) and Codex (ChatGPT) subscriptions, spread usage across them, and carry on a session after its plan quota resets.

## How to use
**Accounts**
1. **Settings → Engines & accounts → Add account**: Claude creates a profile and opens the browser to sign in; Codex creates its own `CODEX_HOME` and runs `codex login`. The first account is the default.
2. Link an account to a project to pin it. Running and resumed sessions keep the account they started with.
3. **Auto-balance** points the default at the least-used ready account (Claude: minimum minutes between swaps and a swap threshold; Codex: one switch). It only changes the default; no session is moved.

**Quota**
1. The usage view follows each engine's plan windows: a rolling 5-hour window and a weekly window. **Settings → Limits** sets a warning percent (a toast; it never blocks) and the budget guardrail.
2. When the plan quota stops a session and the reset time is known, the quota notice offers **Continue at HH:MM**. Click it and the session sends `Continue where you left off.` a minute after the reset.
3. **Continue automatically when the quota resets** (Settings → Limits) does that by itself. It is off by default.
4. A pending continue shows "Will continue at …" with **Cancel**. Sending any message yourself cancels it.

## Limits
- No known reset time means no offer: the app never guesses one.
- The continue is skipped, with a notification, when the usage block threshold is still reached, the session cannot be resumed, or the mode it ran in is not known.
- It resumes in the mode the session last ran in, not the defaults.
- Without plan data (for example API-key sessions) the quota settings do nothing.

## Related settings
Settings → Engines & accounts, Limits, Routing. Your global `~/.claude` and `~/.codex` logins are not touched by adding or removing accounts; Puppeteer never stores the passwords or OAuth tokens.

## Claude and Codex, and OS
Both engines have accounts, auto-balance and quota continue; the reset time comes from different signals per engine, see [Continue after a quota reset](../internals/quota-resume.md). Sign-in opens the default browser on all three OS.

Code: `src-tauri/src/commands/claude_accounts.rs`, `codex_accounts.rs`, `account_balance.rs`, `src-tauri/src/runs/limit_resume.rs`.
