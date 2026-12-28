// The kinds of the Trash besides sessions and projects (notes, threads, …), as the
// backend's `trash_kinds` module names them, and how the Trash screen shows them.

/** Mirrors `TrashKind` of `src-tauri/src/trash_kinds/mod.rs`. */
export type TrashKind =
  | 'note'
  | 'thread'
  | 'schedule'
  | 'mcp_server'
  | 'vps_server'
  | 'response_style'
  | 'session_flag'
  | 'repo'

/** Every kind, in the backend's order (`TrashKind::ALL`). */
export const TRASH_KINDS: readonly TrashKind[] = [
  'note',
  'thread',
  'schedule',
  'mcp_server',
  'vps_server',
  'response_style',
  'session_flag',
  'repo',
]

/** An item of one kind in the Trash (`list_trash_items`). */
export interface TrashItem {
  kind: TrashKind
  id: string
  name: string
  project_id: string | null
  project_name: string | null
  /** When it went to the Trash (RFC 3339). */
  deleted_at: string
  created_at: string
  /** A short extra line (host, path, …), if the kind has one. */
  detail: string | null
}

/** What a purge could not remove from disk. */
export interface PurgeOutcome {
  leftovers: string[]
}

/** {@link PurgeOutcome} of every item of a kind, with how many were purged. */
export interface PurgeKindOutcome extends PurgeOutcome {
  count: number
  /** One error per item that could not be purged; the other items still were. */
  errors: string[]
}

export const TRASH_COMMANDS = {
  list: 'list_trash_items',
  restore: 'restore_item',
  purge: 'purge_item',
  purgeKind: 'purge_trash_kind',
} as const

/** The Trash tab that lists a kind. */
export type TrashKindTab = 'notes' | 'threads' | 'schedules' | 'config'

export const TRASH_KIND_TAB: Readonly<Record<TrashKind, TrashKindTab>> = {
  note: 'notes',
  thread: 'threads',
  schedule: 'schedules',
  mcp_server: 'config',
  vps_server: 'config',
  response_style: 'config',
  session_flag: 'config',
  repo: 'config',
}

/** i18n key of a kind's name. */
export const TRASH_KIND_LABEL_KEY: Readonly<Record<TrashKind, string>> = {
  note: 'trash.kind.note',
  thread: 'trash.kind.thread',
  schedule: 'trash.kind.schedule',
  mcp_server: 'trash.kind.mcp_server',
  vps_server: 'trash.kind.vps_server',
  response_style: 'trash.kind.response_style',
  session_flag: 'trash.kind.session_flag',
  repo: 'trash.kind.repo',
}

export type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>
