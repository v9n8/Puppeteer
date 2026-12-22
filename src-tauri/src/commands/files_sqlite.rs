//! Read-only view of a SQLite file in the file viewer: its tables and views,
//! then one page of rows. Same path confinement as `read_project_file`
//! (`resolve_readable`).
//!
//! Never writes the user's database: the connection is `SQLITE_OPEN_READONLY`,
//! sets no pragma that writes (no `journal_mode`, `synchronous`…), never runs
//! SQL the user typed, and a table name must be one the schema lists before it
//! is quoted into a statement. One connection per call, closed before the
//! command returns, so no handle stays open (Windows could not delete or rename
//! the file while one does). A WAL database with no `-wal` beside it opens
//! `immutable` (see [`open_plan`]) so the read creates no `-wal` / `-shm`, and
//! is read again when the file changed meanwhile (`read_stable!`); otherwise
//! the plain read-only open also reads what the `-wal` holds that is not
//! checkpointed yet (the app's own `data.db` while it runs). Paths go to
//! sqlx as a `PathBuf` (never a hand-built URI), so Windows paths and `?`, `#`,
//! `%` stay literal. No OS-specific code: locks and paths live in SQLite's VFS.
//!
//! Local only: not in the remote allow list.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use sqlx::sqlite::{SqliteConnectOptions, SqliteRow};
use futures_util::TryStreamExt;
use sqlx::{Connection, Row, SqliteConnection};

use super::resolve_readable;
use super::worktrees::WorkTrees;

const MAGIC: &[u8; 16] = b"SQLite format 3\0";
/// Bytes of the database header read to pick the open plan.
const HEAD: usize = 100;
/// Wait for a writer's lock at most this long, then report it.
const BUSY: Duration = Duration::from_secs(2);
/// All row counts of one `sqlite_schema` call share this time.
const COUNT_BUDGET: Duration = Duration::from_secs(2);
const ROWS_BUDGET: Duration = Duration::from_secs(5);
const PAGE_DEFAULT: u32 = 100;
const PAGE_MAX: u32 = 500;
/// Characters of a text cell sent; the rest is cut (in SQL, so a huge cell is never copied out).
const TEXT_MAX: usize = 1000;
/// Bytes of cell text in one reply; at least one row is always sent.
const REPLY_MAX: usize = 4 << 20;
/// Columns shown: two result columns each, well under SQLite's 2000.
const COLS_MAX: usize = 500;
/// Rows sqlx's worker may read ahead of the page being built: keeps a hostile page's memory near `REPLY_MAX`.
const ROW_BUFFER: usize = 4;
/// SQLite's names for the rowid; a column may take one, then the next one still means the rowid.
const ROWID_NAMES: [&str; 3] = ["rowid", "_rowid_", "oid"];
/// The columns the grid shows: xinfo, not info, so generated columns too; `hidden = 1` are a
/// virtual table's hidden columns (FTS5's own). The list counts the same set.
const GRID_COLUMNS: &str = "SELECT name FROM pragma_table_xinfo(?) WHERE hidden <> 1";
const GRID_COLUMN_COUNT: &str = "SELECT count(*) FROM pragma_table_xinfo(?) WHERE hidden <> 1";

const NOT_SQLITE: &str = "not_sqlite";
const UNKNOWN_TABLE: &str = "unknown_table";
const OPEN_FAILED: &str = "open_failed";
const TIMEOUT: &str = "timeout";
/// Two immutable reads saw the file change under them (see `read_stable!`).
const FILE_CHANGED: &str = "file_changed";
/// `SQLITE_INTERRUPT`: the progress handler stopped the statement.
const INTERRUPTED: &str = "9";

// ── Pure ──────────────────────────────────────────────────────────────────────

