use super::*;
use sha2::{Digest, Sha256};
use sqlx::sqlite::SqliteJournalMode;

/// A fresh dir under the system temp dir (an allowed viewer root on every OS), canonical.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        Dir::named(&format!("puppeteer-sqlite-{}", uuid::Uuid::new_v4()))
    }

    fn named(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir.canonicalize().unwrap())
    }

    fn root(&self) -> String {
        self.0.to_str().unwrap().to_string()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A read-write connection that creates `path` (the "other app" writing the database).
async fn writer(path: &Path, mode: SqliteJournalMode) -> SqliteConnection {
    let opts = SqliteConnectOptions::new().filename(path).create_if_missing(true).journal_mode(mode);
    SqliteConnection::connect_with(&opts).await.unwrap()
}

async fn exec(conn: &mut SqliteConnection, sql: &str) {
    sqlx::raw_sql(sql).execute(&mut *conn).await.unwrap();
}

/// A closed database built by `sql` (rollback journal unless `sql` says otherwise).
async fn make_db(path: &Path, sql: &str) {
    let mut w = writer(path, SqliteJournalMode::Delete).await;
    exec(&mut w, sql).await;
    w.close().await.unwrap();
}

fn sha(path: &Path) -> String {
    hex::encode(Sha256::digest(std::fs::read(path).unwrap()))
}

fn names(schema: &Schema) -> Vec<&str> {
    schema.tables.iter().map(|t| t.name.as_str()).collect()
}

fn texts(rows: &Rows) -> Vec<String> {
    rows.rows
        .iter()
        .map(|r| match &r[0] {
            Cell::Text { v, .. } => v.clone(),
            Cell::Int { v } => v.clone(),
            other => format!("{other:?}"),
        })
        .collect()
}

async fn schema(dir: &Dir, file: &str) -> Result<Schema, String> {
    sqlite_schema(dir.root(), file.to_string()).await
}

async fn rows(dir: &Dir, file: &str, table: &str, offset: Option<u64>, limit: Option<u32>) -> Result<Rows, String> {
    sqlite_rows(dir.root(), file.to_string(), table.to_string(), offset, limit).await
}

fn side_files(db: &Path) -> Vec<bool> {
    ["-wal", "-shm", "-journal"].iter().map(|s| side_file(db, s).exists()).collect()
}

// ── Pure ──────────────────────────────────────────────────────────────────────

#[test]
fn quote_wraps_and_doubles_quotes() {
    assert_eq!(quote("plain"), "\"plain\"");
    assert_eq!(quote("we\"ird table"), "\"we\"\"ird table\"");
    assert_eq!(quote("a; DROP TABLE y"), "\"a; DROP TABLE y\"");
    assert_eq!(quote("テーブル"), "\"テーブル\"");
    assert_eq!(quote("\"\""), "\"\"\"\"\"\"");
}

#[test]
fn side_file_appends_suffix() {
    let db = Path::new("dir").join("a b#%.db");
    assert_eq!(side_file(&db, "-wal"), Path::new("dir").join("a b#%.db-wal"));
    assert_eq!(side_file(&db, "-shm").file_name().unwrap(), "a b#%.db-shm");
}

#[test]
fn page_is_clamped() {
    assert_eq!(clamp_page(Some(0), None), (1, 0));
    assert_eq!(clamp_page(Some(9_999), Some(7)), (500, 7));
    assert_eq!(clamp_page(None, None), (100, 0));
    assert_eq!(clamp_page(Some(250), Some(u64::MAX)), (250, i64::MAX));
}

fn header(journal: u8) -> Vec<u8> {
    let mut head = MAGIC.to_vec();
    head.resize(HEAD, 0);
    head[18] = journal;
    head[19] = journal;
    head
}

#[test]
fn open_plan_picks_immutable_only_for_wal_without_wal_file() {
    assert_eq!(open_plan(&header(1), false), Ok(Plan::ReadOnly));
    assert_eq!(open_plan(&header(1), true), Ok(Plan::ReadOnly));
    assert_eq!(open_plan(&header(2), true), Ok(Plan::ReadOnly));
    assert_eq!(open_plan(&header(2), false), Ok(Plan::Immutable));
    // One of the two bytes alone is not WAL.
    let mut half = header(1);
    half[18] = 2;
    assert_eq!(open_plan(&half, false), Ok(Plan::ReadOnly));
    assert_eq!(open_plan(&header(2)[..50], false), Err(NOT_SQLITE.to_string()));
    assert_eq!(open_plan(&[b'x'; HEAD], false), Err(NOT_SQLITE.to_string()));
}

#[test]
fn text_is_cut_by_characters_and_kept_lossy() {
    assert_eq!(cut_text("あ".repeat(TEXT_MAX).as_bytes()), ("あ".repeat(TEXT_MAX), false));
    assert_eq!(cut_text("あ".repeat(TEXT_MAX + 1).as_bytes()), ("あ".repeat(TEXT_MAX), true));
    assert_eq!(cut_text(b"\xffA"), ("\u{fffd}A".to_string(), false));
}

#[test]
fn open_options_set_no_writing_pragma() {
    let src = include_str!("files_sqlite.rs").replace("\r\n", "\n");
    let start = src.find("fn open_options(").unwrap();
    let body = &src[start..start + src[start..].find("\n}\n").unwrap()];
    for banned in ["journal_mode(", "synchronous(", ".pragma(", "file:", "create_if_missing(true)", "read_only(false)"] {
        assert!(!body.contains(banned), "open_options must not use {banned}");
    }
    assert!(body.contains(".read_only(true)") && body.contains(".filename(path)"));
    // sqlx sends no journal_mode unless asked and no PRAGMA optimize on close: the options say so.
    let opts = open_options(Path::new("x.db"), Plan::ReadOnly);
    assert_eq!(opts.get_filename(), Path::new("x.db"));
}

// ── WAL, hashes, side files ───────────────────────────────────────────────────

#[tokio::test]
async fn read_only_database_reads_uncheckpointed_wal() {
    let dir = Dir::new();
    let db = dir.path("live.db");
    let mut w = writer(&db, SqliteJournalMode::Wal).await;
    exec(&mut w, "PRAGMA wal_autocheckpoint = 0; CREATE TABLE t (x TEXT); INSERT INTO t VALUES ('old');").await;
    exec(&mut w, "INSERT INTO t VALUES ('new, only in the wal')").await;
    assert!(side_file(&db, "-wal").exists());
    let s = schema(&dir, "live.db").await.unwrap();
    assert_eq!(s.tables[0].rows, Some(2));
    let r = rows(&dir, "live.db", "t", None, None).await.unwrap();
    assert_eq!(texts(&r), ["old", "new, only in the wal"]);
    w.close().await.unwrap();
}

#[tokio::test]
async fn reading_leaves_db_and_wal_bytes_unchanged() {
    let dir = Dir::new();
    let db = dir.path("live.db");
    let mut w = writer(&db, SqliteJournalMode::Wal).await;
    exec(&mut w, "PRAGMA wal_autocheckpoint = 0; CREATE TABLE t (x); INSERT INTO t VALUES (1), (2);").await;
    let wal = side_file(&db, "-wal");
    let before = (sha(&db), sha(&wal));
    schema(&dir, "live.db").await.unwrap();
    rows(&dir, "live.db", "t", Some(1), Some(5)).await.unwrap();
    assert_eq!((sha(&db), sha(&wal)), before);
    w.close().await.unwrap();
}

#[tokio::test]
async fn a_checkpointed_wal_database_opens_without_creating_side_files() {
    let dir = Dir::new();
    let db = dir.path("done.db");
    let mut w = writer(&db, SqliteJournalMode::Wal).await;
    exec(&mut w, "CREATE TABLE t (x); INSERT INTO t VALUES ('kept');").await;
    w.close().await.unwrap();
    for s in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(side_file(&db, s));
    }
    assert_eq!(open_plan(&read_head(&db).unwrap(), false), Ok(Plan::Immutable), "still a WAL database");
    assert_eq!(names(&schema(&dir, "done.db").await.unwrap()), ["t"]);
    assert_eq!(texts(&rows(&dir, "done.db", "t", None, None).await.unwrap()), ["kept"]);
    assert_eq!(side_files(&db), [false, false, false]);
}

