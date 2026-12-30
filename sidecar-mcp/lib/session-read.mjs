// `session_read`: one past session's transcript, current project only. `store.getRun`
// returns null for another project's run, a trashed run and an unknown id alike,
// so the three read the same and an id leaks nothing. A side chat is read only
// by its own main session, and only its own turns (lib/side-chat-read.mjs); for
// any other caller it reads as missing too.
//
// Paging (`tail`, `from_turn`) counts whole turns (lib/transcript.mjs `pageTranscript`):
// a `@session` reference in the composer asks the agent for `tail: true`, the newest
// part of a long session, which a head-first cut would drop.

import * as store from './store.mjs';
import { pageTranscript, readRunTranscript } from './transcript.mjs';
import { ownSideChat, readSideChatTranscript } from './side-chat-read.mjs';

/**
 * The heading title of side chat `run`: the user's name for it, marked as a side
 * chat; unnamed (SE-60 leaves its title empty), the name "Keep as session" gives
 * it (runs/side_chat.rs `keep`), which already says so. `titleOf` when neither has a title.
 */
function sideChatHeading(run, titleOf) {
  if (!run.title && run.main_title) return `${run.main_title} (side chat)`;
  return `${titleOf(run)} — side chat`;
}

/** The `session_read` tool; `titleOf(run)` is the server's display title. */
export function sessionReadTool(titleOf) {
  return {
    session_read: {
      description:
        'Read the transcript of one past run/session by run id, rendered as markdown. Use to recall what was discussed or decided in an earlier session. tail: true reads the newest turns first; page with the from_turn the result names.',
      inputSchema: {
        type: 'object',
        properties: {
          run_id: { type: 'string' },
          max_chars: { type: 'integer', minimum: 500, maximum: 40000, description: 'truncation cap (default 8000)' },
          tail: { type: 'boolean' },
          from_turn: { type: 'integer' },
        },
        required: ['run_id'],
      },
      handler: (a) => {
        // getRun first: it keeps the `run_id is required` / no-project errors as they were.
        const run = store.getRun(a.run_id) ?? ownSideChat(a.run_id);
        if (!run) return `No session ${a.run_id} in this project.`;
        const t = run.sideChat ? readSideChatTranscript(run, run.project_path) : readRunTranscript(run, run.project_path);
        if (!t) return `No transcript available for run ${a.run_id}.`;
        const head = `# ${run.sideChat ? sideChatHeading(run, titleOf) : titleOf(run)}\n_${run.engine}/${run.status} · ${run.created_at} · ${run.project_name}_\n\n`;
        return head + pageTranscript(t.messages, {
          tail: a.tail === true,
          fromTurn: a.from_turn == null ? undefined : Number(a.from_turn),
          maxChars: Math.max(500, Math.min(40000, Number(a.max_chars) || 8000)),
        });
      },
    },
  };
}