/// An identifier as SQL text: wrapped in `"`, every `"` inside doubled.
pub(crate) fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn is_sqlite_header(head: &[u8]) -> bool {
    head.starts_with(MAGIC)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Plan {
    ReadOnly,
    Immutable,
}

/// How to open a file whose header is `head`. A WAL database (header bytes 18
/// and 19 both 2) with no `-wal` file is fully checkpointed and has no open
/// connection: `immutable` reads all of it and, unlike a read-only WAL open,
/// neither fails nor creates `-wal` / `-shm` beside it. Anything else opens
/// plain read-only, which reads the `-wal` too.
fn open_plan(head: &[u8], wal_exists: bool) -> Result<Plan, String> {
    if head.len() < HEAD || !is_sqlite_header(head) {
        return Err(NOT_SQLITE.to_string());
    }
    let wal = head[18] == 2 && head[19] == 2;
    Ok(if wal && !wal_exists { Plan::Immutable } else { Plan::ReadOnly })
}

/// `<db>-wal`, `<db>-shm`: appended to the path's OS string, never formatted.
fn side_file(db: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(db.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

/// `(limit, offset)` to bind: limit 1…500 (default 100), offset within `i64`.
fn clamp_page(limit: Option<u32>, offset: Option<u64>) -> (i64, i64) {
    let limit = limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
    let offset = offset.unwrap_or(0).min(i64::MAX as u64);
    (i64::from(limit), offset as i64)
}

/// Text cell bytes (invalid UTF-8 shown lossy), cut to `TEXT_MAX` chars.
fn cut_text(bytes: &[u8]) -> (String, bool) {
    let text = String::from_utf8_lossy(bytes);
    match text.char_indices().nth(TEXT_MAX) {
        Some((at, _)) => (text[..at].to_string(), true),
        None => (text.into_owned(), false),
    }
}

fn open_options(path: &Path, plan: Plan) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .create_if_missing(false)
        .immutable(plan == Plan::Immutable)
        .busy_timeout(BUSY)
        .row_buffer_size(ROW_BUFFER)
}

/// The first rowid name no column shadows (SQLite's own rule); `None` when all three are columns.
fn rowid_name(cols: &[String]) -> Option<&'static str> {
    ROWID_NAMES.into_iter().find(|r| !cols.iter().any(|c| c.eq_ignore_ascii_case(r)))
}

/// One page of `table`: per column its `typeof` and its value, text cut and
/// blobs replaced by their length in SQL. Bound: `LIMIT ? OFFSET ?`.
fn rows_sql(table: &str, cols: &[String], order_by: Option<&str>) -> String {
    let exprs: Vec<String> = cols
        .iter()
        .map(|c| {
            let q = quote(c);
            format!(
                "typeof({q}), CASE typeof({q}) WHEN 'text' THEN substr({q}, 1, {}) WHEN 'blob' THEN length({q}) ELSE {q} END",
                TEXT_MAX + 1
            )
        })
        .collect();
    let order = order_by.map(|o| format!(" ORDER BY {o}")).unwrap_or_default();
    format!("SELECT {} FROM {}{order} LIMIT ? OFFSET ?", exprs.join(", "), quote(table))
}

// ── Reply shapes ──────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct Entry {
    name: String,
    /// `table`, `view` or `virtual`.
    kind: String,
    columns: i64,
    /// `None`: not counted within the time budget.
    rows: Option<i64>,
    #[serde(skip)]
    without_rowid: bool,
}

#[derive(Debug, Serialize)]
pub struct Schema {
    tables: Vec<Entry>,
}

/// A cell as the viewer shows it; numbers as strings (JS loses digits past 2^53, and `inf` is not JSON).
#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Cell {
    Null,
    Int { v: String },
    Real { v: String },
    Text { v: String, cut: bool },
    Blob { n: i64 },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rows {
    columns: Vec<String>,
    columns_cut: bool,
    rows: Vec<Vec<Cell>>,
    has_more: bool,
}

// ── IO: std + sqlx only ───────────────────────────────────────────────────────

fn read_head(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{OPEN_FAILED}: {e}"))?;
    let mut head = Vec::with_capacity(HEAD);
    file.take(HEAD as u64).read_to_end(&mut head).map_err(|e| format!("{OPEN_FAILED}: {e}"))?;
    Ok(head)
}

