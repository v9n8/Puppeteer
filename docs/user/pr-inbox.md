# PR Reviews (PR Inbox)

## What it is for
One list of every pull request you were asked to review, across all GitHub accounts you added, with a one-click AI review.

## Video

Review PRs with AI (Vietnamese captions):

https://github.com/user-attachments/assets/00166cc1-5abd-469f-a4fd-25fedc07babd

## How to use
1. Add GitHub accounts in Settings; open **PR Reviews**.
2. Search (title, `#number`, repo, author) and press Enter; use **Filters** (project, author, account, review status) and **Group by** (None, Project, Repository, Author, Reviewer account).
3. **AI Review** on a PR starts a review session; **View review** opens it later. Status shows Not reviewed, Reviewing, Reviewed, or Not in puppeteer (the repo is not a project here; **Add to puppeteer** adds it).
4. **AI review all (n)** in a group starts reviews one after another, with a confirmation first.
5. **Check automatically** polls every N minutes or is off. **Review as** picks the account when several are requested.
6. **Open on GitHub** opens the PR in the browser.

## Limits
- Bulk review is capped; the rest is listed as "run it again for the rest".
- If one account fails to load, the rest still show with a warning.
- PRs from bots are hidden into a "Bots" group: GitHub's own bot flag plus logins you add under **Bot accounts**.
- PRs without updates for a long time are flagged stale.

## Related settings
**Settings → Features → GitHub / GitLab → PR Reviews** (also "Runs from issues and PRs", which starts a session from an issue or PR). The inbox can open in its own window.

## Claude and Codex, and OS
The review runs as a normal session with the engine you have as default. No OS difference.

Code: `src/views/PrInboxView.vue`, `src/stores/prInbox.ts`, `src-tauri/src/pr_inbox/`.
