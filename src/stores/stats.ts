import { invoke } from '@/lib/tauri'
import type { CleanupOutcome, CleanupPreview, Compacted } from '@/lib/storageCleanup'
import type { SelectionOutcome, StorageBreakdown, StorageFilter, StorageLocations } from '@/lib/storageFilter'
import type { SessionListFilter, SessionPage, SessionSort, SessionTarget, SessionTrashOutcome } from '@/lib/sessionList'

export interface StatsFilter {
  from?: string | null
  to?: string | null
  engine?: string | null
  project_id?: string | null
  /** Claude account id, or `NO_ACCOUNT` for usage without a managed account. */
  account_id?: string | null
  /** Minutes east of UTC: days are grouped and filtered on the user's clock. */
  tz_offset_min?: number | null
}

/** Account filter value for Claude usage made without a managed account (global ~/.claude). */
export const NO_ACCOUNT = '__none'

export interface UsageSummary {
  total_tokens: number
  total_input: number
  total_output: number
  total_cache: number
  total_cost: number
  estimated_cost: number
  total_runs: number
  total_turns: number
}

export interface DailyPoint {
  date: string
  tokens: number
  cost: number
  runs: number
}

export interface EngineStat {
  engine: string
  tokens: number
  cost: number
  runs: number
}

export interface ProjectStat {
  project_id: string | null
  project_name: string | null
  tokens: number
  cost: number
  runs: number
}

export interface ModelStat {
  model: string | null
  tokens: number
  cost: number
  runs: number
}

export interface AccountStat {
  engine: string
  account_id: string | null
  account_label: string | null
  tokens: number
  cost: number
  runs: number
}

export interface StatsResult {
  summary: UsageSummary
  daily: DailyPoint[]
  by_engine: EngineStat[]
  by_project: ProjectStat[]
  by_model: ModelStat[]
  by_account: AccountStat[]
}

export interface BackfillResult {
  inserted: number
  runs_scanned: number
}

export interface ResetResult {
  runs_deleted: number
  usage_cleared: number
}

export interface StorageCategory {
  id: string
  label: string
  description: string
  path: string
  size_bytes: number
  file_count: number
  /** Already counted in another row (left out of the totals). */
  subset: boolean
  /** RFC 3339 mtime of the row's newest file (view-only rows). */
  modified_at?: string | null
  /** What Compact gives back (database row only). */
  freeable_bytes?: number | null
}

export interface StorageStats {
  categories: StorageCategory[]
  total_bytes: number
  total_files: number
  data_root?: StorageLocations
}

export function getStorageStats(): Promise<StorageStats> {
  return invoke<StorageStats>('get_storage_stats')
}

export function previewStorageCleanup(): Promise<CleanupPreview> {
  return invoke<CleanupPreview>('preview_storage_cleanup')
}

/** Local-only. Rejects with `busy` while another cleanup runs. */
export function runStorageCleanup(): Promise<CleanupOutcome> {
  return invoke<CleanupOutcome>('run_storage_cleanup')
}

/** The Storage tab's grouped rows for a filter. Read-only. */
export function getStorageBreakdown(filter: StorageFilter): Promise<StorageBreakdown> {
  return invoke<StorageBreakdown>('get_storage_breakdown', { filter })
}

/** Local-only. Rejects with `busy`, `no_rows`, `unknown_row:<id>`, `not_cleanable:<id>`, `row_disabled:<id>:<why>`. */
export function cleanStorageSelection(filter: StorageFilter, rowIds: string[]): Promise<SelectionOutcome> {
  return invoke<SelectionOutcome>('clean_storage_selection', { filter, rowIds })
}

/** Local-only. One page of the Sessions tab; rejects with `page_size` or a bad filter. */
export function listStorageSessions(filter: SessionListFilter, sort: SessionSort, page: number, pageSize: number): Promise<SessionPage> {
  return invoke<SessionPage>('list_storage_sessions', { filter, sort, page, pageSize })
}

/** Local-only. Moves sessions to the Trash; rejects with `busy`, `no_sessions` or a bad filter. */
export function trashStorageSessions(target: SessionTarget): Promise<SessionTrashOutcome> {
  return invoke<SessionTrashOutcome>('trash_storage_sessions', { target })
}

/** Local-only. Rejects with `runs_active`, `db_busy`, `busy` or SQLite's message. */
export function compactDatabase(): Promise<Compacted> {
  return invoke<Compacted>('compact_database')
}

export function getUsageStats(filter: StatsFilter): Promise<StatsResult> {
  return invoke<StatsResult>('get_usage_stats', { filter })
}

export function backfillUsage(): Promise<BackfillResult> {
  return invoke<BackfillResult>('backfill_usage')
}

export function resetUsageStats(): Promise<ResetResult> {
  return invoke<ResetResult>('reset_usage_stats')
}
