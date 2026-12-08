// The work fields every note (regular and secret) can carry: deadline, priority,
// status. All optional: a note without them is a plain note, not a task. The
// backend rules live in src-tauri/src/note_work.rs; these helpers are the UI's
// side of them. Kept free of Vue / Tauri / `@/` imports so `node --test` can load it.

export type NoteStatus = 'todo' | 'in_progress' | 'done'
export type NotePriority = 1 | 2 | 3

export interface NoteWorkFields {
  /** Local date `YYYY-MM-DD`. */
  due_date: string | null
  /** Local time `HH:mm` (24 h); only with a `due_date`. */
  due_time: string | null
  /** 1 High, 2 Medium, 3 Low. */
  priority: NotePriority | null
  /** null = not a task. */
  status: NoteStatus | null
}

/** Wire shape of `set_note_fields` / `secret_note_set_fields`: absent = keep, null = clear. */
export type NoteFieldsPatch = Partial<NoteWorkFields>

export type NoteKind = 'note' | 'secret'
export type NotesScope = 'regular' | 'all' | 'secret'

export const NOTE_STATUSES: readonly NoteStatus[] = ['todo', 'in_progress', 'done']
export const NOTE_PRIORITIES: readonly NotePriority[] = [1, 2, 3]

export const EMPTY_WORK: NoteWorkFields = Object.freeze({
  due_date: null,
  due_time: null,
  priority: null,
  status: null,
})

/** The four fields of a note-like object; missing or undefined ones read as null. */
export function workFields(x: Partial<NoteWorkFields> | null | undefined): NoteWorkFields {
  return {
    due_date: x?.due_date ?? null,
    due_time: x?.due_time ?? null,
    priority: x?.priority ?? null,
    status: x?.status ?? null,
  }
}

const WORK_KEYS = ['due_date', 'due_time', 'priority', 'status'] as const

/** Only the keys that changed. Clearing the date always clears the time too (the backend rule). */
export function patchFor(before: NoteWorkFields, after: NoteWorkFields): NoteFieldsPatch {
  const patch: NoteFieldsPatch = {}
  for (const key of WORK_KEYS) {
    if (before[key] !== after[key]) Object.assign(patch, { [key]: after[key] })
  }
  if ('due_date' in patch && patch.due_date === null) patch.due_time = null
  return patch
}

const TYPED_TIME = /^(\d{1,2}):(\d{2})$/
const HM = /^([01]\d|2[0-3]):[0-5]\d$/
const YMD = /^(\d{4})-(\d{2})-(\d{2})$/

/** A typed time `H:mm` or `HH:mm` as `HH:mm`; null when it is not a real time of day. */
export function normalizeTime(input: string): string | null {
  const m = TYPED_TIME.exec(input.trim())
  if (!m) return null
  const h = Number(m[1])
  const min = Number(m[2])
  if (h > 23 || min > 59) return null
  return `${String(h).padStart(2, '0')}:${m[2]}`
}

/** `YYYY-MM-DD` naming a real calendar day (2026-02-30 is not). */
export function isValidYmd(s: string): boolean {
  const m = YMD.exec(s)
  if (!m) return false
  const y = Number(m[1])
  const mo = Number(m[2])
  const d = Number(m[3])
  const date = new Date(y, mo - 1, d)
  return date.getFullYear() === y && date.getMonth() === mo - 1 && date.getDate() === d
}

/** Strict `HH:mm`, 00:00 … 23:59. */
export function isValidHm(s: string): boolean {
  return HM.test(s)
}
