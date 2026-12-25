//! The `INSERT INTO runs` of `rerun_run` and `fetch_pr` stay in
//! step with their `.bind` calls. sqlx binds a missing value as NULL and drops an extra
//! one, so a column added or removed without its bind fails nowhere and only stores the
//! wrong data. The two are Tauri commands (no test harness for their `State`), so
//! their source is read here.

use sqlx::{Either, Executor, Statement};

/// (source, command, columns, binds): `fetch_pr` writes two columns as literals.
const INSERTS: [(&str, &str, usize, usize); 2] = [
    (include_str!("runs.rs"), "rerun_run", 12, 11),
    (include_str!("github.rs"), "fetch_pr", 12, 10),
];

/// The body of `pub async fn <name>(` in `src`, up to its closing `}` at column 0.
fn body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = src.find(&format!("pub async fn {name}(")).unwrap_or_else(|| panic!("no fn {name}"));
    let rest = &src[start..];
    &rest[..rest.find("\n}\n").unwrap_or_else(|| panic!("{name}: no end"))]
}

/// The `INSERT INTO runs` string literal of `name` and the number of `.bind(` calls
/// between it and `.execute(`.
fn insert<'a>(src: &'a str, name: &str) -> (&'a str, usize) {
    let body = body(src, name);
    let start = body.find("\"INSERT INTO runs").unwrap_or_else(|| panic!("{name}: no insert")) + 1;
    let len = body[start..].find('"').unwrap();
    let after = &body[start + len..];
    let binds = &after[..after.find(".execute(").unwrap_or_else(|| panic!("{name}: no execute"))];
    (&body[start..start + len], binds.matches(".bind(").count())
}

/// The comma-separated items inside the parenthesis that opens at `sql[open]`.
fn items(sql: &str, open: usize) -> usize {
    let (mut depth, mut count) = (0, 1);
    for c in sql[open..].chars() {
        match c {
            '(' => depth += 1,
            ')' if depth == 1 => return count,
            ')' => depth -= 1,
            ',' if depth == 1 => count += 1,
            _ => {}
        }
    }
    panic!("unclosed parenthesis in {sql}")
}

#[test]
fn each_run_insert_names_one_value_per_column_and_binds_every_placeholder() {
    for (src, name, columns, binds) in INSERTS {
        let src = src.replace("\r\n", "\n");
        let (sql, bound) = insert(&src, name);
        assert_eq!(items(sql, sql.find('(').unwrap()), columns, "{name}: columns");
        assert_eq!(items(sql, sql.find("VALUES (").unwrap() + 7), columns, "{name}: values");
        assert_eq!(sql.matches('?').count(), binds, "{name}: placeholders");
        assert_eq!(bound, binds, "{name}: .bind calls");
    }
}

#[tokio::test]
async fn each_run_insert_prepares_on_the_migrated_schema() {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for (src, name, _, binds) in INSERTS {
        let src = src.replace("\r\n", "\n");
        let (sql, _) = insert(&src, name);
        let statement = db.prepare(sql).await.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(matches!(statement.parameters(), Some(Either::Right(n)) if n == binds), "{name}: parameters");
    }
}