fn open_failed(e: impl std::fmt::Display) -> String {
    format!("{OPEN_FAILED}: {e}")
}

fn is_interrupt(e: &sqlx::Error) -> bool {
    e.as_database_error().and_then(|d| d.code()).as_deref() == Some(INTERRUPTED)
}

/// What an immutable read relies on staying put: the file's size and mtime, and no `-wal` beside it.
#[derive(Debug, PartialEq)]
struct Stamp {
    len: Option<u64>,
    modified: Option<SystemTime>,
    wal: bool,
}

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok();
    Stamp {
        len: meta.as_ref().map(|m| m.len()),
        modified: meta.and_then(|m| m.modified().ok()),
        wal: side_file(path, "-wal").exists(),
    }
}

fn changed_error() -> String {
    FILE_CHANGED.to_string()
}

/// How a connection was opened, to tell afterwards whether its read can be trusted.
struct Check {
    plan: Plan,
    before: Stamp,
}

impl Check {
    /// An immutable open takes no lock, so a writer that opened the file between the
    /// `-wal` check and the end of the read (it creates `-wal`; a checkpoint moves the
    /// file's mtime) may have been missed or half read. Read-only opens are locked.
    fn holds(&self, path: &Path) -> bool {
        self.plan == Plan::ReadOnly || stamp(path) == self.before
    }
}

async fn open(path: &Path) -> Result<(SqliteConnection, Check), String> {
    let before = stamp(path);
    let plan = open_plan(&read_head(path)?, before.wal)?;
    let conn = SqliteConnection::connect_with(&open_options(path, plan)).await.map_err(open_failed)?;
    Ok((conn, Check { plan, before }))
}

/// `read_stable!(path, conn => future)`: await `future` with `conn` a fresh
/// connection to `path`, closed before going on. A read [`Check::holds`] does
/// not trust runs again, read-only this time if the `-wal` is there now; a file
/// that keeps changing under two immutable reads is reported, never shown
/// stale. A macro, not a fn taking a closure: an async closure's future is not
/// provably `Send` for every borrow of the connection, which a command needs.
macro_rules! read_stable {
    ($path:expr, $conn:ident => $read:expr) => {{
        let path: &Path = $path;
        let mut result = Err(changed_error());
        for _ in 0..2 {
            let (mut conn, check) = match open(path).await {
                Ok(opened) => opened,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            };
            let out = {
                let $conn = &mut conn;
                $read.await
            };
            close(conn).await;
            if check.holds(path) {
                result = out;
                break;
            }
            tracing::debug!(event = "sqlite_view_changed_while_read", path = %path.display());
        }
        result
    }};
}

/// Close on every path: an open handle keeps the file locked on Windows.
async fn close(conn: SqliteConnection) {
    if let Err(error) = conn.close().await {
        tracing::warn!(event = "sqlite_view_close_failed", %error);
    }
}

