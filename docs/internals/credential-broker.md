# Credential broker

Why agents never hold your tokens, and how the pieces fit. Modules: `src-tauri/src/runs/broker/` (`mod.rs`, `policy.rs`, `policy/`, `exec/`, `proxy/`, `approver.rs`, `approver/`, `run_secret.rs`, `token.rs`, `cloud_token.rs`, `git_pick.rs`, `audit.rs`, `mcp_creds.rs`, `github_inbox.rs`, `login_notice.rs`, `pipe.rs`).

## Why
An agent that can run shell commands could print or leak a token it was handed. So the secret stays inside the app and the agent gets only the *result* of using it.

## Decisions worth knowing
- **The app runs the tool.** For `gh`, `glab`, `aws`, `az` and `terraform`, a shim in the agent's PATH sends a request to the broker. The app runs the real tool with the credential in the child's environment and relays stdio. No reply carries a secret (`BrokerResponse` has no secret field, by design).
- **Git, MCP headers, the conductor bearer and Google go through a loopback proxy** that injects the credential. The proxy checks, before reading any body byte: the `Host` is `127.0.0.1:<port>` (DNS rebinding), there is no browser `Origin` or `Sec-Fetch-*` header, the run's credential is live, and a route matches.
- **SSH and scp skip the broker.** For a Claude run on a project with mapped servers, the app writes a per-run ssh config (`src-tauri/src/runs/ssh_access.rs`, `prepare_ssh_access`). Passphrase-protected keys are loaded into an ssh-agent: a private per-run agent on macOS/Linux, the user's OpenSSH agent service on Windows. Keys without a passphrase are read from their file through `IdentityFile`; servers set to agent auth use the user's own agent. The `ssh` / `scp` shims (`sidecar-proxy/ssh-shim.mjs`) only add `-F <config>`; the run gets `PUPPETEER_SSH_CONFIG` (and on macOS/Linux `SSH_AUTH_SOCK`, only when the private agent started) (`src-tauri/src/commands/runs/start_wiring.rs`).
- **One app-wide local server.** A Unix socket, or a named pipe on Windows (`pipe.rs`). Requests are NDJSON. Each carries a run id and a per-run secret; absent or wrong, the request is denied.
- **Pure policy.** `policy.rs` has no I/O so it is tested without a runtime. Order: denylist (commands that print or change credentials) → read allowlist → ask list (writes) → default **Ask**. An unknown subcommand is never silently allowed.
- **Ask goes to the run's own permission modal** through the `Approver`; a push through the proxy is asked once.
- **Fail closed.** Credentials are resolved per project from the linked accounts; a request that cannot be resolved to a linked account is denied, not served from another account.
- **Audit without secrets.** Every request is logged by `audit.rs` with no secret in it.

## Not covered here
How accounts are linked to projects: user pages [Accounts and quota](../user/accounts-and-quota.md) and the account commands in `src-tauri/src/commands/`.