/// A WAL database with no `-wal` / `-shm` left: what the immutable plan opens.
async fn checkpointed_wal_db(db: &Path) {
    let mut w = writer(db, SqliteJournalMode::Wal).await;
    exec(&mut w, "CREATE TABLE t (x); INSERT INTO t VALUES ('old');").await;
    w.close().await.unwrap();
    for s in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(side_file(db, s));
    }
    assert_eq!(open_plan(&read_head(db).unwrap(), false), Ok(Plan::Immutable));
}

#[tokio::test]
async fn a_writer_that_comes_in_during_an_immutable_read_is_read_again() {
    let dir = Dir::new();
    let db = dir.path("race.db");
    checkpointed_wal_db(&db).await;
    let mut late: Option<SqliteConnection> = None;
    let mut reads = 0;
    let out = read_stable!(&db, conn => async {
        reads += 1;
        if late.is_none() {
            // Another app opens the file right after the `-wal` check and writes a row the immutable read cannot see.
            let mut w = writer(&db, SqliteJournalMode::Wal).await;
            exec(&mut w, "PRAGMA wal_autocheckpoint = 0; INSERT INTO t VALUES ('new');").await;
            late = Some(w);
        }
        rows_with(conn, "t", None, None, ROWS_BUDGET).await
    })
    .unwrap();
    assert_eq!(texts(&out), ["old", "new"]);
    assert_eq!(reads, 2);
    late.unwrap().close().await.unwrap();
}

