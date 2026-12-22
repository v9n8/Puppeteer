<p align="center">
  <img src="public/logo.png" alt="Puppeteer logo" width="96" height="96">
</p>

<h1 align="center">Puppeteer</h1>

<p align="center"><strong>Your AI dev team, on your own machine.</strong></p>

<p align="center">
  <a href="https://github.com/v9n8/Puppeteer/releases/latest">Download</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="#build-from-source">Build from source</a>
</p>

Puppeteer is a desktop app for running AI coding agents on your own computer. It drives the `claude` and `codex` CLIs you are already signed in to, so you need no AI API keys and there is no Puppeteer cloud. Run many sessions side by side, let one session split a goal into parallel workers, and keep every prompt, permission and account under your control.

<!-- TODO: add 2-3 screenshots (a running Session with Conductor workers, the Board, Notes) under docs/screenshots/ -->

## Why Puppeteer

- **No API keys, no cloud.** Puppeteer uses your Claude subscription (and ChatGPT for Codex) through the official CLIs. Your code, history and settings stay on your machine.
- **Many agents at once, nothing missed.** Every run that needs your approval gets its own permission window, even in the background, so you can work across many sessions without losing a prompt.
- **Agents never see your tokens.** You link GitHub, GitLab, AWS, Azure, Google and Claude accounts per project. The app adds the right token to each CLI call, git push or MCP request itself, so the agent never sees it.
- **Claude and Codex in one workflow.** Same history, same permission prompts, and you can hand a session to the other engine mid-conversation.

## Install

Download the file for your system from the [latest release](https://github.com/v9n8/Puppeteer/releases/latest):

| System | File | First run |
|---|---|---|
| macOS (Apple Silicon) | `_aarch64.dmg` | Move the app to Applications, then run `xattr -dr com.apple.quarantine /Applications/Puppeteer.app` once |
| macOS (Intel) | `_x64.dmg` | Same as Apple Silicon |
| Windows (x64) | `-setup.exe` or `.msi` | SmartScreen warns on first run: choose **More info → Run anyway** |
| Linux (x64) | `.AppImage` or `.deb` | `chmod +x` the AppImage, or install the `.deb` with `sudo apt install ./<file>.deb` |

The builds are not code-signed yet, which is why macOS and Windows warn on first run. macOS is the main platform; Windows and Linux work but are tested less.

Before the first run, have on the same machine:

- **Node.js 22 or newer**;
- the **`claude` CLI**, signed in with your Claude subscription;
- the **`codex` CLI**, signed in with ChatGPT (optional, only for Codex sessions).

Puppeteer checks for a new version each time it opens and installs it when you agree. What changed in each version is in the [changelog](CHANGELOG.md).

## Features

Any group you don't use can be turned off in **Settings → Features**.

**Sessions**
- Run Claude and Codex sessions side by side, with plan approval, mode switch, `/compact` and `/review` on both engines.
- **Queue** your next message while a turn runs, or **Steer** the running turn.
- **Rewind** file changes to any earlier turn.
- Sessions you start with the `claude` or `codex` CLI outside the app show up in History too. Search across all sessions.
- A **Board** shows sessions in columns by flag (Backlog, To Do, In Progress, In Review, Done, plus your own). Drag a card to change its flag.

**Multi-agent**
- **Conductor:** one session splits a goal into worker sessions that run in parallel, each in its own git worktree if you want.
- Start and watch dev servers for a project from the app or from an agent.

**Agent library**
- Skills, Rules, agents, slash commands and MCP servers, applied per project.
- A built-in Puppeteer MCP server and a code index that agents can use.

**GitHub and GitLab**
- Start a session from an issue or a PR, and review PRs from an inbox.

**Notes and planning**
- Notes that can be tasks: status, priority and deadline, with a system notification before the deadline.
- An encrypted vault for secret notes.
- Calendar and scheduled prompts.

**Text tools**
- Select text in a session to **Quote** it into the chat (with a note per quote), **Translate** it, copy it as Markdown or save it as a Note.

**Windows**
- Files open as tabs of their session and can pop out into a window pinned on top. The agents panel can open in its own window too.
- **Open windows** (`⌘⇧E` / `Ctrl+Shift+E` by default) lists every window and moves them back into the main window.

**Accounts and infrastructure**
- Several Claude, Codex, GitHub, GitLab, AWS, Azure and Google accounts, linked per project. Codex sessions can balance across your Codex accounts.
- VPS / SSH servers that agents can run commands on.
- Slack threads and Google (Gmail, Drive, Calendar).

**Usage**
- Token and cost stats, a context meter, a budget guardrail, and a storage view to clean up old data.

## How it works

```mermaid
graph LR
    FE["Frontend<br/>Vue 3 + Vite"] -- "Tauri IPC" --> BE["Backend<br/>Rust (Tauri 2)"]
    BE -- "sqlx" --> DB[("SQLite")]
    BE -- "spawn" --> SC["Node sidecars"]
    SC -- "stdio" --> CLI["claude / codex CLI"]
```

What stays on your machine and where:

| What | Where |
|---|---|
| App data (database, runs, project files) | `~/.puppeteer` |
| Account tokens and passwords | The OS credential store: Keychain (macOS), Credential Manager (Windows), Secret Service (Linux) |
| Secret notes | Encrypted with your vault password and kept in the OS credential store, never in the database, so no agent or MCP tool can read them |

Puppeteer itself sends nothing to a server of its own. Your prompts go to Anthropic or OpenAI only through the `claude` and `codex` CLIs, as they would if you used those CLIs directly.

## Build from source

Requirements:

- Rust (stable)
- Node.js 22 or newer
- pnpm 9.15.9 (pinned in `package.json`; enable it with `corepack enable`)
- On macOS, the Xcode Command Line Tools
- The `claude` CLI signed in (and the `codex` CLI for Codex sessions)

```bash
pnpm install                  # frontend + Tauri CLI
npm --prefix sidecar install  # Claude sidecar (npm only, pnpm is blocked)
pnpm dev                      # Vite on localhost:1420 + the Tauri app window
```

The first `pnpm dev` compiles every Rust crate and takes a few minutes. The database is created and migrated on start; there is no `.env` to set up. A dev build keeps its data in `~/.puppeteer-dev`, apart from an installed app.

More detail (resetting the database, common errors) is in the [run guide](docs/run-guide.md), written in Vietnamese.

All documentation is indexed in [docs/README.md](docs/README.md): a user guide per feature and notes on why some parts are built the way they are.

<details>
<summary>Project structure</summary>

```text
.
├── .github/          CI and release workflows
├── docs/             Run guide, design-system preview
├── landing/          Landing page (not hosted yet)
├── public/           Static assets for the frontend
├── relay/            Optional WebSocket relay for Remote Control (standalone Rust crate)
├── remote-e2e/       End-to-end crypto contract for Remote Control (standalone Rust crate)
├── scripts/          Build and i18n helper scripts
├── sidecar/          Claude sidecar (Claude Agent SDK)
├── sidecar-codex/    Codex sidecar, drives codex app-server
├── sidecar-mcp/      Built-in MCP servers (Puppeteer, Google) injected into runs
├── sidecar-proxy/    gh / git / aws / az shims that add the project's account to each call
├── src/              Frontend: Vue 3, Vite, Pinia, vue-i18n (English / Vietnamese)
├── src-tauri/        Backend: Rust, Tauri 2
│   └── migrations/   SQLite migrations, applied on start
├── index.html        Main app window
├── controller.html   Remote Control web client
└── package.json      Frontend scripts and dependencies
```

</details>

## Contact

- Email: huanvu201203@gmail.com
