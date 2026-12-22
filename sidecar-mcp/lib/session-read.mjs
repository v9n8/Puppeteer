// `session_read`: one past session's transcript, current project only. `store.getRun`
// returns null for another project's run, a trashed run and an unknown id alike,
// so the three read the same and an id leaks nothing.
//
// Paging (`tail`, `from_turn`) counts whole turns (lib/transcript.mjs `pageTranscript`):
// a `@session` reference in the composer asks the agent for `tail: true`, the newest
// part of a long session, which a head-first cut would drop.

import * as store from './store.mjs';
import { pageTranscript, readRunTranscript } from './transcript.mjs';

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
        const run = store.getRun(a.run_id);
        if (!run) return `No session ${a.run_id} in this project.`;
        const t = readRunTranscript(run, run.project_path);
        if (!t) return `No transcript available for run ${a.run_id}.`;
        const head = `# ${titleOf(run)}\n_${run.engine}/${run.status} · ${run.created_at} · ${run.project_name}_\n\n`;
        return head + pageTranscript(t.messages, {
          tail: a.tail === true,
          fromTurn: a.from_turn == null ? undefined : Number(a.from_turn),
          maxChars: Math.max(500, Math.min(40000, Number(a.max_chars) || 8000)),
        });
      },
    },
  };
}
