# Board and flags

## What it is for
The **Board** shows sessions as cards in columns, one column per **flag**. A flag is a colour label you set on a session (one flag per session). Default flags are Backlog, To Do, In Progress, In Review and Done; you can add your own.

## Video

Track work on the Board (Vietnamese captions):

https://github.com/user-attachments/assets/bb327724-04c5-4074-83ed-a81b3499667d

## How to use
1. Open **Board**, then choose a project or **All projects**.
2. Drag a card to another column to set its flag; drop it on **No flag** to remove the flag. Several selected cards move together (drag on empty space for a box select).
3. Keyboard: Tab or arrows choose a card, Enter opens it, Space lifts it, left / right choose a column, Space drops, Esc cancels.
4. A toast offers **Undo** after each move.
5. You can also right-click a session and use **Set flag**, or use the flag chip in a session.
6. **Filter** chooses which columns are shown; **Manage flags** edits them.

## Limits
- Shared flags are available to every project. A project can hide a shared flag or own flags of its own; you cannot drop a card on a column its project hides, nor on another project's own flag.
- A card shows "Waiting for you to grant permission" when its session needs an answer.

## Related settings
- **Settings → Flag**: shared flags (add, rename, restore the default ones).
- Project settings, **Flag**: the project's own flags and the shared flags it hides.
- **Settings → Features → Sessions & chat → Board** turns the Board off; flags still show in History.

## Claude and Codex, and OS
Same for both engines and all three OS.

Code: `src/views/BoardView.vue`, `src/components/board/`, `src-tauri/src/commands/flag_board.rs`, `session_flags.rs`.
