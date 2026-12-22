// The SQLite renderer's backend calls (src-tauri/src/commands/files_sqlite.rs).
// All read-only and local: no command takes SQL, a table must be one the schema lists.
import { invoke } from '@/lib/tauri'
import type { SqliteCell } from '@/lib/sqliteView'

export interface SqliteTable {
  name: string
  kind: 'table' | 'view' | 'virtual'
  columns: number
  /** null: not counted within the backend's time budget. */
  rows: number | null
}

export interface SqliteRows {
  columns: string[]
  columnsCut: boolean
  rows: SqliteCell[][]
  hasMore: boolean
}

/** Whether the file starts with the SQLite header (asked only after its text read failed). */
export function sniffSqlite(projectPath: string, filePath: string): Promise<boolean> {
  return invoke<boolean>('sqlite_sniff', { projectPath, filePath })
}

export function sqliteSchema(projectPath: string, filePath: string): Promise<{ tables: SqliteTable[] }> {
  return invoke('sqlite_schema', { projectPath, filePath })
}

export function sqliteRows(projectPath: string, filePath: string, table: string, offset: number, limit: number): Promise<SqliteRows> {
  return invoke('sqlite_rows', { projectPath, filePath, table, offset, limit })
}
