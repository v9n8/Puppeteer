# History, search, archive and Trash

## What it is for
Find old sessions, hide the ones you are done with, and recover or remove deleted ones.

## Video

Find any session (Vietnamese captions):

https://github.com/user-attachments/assets/e7a3f506-fc62-4511-a353-73028528445b

## How to use
**History and archive**
1. A project's session list has two tabs: **History** and **Archived Sessions**.
2. **Archive** a session to move it out of History; **Unarchive** to bring it back. Sending a message to an archived session brings it back to History by itself.
3. Archive is refused while the session or one of its workers is running.

**Search**
1. Open **Search** and type a word. It looks in the prompts and replies of every session, including sessions mirrored from the `claude` / `codex` CLIs.
2. Pick a project or **All projects**. ↑ ↓ moves through the hits, Enter opens the session at that message.
3. If there are too many hits, only the first ones are shown: narrow the query.

**Trash**
1. Everything you delete goes to **Trash** (in the sidebar). Nothing is removed from disk yet.
2. The tabs group what was deleted: **Sessions & projects**, **Notes**, **Threads**, **Schedules** and **Configuration**. Each tab shows its count. **Configuration** mixes the rest: MCP server, VPS server, Response style, Session flag and Repository.
3. The search box and the sort menu (deleted or created date, newest or oldest first) apply to the open tab.
4. **Restore** (or **Restore project**, **Restore all**) brings an item back. **Delete permanently** removes one item for good; **Delete all in this tab permanently** empties the open tab; **Empty trash** empties every tab.

## Limits
- Search is plain word matching over messages, not a semantic search.
- A worker of a deleted Conductor session shows as "+N workers" in the same Trash row.

## Related settings
- **Settings → Features → Sessions & chat**: "Search across sessions", "Mirror Claude CLI sessions", "Mirror Codex CLI sessions".
- **Settings → Storage** cleans old files; its option "Clean up old files automatically" is in Features → App.

## Claude and Codex, and OS
Both engines appear in search and History. CLI mirroring has a separate switch per engine. No OS difference.

Code: `src/views/SessionSearchView.vue`, `src/views/TrashView.vue`, `src-tauri/src/commands/session_search.rs`, `run_archive.rs`.