#[tokio::test]
async fn a_file_that_keeps_changing_under_immutable_reads_is_reported() {
    let dir = Dir::new();
    let db = dir.path("moving.db");
    checkpointed_wal_db(&db).await;
    let mut reads = 0u64;
    let err = read_stable!(&db, conn => async {
        reads += 1;
        let file = std::fs::File::options().write(true).open(&db).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(60 * reads)).unwrap();
        rows_with(conn, "t", None, None, ROWS_BUDGET).await
    })
    .unwrap_err();
    assert_eq!(err, "file_changed");
    assert_eq!(reads, 2);
    // A file left alone reads once.
    let mut calm = 0;
    read_stable!(&db, conn => async {
        calm += 1;
        rows_with(conn, "t", None, None, ROWS_BUDGET).await
    })
    .unwrap();
    assert_eq!(calm, 1);
}

#[tokio::test]
async fn a_missing_file_is_refused_and_not_created() {
    let dir = Dir::new();
    assert!(schema(&dir, "missing.db").await.unwrap_err().starts_with("File not found"));
    let missing = dir.path("missing.db");
    let opened: Result<(), String> = read_stable!(&missing, _conn => async { Ok(()) });
    assert!(opened.is_err());
    // The options alone, past the header check: still no file.
    assert!(SqliteConnection::connect_with(&open_options(&missing, Plan::ReadOnly)).await.is_err());
    assert!(!missing.exists());
    assert_eq!(side_files(&missing), [false, false, false]);
}

#[tokio::test]
async fn a_text_file_named_db_is_not_sqlite() {
    let dir = Dir::new();
    let fake = dir.path("fake.db");
    std::fs::write(&fake, "just some text, long enough to fill a header ".repeat(4)).unwrap();
    assert_eq!(schema(&dir, "fake.db").await.unwrap_err(), NOT_SQLITE);
    assert_eq!(rows(&dir, "fake.db", "t", None, None).await.unwrap_err(), NOT_SQLITE);
    std::fs::write(dir.path("tiny.db"), b"SQL").unwrap();
    assert_eq!(schema(&dir, "tiny.db").await.unwrap_err(), NOT_SQLITE);
    assert_eq!(side_files(&fake), [false, false, false]);
}

#[tokio::test]
async fn sniff_reads_only_the_magic() {
    let dir = Dir::new();
    make_db(&dir.path("data"), "CREATE TABLE t (x);").await;
    std::fs::write(dir.path("fake.db"), "not a database at all").unwrap();
    std::fs::write(dir.path("tiny"), b"SQL").unwrap();
    assert_eq!(sqlite_sniff(dir.root(), "data".into()).await, Ok(true));
    assert_eq!(sqlite_sniff(dir.root(), "fake.db".into()).await, Ok(false));
    assert_eq!(sqlite_sniff(dir.root(), "tiny".into()).await, Ok(false));
}

