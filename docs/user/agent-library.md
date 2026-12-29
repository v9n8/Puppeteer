# Skills, Rules and MCP (agent library)

## What it is for
The **Library** screen lists the skills, rules, slash commands, agents, hooks, plugins and memory files that the `claude` and `codex` CLIs read, and lets you edit them. **MCP** (Settings) defines MCP servers once and enables them per project.

## How to use
1. Open **Library**. Tab **Global** shows your home folder; **By project** shows a project's own files. Filter by kind (Skills, Rules, Commands, Agents, Hooks, Plugins, Memory) and engine.
2. Select an item to preview or edit it; save with the shortcut. Each item shows where it lives: In git, a Puppeteer link, or a symlink.
3. **Duplicate to Global** copies a project item into your global folder.
4. **MCP**: add a server (stdio, or HTTP / SSE), then **Enable** it for a project. **Import** brings servers from other tools. **Export JSON** writes the server with its env / header names but empty values; **Export JSON with secret values** also writes the values. The file is private to you on macOS and Linux (on Windows it takes the folder's permissions); keep it private.
5. The **built-in Puppeteer MCP** gives agents your notes, past sessions, projects and a code index. The Google tools are off by default.

## Limits
- If the file changed on disk since you opened it, saving asks you to reload or overwrite.
- A file that is not valid can be opened and deleted, but a save is refused.
- Editing a Puppeteer link changes every project that uses it.
- SSE servers work only with Claude; Codex skips them.
- Memory files owned by the other engine's library are read-only here.

## Related settings
**Settings → Features → Agent library**: each kind, global skills (writes into `~/.claude/skills` for Claude or `~/.agents/skills` for Codex), import from other tools, code index.

## Claude and Codex, and OS
Both engines have their own files; items show an engine badge. Links and symlinks follow each OS's rules.

Code: `src/views/LibraryView.vue`, `src/components/library/`, `src-tauri/src/commands/library_items.rs`, `mcp.rs`.
