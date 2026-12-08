// Tool definitions for regular notes that carry work fields (migration 0048):
// notes_list / notes_read / notes_create / notes_update. The other notes_* tools
// stay in index.mjs. Field rules live in note-fields.mjs.

import * as store from './store.mjs';
import {
  applyFields,
  fieldsText,
  hasFieldPatch,
  listNotesWithFields,
  readFields,
  STATUS_FILTERS,
  writeFields,
} from './note-fields.mjs';

// Shared by notes_create and notes_update; null clears, "" also clears the text fields.
const FIELD_PROPS = {
  due_date: { type: ['string', 'null'], description: 'Deadline date YYYY-MM-DD (local). null or "" clears it and the time.' },
  due_time: { type: ['string', 'null'], description: 'Deadline time HH:mm, 24 h (local); needs due_date. null or "" clears it.' },
  priority: { type: ['integer', 'null'], enum: [1, 2, 3, null], description: '1 high, 2 medium, 3 low; null clears.' },
  status: {
    type: ['string', 'null'],
    enum: ['todo', 'in_progress', 'done', '', null],
    description: 'todo, in_progress or done; null or "" = a plain note (not a task).',
  },
};

const fieldPatch = (a) => Object.fromEntries(Object.entries(a).filter(([k]) => k in FIELD_PROPS));

export function noteTools({ firstLine }) {
  return {
    notes_list: {
      description:
        'List Puppeteer quick notes (markdown scratchpad). Defaults to the current project; pass scope="all" for every project. Returns id, title, a short preview, the set work fields (deadline, priority P1-P3, status) and the linked session (run) ids. Filter by status, or status="none" for notes that are not tasks.',
      inputSchema: {
        type: 'object',
        properties: {
          scope: { type: 'string', enum: ['project', 'all'], description: 'project (default) or all' },
          limit: { type: 'integer', minimum: 1, maximum: 200 },
          status: { type: 'string', enum: STATUS_FILTERS, description: 'Only notes with this status; none = not a task' },
        },
      },
      handler: (a) => {
        const rows = listNotesWithFields(a);
        if (!rows.length) return 'No notes found.';
        return rows
          .map((n) => {
            const title = n.title || firstLine(n.content) || '(untitled)';
            const preview = firstLine(n.content).slice(0, 120);
            const fields = fieldsText(n);
            const sessions = n.linked_runs ? ` · sessions: ${n.linked_runs}` : '';
            return `- [${n.id}] ${title}${preview && preview !== title ? ` — ${preview}` : ''} (updated ${n.updated_at})${fields ? ` · ${fields}` : ''}${sessions}`;
          })
          .join('\n');
      },
    },

    notes_read: {
      description:
        'Read the full markdown body of one note by id (plus its work fields and the linked session (run) ids, when any).',
      inputSchema: {
        type: 'object',
        properties: { id: { type: 'string' } },
        required: ['id'],
      },
      handler: (a) => {
        const n = store.readNote(a.id);
        if (!n) return `Note not found: ${a.id}`;
        const fields = fieldsText(readFields(a.id));
        const meta = `${fields ? `\n- fields: ${fields}` : ''}${n.linked_runs ? `\n- linked_sessions: ${n.linked_runs}` : ''}`;
        return `# ${n.title || '(untitled)'}${meta}\n\n${n.content || '(empty)'}`;
      },
    },

    notes_create: {
      description:
        'Create a new quick note. Links to the current project by default; pass project="<id or name>" for another project, or scope="global" for a project-less note. Optional work fields make it a task: due_date (+ due_time), priority, status. Use this to persist decisions, specs or context for later sessions.',
      inputSchema: {
        type: 'object',
        properties: {
          content: { type: 'string', description: 'Markdown body' },
          title: { type: 'string', description: 'Optional short title' },
          scope: { type: 'string', enum: ['project', 'global'] },
          project: { type: 'string', description: 'Project id or name (see projects_list); overrides scope' },
          ...FIELD_PROPS,
        },
        required: ['content'],
      },
      handler: (a) => {
        const patch = fieldPatch(a);
        // Checked before anything is written: a bad field creates no note.
        const work = hasFieldPatch(patch) ? applyFields({}, patch) : null;
        const n = store.tx(() => {
          const created = store.createNote(a);
          if (work) writeFields(created.id, work);
          return created;
        });
        return `Created note ${n.id}.`;
      },
    },

    notes_update: {
      description:
        'Change a note: title and/or content (replaced), and/or its work fields (due_date, due_time, priority, status). Omitted fields are left unchanged; null clears a field, and "" also clears due_date, due_time and status. Clearing due_date clears due_time. Nothing is written when any value is invalid.',
      inputSchema: {
        type: 'object',
        properties: {
          id: { type: 'string' },
          title: { type: 'string' },
          content: { type: 'string' },
          ...FIELD_PROPS,
        },
        required: ['id'],
      },
      handler: (a) => {
        const patch = fieldPatch(a);
        const withFields = hasFieldPatch(patch);
        const withText = a.title != null || a.content != null;
        if (!withText && !withFields) throw new Error('nothing to update: pass title, content or a work field');
        const current = readFields(a.id);
        if (!current) throw new Error(`note not found: ${a.id}`);
        const work = withFields ? applyFields(current, patch) : null;
        store.tx(() => {
          if (withText) store.updateNote(a);
          if (work) writeFields(a.id, work);
        });
        return `Updated note ${a.id}.`;
      },
    },
  };
}