#[tokio::test]
async fn a_directory_is_refused() {
    let dir = Dir::new();
    std::fs::create_dir(dir.path("x.db")).unwrap();
    assert!(schema(&dir, "x.db").await.unwrap_err().contains("is a directory"));
    assert!(sqlite_sniff(dir.root(), "x.db".into()).await.unwrap_err().contains("is a directory"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_out_of_the_roots_is_refused() {
    let dir = Dir::new();
    std::os::unix::fs::symlink("/etc/hosts", dir.path("evil.db")).unwrap();
    for err in [
        schema(&dir, "evil.db").await.unwrap_err(),
        rows(&dir, "evil.db", "t", None, None).await.unwrap_err(),
        sqlite_sniff(dir.root(), "evil.db".into()).await.unwrap_err(),
    ] {
        assert_eq!(err, "Refusing to read a file outside the project");
    }
}

// ── Names, paging, cells ──────────────────────────────────────────────────────

#[tokio::test]
async fn odd_table_and_column_names_read_back() {
    let dir = Dir::new();
    make_db(&dir.path("odd.db"), "CREATE TABLE \"we\"\"ird table\" (\"列 名\" TEXT, \"a;b\"); INSERT INTO \"we\"\"ird table\" VALUES ('あ', 1);").await;
    let s = schema(&dir, "odd.db").await.unwrap();
    assert_eq!(names(&s), ["we\"ird table"]);
    assert_eq!((s.tables[0].columns, s.tables[0].rows), (2, Some(1)));
    let r = rows(&dir, "odd.db", "we\"ird table", None, None).await.unwrap();
    assert_eq!(r.columns, ["列 名", "a;b"]);
    assert_eq!(r.rows, [[Cell::Text { v: "あ".into(), cut: false }, Cell::Int { v: "1".into() }]]);
}

#[tokio::test]
async fn an_unknown_table_is_refused() {
    let dir = Dir::new();
    make_db(&dir.path("a.db"), "CREATE TABLE x (v); CREATE TABLE y (v); INSERT INTO y VALUES (1);").await;
    for table in ["x; DROP TABLE y", "sqlite_master", "sqlite_schema", "X", "nope"] {
        assert_eq!(rows(&dir, "a.db", table, None, None).await.unwrap_err(), UNKNOWN_TABLE, "{table}");
    }
    let s = schema(&dir, "a.db").await.unwrap();
    assert_eq!(names(&s), ["x", "y"]);
    assert_eq!(s.tables[1].rows, Some(1));
}

#[tokio::test]
async fn rows_follow_rowid_and_views_still_read() {
    let dir = Dir::new();
    make_db(
        &dir.path("o.db"),
        "CREATE TABLE t (x TEXT); CREATE INDEX t_x ON t (x);
         INSERT INTO t (rowid, x) VALUES (3, 'a'), (1, 'c'), (2, 'b');
         CREATE TABLE w (k PRIMARY KEY, v) WITHOUT ROWID; INSERT INTO w VALUES ('k2', 2), ('k1', 1);
         CREATE VIEW v AS SELECT x FROM t WHERE x <> 'b';",
    )
    .await;
    assert_eq!(texts(&rows(&dir, "o.db", "t", None, None).await.unwrap()), ["c", "b", "a"]);
    assert_eq!(texts(&rows(&dir, "o.db", "w", None, None).await.unwrap()), ["k1", "k2"]);
    assert_eq!(rows(&dir, "o.db", "v", None, None).await.unwrap().rows.len(), 2);
    let s = schema(&dir, "o.db").await.unwrap();
    let kinds: Vec<(&str, &str)> = s.tables.iter().map(|t| (t.name.as_str(), t.kind.as_str())).collect();
    assert_eq!(kinds, [("t", "table"), ("v", "view"), ("w", "table")]);
}

#[test]
fn rowid_name_skips_names_columns_took() {
    let cols = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    assert_eq!(rowid_name(&cols(&["a", "b"])), Some("rowid"));
    assert_eq!(rowid_name(&cols(&["ROWID", "b"])), Some("_rowid_"));
    assert_eq!(rowid_name(&cols(&["rowid", "_rowid_"])), Some("oid"));
    assert_eq!(rowid_name(&cols(&["rowid", "_ROWID_", "Oid"])), None);
}

#[tokio::test]
async fn a_column_named_rowid_does_not_change_the_order() {
    let dir = Dir::new();
    make_db(&dir.path("r.db"), "CREATE TABLE t (rowid TEXT, x); INSERT INTO t (_rowid_, rowid, x) VALUES (1, 'b', 1), (2, 'a', 2), (3, 'a', 3);").await;
    let r = rows(&dir, "r.db", "t", None, None).await.unwrap();
    assert_eq!(r.columns, ["rowid", "x"]);
    let xs: Vec<&Cell> = r.rows.iter().map(|row| &row[1]).collect();
    assert_eq!(xs, [&Cell::Int { v: "1".into() }, &Cell::Int { v: "2".into() }, &Cell::Int { v: "3".into() }]);
}

#[tokio::test]
async fn generated_columns_are_read() {
    let dir = Dir::new();
    make_db(
        &dir.path("g.db"),
        "CREATE TABLE g (a, b AS (a * 2), c TEXT GENERATED ALWAYS AS (a || 'x') STORED); INSERT INTO g (a) VALUES (2);",
    )
    .await;
    let s = schema(&dir, "g.db").await.unwrap();
    assert_eq!(s.tables[0].columns, 3);
    let r = rows(&dir, "g.db", "g", None, None).await.unwrap();
    assert_eq!(r.columns, ["a", "b", "c"]);
    assert_eq!(r.rows, [[Cell::Int { v: "2".into() }, Cell::Int { v: "4".into() }, Cell::Text { v: "2x".into(), cut: false }]]);
}

#[tokio::test]
async fn a_virtual_table_counts_the_columns_the_grid_shows() {
    let dir = Dir::new();
    make_db(&dir.path("fts.db"), "CREATE VIRTUAL TABLE d USING fts5(title, body); INSERT INTO d VALUES ('t', 'b');").await;
    let s = schema(&dir, "fts.db").await.unwrap();
    // FTS5's shadow tables (d_data, d_idx…) are not listed; its hidden columns (d, rank) are not counted.
    let entries: Vec<(&str, &str, i64)> = s.tables.iter().map(|t| (t.name.as_str(), t.kind.as_str(), t.columns)).collect();
    assert_eq!(entries, [("d", "virtual", 2)]);
    let r = rows(&dir, "fts.db", "d", None, None).await.unwrap();
    assert_eq!(r.columns, ["title", "body"]);
    assert_eq!(r.rows, [[Cell::Text { v: "t".into(), cut: false }, Cell::Text { v: "b".into(), cut: false }]]);
}

#[tokio::test]
async fn paging_reports_has_more() {
    let dir = Dir::new();
    make_db(
        &dir.path("p.db"),
        "CREATE TABLE t (n); WITH RECURSIVE r(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM r WHERE i < 250) INSERT INTO t SELECT i FROM r;",
    )
    .await;
    let first = rows(&dir, "p.db", "t", None, None).await.unwrap();
    assert_eq!((first.rows.len(), first.has_more), (100, true));
    assert_eq!(texts(&first)[0], "1");
    let last = rows(&dir, "p.db", "t", Some(200), Some(100)).await.unwrap();
    assert_eq!((last.rows.len(), last.has_more), (50, false));
    assert_eq!(texts(&last)[0], "201");
    let exact = rows(&dir, "p.db", "t", Some(150), Some(100)).await.unwrap();
    assert_eq!((exact.rows.len(), exact.has_more), (100, false));
    assert_eq!(rows(&dir, "p.db", "t", None, Some(9_999)).await.unwrap().rows.len(), 250);
}

#[tokio::test]
async fn cells_keep_null_cut_text_and_blob_size() {
    let dir = Dir::new();
    let db = dir.path("c.db");
    make_db(
        &db,
        "CREATE TABLE t (c);
         INSERT INTO t (rowid, c) VALUES (1, NULL), (2, ''), (3, replace(hex(zeroblob(1500)), '00', 'あ')),
           (4, x'010203'), (5, 9007199254740993), (6, CAST(x'ff41' AS TEXT)), (7, 1.5), (8, 1e999), (9, 1.0), (11, 1);",
    )
    .await;
    // Bound, not a SQL literal: the bundled SQLite 3.46 parses the text `1e-300` one ulp low on targets
    // without an 80-bit long double (sqlite3AtoF's Dekker path), and this test is about showing the
    // stored double, not SQLite's parser.
    let mut w = writer(&db, SqliteJournalMode::Delete).await;
    sqlx::query("INSERT INTO t (rowid, c) VALUES (10, ?)").bind(1e-300_f64).execute(&mut w).await.unwrap();
    w.close().await.unwrap();
    let r = rows(&dir, "c.db", "t", None, None).await.unwrap();
    let cells: Vec<&Cell> = r.rows.iter().map(|row| &row[0]).collect();
    assert_eq!(
        cells,
        [
            &Cell::Null,
            &Cell::Text { v: String::new(), cut: false },
            &Cell::Text { v: "あ".repeat(TEXT_MAX), cut: true },
            &Cell::Blob { n: 3 },
            &Cell::Int { v: "9007199254740993".into() },
            &Cell::Text { v: "\u{fffd}A".into(), cut: false },
            &Cell::Real { v: "1.5".into() },
            &Cell::Real { v: "inf".into() },
            &Cell::Real { v: "1.0".into() },
            &Cell::Real { v: "1e-300".into() },
            &Cell::Int { v: "1".into() },
        ]
    );
    let json = serde_json::to_value(&r).unwrap();
    assert_eq!(json["rows"][0][0], serde_json::json!({ "t": "null" }));
    assert_eq!(json["rows"][3][0], serde_json::json!({ "t": "blob", "n": 3 }));
    assert_eq!(json["hasMore"], false);
    assert_eq!(json["columnsCut"], false);
}

#[tokio::test]
async fn a_reply_stops_at_the_byte_cap() {
    let dir = Dir::new();
    // 500 rows of 4 × 1 000 'あ' (3 000 bytes each): about 6 MB, over the 4 MiB cap.
    make_db(
        &dir.path("big.db"),
        "CREATE TABLE t (a, b, c, d);
         WITH RECURSIVE r(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM r WHERE i < 500),
           s(v) AS (SELECT replace(hex(zeroblob(1000)), '00', 'あ'))
         INSERT INTO t SELECT v, v, v, v FROM r, s;",
    )
    .await;
    let r = rows(&dir, "big.db", "t", None, Some(500)).await.unwrap();
    assert!(!r.rows.is_empty() && r.rows.len() < 500, "{} rows", r.rows.len());
    assert!(r.has_more);
}

// ── Time budgets, locks, handles ──────────────────────────────────────────────

const SLOW_VIEWS: &str = "CREATE TABLE a_small (x); INSERT INTO a_small VALUES (1), (2);
     CREATE VIEW slow AS WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM r WHERE x < 100000000) SELECT x FROM r;
     CREATE VIEW slow_sorted AS SELECT x FROM slow ORDER BY x DESC;";

#[tokio::test]
async fn a_slow_count_gives_up() {
    let dir = Dir::new();
    let db = dir.path("slow.db");
    make_db(&db, SLOW_VIEWS).await;
    let started = Instant::now();
    let s = schema_at(&db, Duration::from_millis(200)).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    let counts: Vec<(&str, Option<i64>)> = s.tables.iter().map(|t| (t.name.as_str(), t.rows)).collect();
    assert_eq!(counts, [("a_small", Some(2)), ("slow", None), ("slow_sorted", None)]);
}

#[tokio::test]
async fn slow_rows_time_out() {
    let dir = Dir::new();
    let db = dir.path("slow.db");
    make_db(&db, SLOW_VIEWS).await;
    let started = Instant::now();
    assert_eq!(rows_at(&db, "slow_sorted", None, None, Duration::from_millis(200)).await.unwrap_err(), TIMEOUT);
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    // The budget is per call: a fast page of the same file still reads.
    assert_eq!(rows_at(&db, "a_small", None, None, Duration::from_millis(200)).await.unwrap().rows.len(), 2);
}

#[tokio::test]
async fn an_exclusive_lock_fails_fast() {
    let dir = Dir::new();
    let db = dir.path("locked.db");
    let mut holder = writer(&db, SqliteJournalMode::Delete).await;
    exec(&mut holder, "CREATE TABLE t (x);").await;
    exec(&mut holder, "BEGIN EXCLUSIVE; INSERT INTO t VALUES (1);").await;
    let started = Instant::now();
    let err = schema(&dir, "locked.db").await.unwrap_err();
    assert!(err.starts_with("open_failed: ") && err.contains("locked"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
    exec(&mut holder, "ROLLBACK;").await;
    holder.close().await.unwrap();
}

#[tokio::test]
async fn the_file_can_be_renamed_after_a_call() {
    let dir = Dir::new();
    let db = dir.path("keep.db");
    make_db(&db, "CREATE TABLE t (x); INSERT INTO t VALUES (1);").await;
    schema(&dir, "keep.db").await.unwrap();
    rows(&dir, "keep.db", "t", None, None).await.unwrap();
    // On Windows a handle still open would make both fail.
    std::fs::rename(&db, dir.path("moved.db")).unwrap();
    std::fs::remove_file(dir.path("moved.db")).unwrap();
}

// ── Paths ─────────────────────────────────────────────────────────────────────

/// One live WAL copy (read-only plan) and one checkpointed copy (immutable plan) of a one-table DB in `dir`.
async fn both_plans_open(dir: &Dir, file: &str) {
    let live = dir.path(&format!("live {file}"));
    let mut w = writer(&live, SqliteJournalMode::Wal).await;
    exec(&mut w, "CREATE TABLE \"表\" (x); INSERT INTO \"表\" VALUES (1);").await;
    let done = dir.path(file);
    let mut d = writer(&done, SqliteJournalMode::Wal).await;
    exec(&mut d, "CREATE TABLE \"表\" (x); INSERT INTO \"表\" VALUES (1);").await;
    d.close().await.unwrap();
    for s in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(side_file(&done, s));
    }
    for (path, plan) in [(&live, Plan::ReadOnly), (&done, Plan::Immutable)] {
        let head = read_head(path).unwrap();
        assert_eq!(open_plan(&head, side_file(path, "-wal").exists()), Ok(plan));
        let name = path.file_name().unwrap().to_str().unwrap();
        assert_eq!(names(&schema(dir, name).await.unwrap()), ["表"], "{plan:?}");
        assert_eq!(rows(dir, name, "表", None, None).await.unwrap().rows.len(), 1, "{plan:?}");
        // Absolute paths too, as links in the chat give them.
        assert!(schema(dir, path.to_str().unwrap()).await.is_ok(), "{plan:?} absolute");
    }
    w.close().await.unwrap();
}

#[tokio::test]
async fn odd_paths_open_in_both_plans() {
    let dir = Dir::named(&format!("puppeteer-sqlite a b #%;'日本 {}", uuid::Uuid::new_v4()));
    both_plans_open(&dir, "テスト #1 %20.db").await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_question_mark_in_the_name_opens() {
    let dir = Dir::named(&format!("puppeteer-sqlite ?x=1 {}", uuid::Uuid::new_v4()));
    both_plans_open(&dir, "what?mode=rw&immutable=0.db").await;
}

#[test]
fn sqlite_commands_are_local_and_registered() {
    let handlers = include_str!("../handlers.rs");
    for cmd in ["sqlite_sniff", "sqlite_schema", "sqlite_rows"] {
        assert!(handlers.contains(&format!("commands::files::sqlite::{cmd},")), "{cmd} registered");
        for remote in [include_str!("../remote/handler.rs"), include_str!("../remote/command.rs")] {
            assert!(!remote.contains(cmd), "{cmd} is local only");
        }
    }
}