async fn list(conn: &mut SqliteConnection) -> Result<Vec<Entry>, String> {
    let rows = sqlx::query(
        "SELECT name, type, ncol, wr FROM pragma_table_list \
         WHERE schema = 'main' AND type IN ('table', 'view', 'virtual') \
         AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(open_failed)?;
    rows.iter()
        .map(|r| {
            Ok(Entry {
                name: r.try_get(0).map_err(open_failed)?,
                kind: r.try_get(1).map_err(open_failed)?,
                columns: r.try_get(2).map_err(open_failed)?,
                rows: None,
                without_rowid: r.try_get::<i64, _>(3).map_err(open_failed)? != 0,
            })
        })
        .collect()
}

/// Statements on `conn` stop (`SQLITE_INTERRUPT`) once `at` has passed.
async fn deadline(conn: &mut SqliteConnection, at: Instant) -> Result<(), String> {
    conn.lock_handle().await.map_err(open_failed)?.set_progress_handler(1000, move || Instant::now() < at);
    Ok(())
}

async fn no_deadline(conn: &mut SqliteConnection) {
    if let Ok(mut handle) = conn.lock_handle().await {
        handle.remove_progress_handler();
    }
}

async fn schema_with(conn: &mut SqliteConnection, budget: Duration) -> Result<Schema, String> {
    let mut tables = list(conn).await?;
    for entry in &mut tables {
        // The set the grid shows: `pragma_table_list.ncol` also counts a virtual table's hidden columns.
        // A broken view (missing table) cannot be described: it keeps `ncol`.
        match sqlx::query_scalar::<_, i64>(GRID_COLUMN_COUNT).bind(&entry.name).fetch_one(&mut *conn).await {
            Ok(n) => entry.columns = n,
            Err(error) => tracing::debug!(event = "sqlite_view_columns_skipped", table = %entry.name, %error),
        }
    }
    let at = Instant::now() + budget;
    deadline(conn, at).await?;
    for entry in &mut tables {
        if Instant::now() >= at {
            break;
        }
        // `WHERE 1` keeps SQLite off its one-step count, which no progress handler can stop.
        let sql = format!("SELECT count(*) FROM {} WHERE 1", quote(&entry.name));
        match sqlx::query_scalar::<_, i64>(&sql).fetch_one(&mut *conn).await {
            Ok(n) => entry.rows = Some(n),
            Err(error) => tracing::debug!(event = "sqlite_view_count_skipped", table = %entry.name, %error),
        }
    }
    no_deadline(conn).await;
    Ok(Schema { tables })
}

fn cell(row: &SqliteRow, i: usize) -> Result<Cell, String> {
    let kind: String = row.try_get(2 * i).map_err(open_failed)?;
    let v = 2 * i + 1;
    Ok(match kind.as_str() {
        "null" => Cell::Null,
        "integer" => Cell::Int { v: row.try_get_unchecked::<i64, _>(v).map_err(open_failed)?.to_string() },
        // Debug, not Display: keeps the exponent (1e-300) and the `.0` that tells 1.0 from integer 1.
        "real" => Cell::Real { v: format!("{:?}", row.try_get_unchecked::<f64, _>(v).map_err(open_failed)?) },
        "blob" => Cell::Blob { n: row.try_get_unchecked::<i64, _>(v).map_err(open_failed)? },
        _ => {
            // Raw bytes: text that is not valid UTF-8 still shows (lossy).
            let bytes: Vec<u8> = row.try_get_unchecked(v).map_err(open_failed)?;
            let (v, cut) = cut_text(&bytes);
            Cell::Text { v, cut }
        }
    })
}

fn cell_bytes(c: &Cell) -> usize {
    match c {
        Cell::Text { v, .. } | Cell::Int { v } | Cell::Real { v } => v.len(),
        Cell::Null | Cell::Blob { .. } => 8,
    }
}

fn query_error(e: sqlx::Error) -> String {
    if is_interrupt(&e) { TIMEOUT.to_string() } else { open_failed(e) }
}

/// Up to `limit` rows, streamed so no more than about `REPLY_MAX` bytes of cells are built;
/// `true` when more rows follow.
async fn read_page(
    conn: &mut SqliteConnection,
    sql: &str,
    limit: i64,
    offset: i64,
    ncols: usize,
) -> Result<(Vec<Vec<Cell>>, bool), String> {
    let mut stream = sqlx::query(sql).bind(limit + 1).bind(offset).fetch(&mut *conn);
    let mut rows = Vec::new();
    let mut bytes = 0;
    while let Some(row) = stream.try_next().await.map_err(query_error)? {
        if rows.len() as i64 >= limit || bytes >= REPLY_MAX {
            return Ok((rows, true));
        }
        let cells = (0..ncols).map(|i| cell(&row, i)).collect::<Result<Vec<_>, _>>()?;
        bytes += cells.iter().map(cell_bytes).sum::<usize>();
        rows.push(cells);
    }
    Ok((rows, false))
}

async fn rows_with(
    conn: &mut SqliteConnection,
    table: &str,
    limit: Option<u32>,
    offset: Option<u64>,
    budget: Duration,
) -> Result<Rows, String> {
    // Only a name the schema lists reaches a statement.
    let entry = list(conn).await?.into_iter().find(|e| e.name == table).ok_or_else(|| UNKNOWN_TABLE.to_string())?;
    let mut columns: Vec<String> = sqlx::query_scalar(GRID_COLUMNS)
        .bind(&entry.name)
        .fetch_all(&mut *conn)
        .await
        .map_err(open_failed)?;
    // Rowid order for rowid tables, by a rowid name no column shadows (all columns count, not just those shown).
    let order_by = if entry.kind == "table" && !entry.without_rowid { rowid_name(&columns) } else { None };
    let columns_cut = columns.len() > COLS_MAX;
    columns.truncate(COLS_MAX);
    if columns.is_empty() {
        return Ok(Rows { columns, columns_cut, rows: Vec::new(), has_more: false });
    }
    let (limit, offset) = clamp_page(limit, offset);
    let sql = rows_sql(&entry.name, &columns, order_by);
    deadline(conn, Instant::now() + budget).await?;
    let page = read_page(conn, &sql, limit, offset, columns.len()).await;
    no_deadline(conn).await;
    let (rows, has_more) = page?;
    Ok(Rows { columns, columns_cut, rows, has_more })
}

// ── Commands ──────────────────────────────────────────────────────────────────

/// The canonical file `read_project_file` would read, or why it would refuse.
fn resolve(project_path: &str, file_path: &str) -> Result<PathBuf, String> {
    let root = Path::new(project_path).canonicalize().map_err(|e| format!("invalid project path: {e}"))?;
    let file = resolve_readable(&root, file_path, &WorkTrees::new(&root))?;
    if file.is_dir() {
        return Err(format!("{file_path} is a directory, not a file"));
    }
    Ok(file)
}

async fn resolved(project_path: String, file_path: String) -> Result<PathBuf, String> {
    tokio::task::spawn_blocking(move || resolve(&project_path, &file_path))
        .await
        .map_err(|e| format!("join error: {e}"))?
}

fn sniff(project_path: &str, file_path: &str) -> Result<bool, String> {
    let mut head = Vec::with_capacity(MAGIC.len());
    std::fs::File::open(resolve(project_path, file_path)?)
        .and_then(|f| f.take(MAGIC.len() as u64).read_to_end(&mut head))
        .map_err(|e| e.to_string())?;
    Ok(is_sqlite_header(&head))
}

async fn schema_at(path: &Path, budget: Duration) -> Result<Schema, String> {
    read_stable!(path, conn => schema_with(conn, budget))
}

async fn rows_at(path: &Path, table: &str, limit: Option<u32>, offset: Option<u64>, budget: Duration) -> Result<Rows, String> {
    read_stable!(path, conn => rows_with(conn, table, limit, offset, budget))
}

/// Whether the file starts with the SQLite header (asked after its text read failed).
#[tauri::command]
pub async fn sqlite_sniff(project_path: String, file_path: String) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || sniff(&project_path, &file_path))
        .await
        .map_err(|e| format!("join error: {e}"))?
}

/// Tables and views of a SQLite file, with column and row counts.
#[tauri::command]
pub async fn sqlite_schema(project_path: String, file_path: String) -> Result<Schema, String> {
    let path = resolved(project_path, file_path).await?;
    schema_at(&path, COUNT_BUDGET).await
}

/// One page of a table or view the schema lists (`limit` 1…500, default 100).
#[tauri::command]
pub async fn sqlite_rows(
    project_path: String,
    file_path: String,
    table: String,
    offset: Option<u64>,
    limit: Option<u32>,
) -> Result<Rows, String> {
    let path = resolved(project_path, file_path).await?;
    rows_at(&path, &table, limit, offset, ROWS_BUDGET).await
}

#[cfg(test)]
#[path = "files_sqlite_tests.rs"]
mod tests;
