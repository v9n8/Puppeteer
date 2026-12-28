//! Source guard: a deferred `begin()` whose first statement reads fails at once with "database is
//! locked" when another connection commits before its first write (WAL: the upgrade from a read
//! to a write lock does not wait for the busy timeout). Such a transaction opens with
//! `begin_with("BEGIN IMMEDIATE")`; a write-first one keeps `begin()` so it holds the write lock
//! no longer than it needs.
//!
//! Heuristic by design: the first statement after `.begin().await` (or
//! `sqlx::Acquire::begin(&mut conn).await`) is the first SQL literal, or the first call that takes
//! the transaction (`(&mut tx`, `(&mut *tx`, also wrapped onto the next line). A helper that reads
//! first is only known by name: a new one belongs in [`READ_FIRST`].

use crate::test_sources::sources;
use std::path::Path;

/// Helpers whose first statement is a read.
const READ_FIRST: [&str; 5] = ["plan_delete", "plan_disable", "plan_detach", "plan_for", "upsert_chat"];

const BEGIN: &str = ".begin().await";
const ACQUIRE_BEGIN: &str = "Acquire::begin(";
const AWAIT: &str = ".await";

#[derive(Debug, PartialEq)]
enum Statement {
    /// First word of a SQL literal, upper-cased.
    Sql(String),
    /// A function called with the transaction.
    Call(String),
}

/// `file:line: why` for each deferred transaction that reads first.
fn offenders(files: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (name, text) in files {
        if is_test_file(name) {
            continue;
        }
        let text = text.replace("\r\n", "\n");
        // Inline test modules come last; cutting there keeps the line numbers right.
        let code = text.find("mod tests {").map_or(text.as_str(), |k| &text[..k]);
        for (at, opened) in begins(code) {
            let rest = &code[opened..];
            let window = rest.find(".commit()").map_or(rest, |end| &rest[..end]);
            let what = match first_statement(window, tx_name(code, at)) {
                Some(Statement::Sql(verb)) if verb == "SELECT" => "a SELECT".to_string(),
                Some(Statement::Call(f)) if READ_FIRST.contains(&f.as_str()) => format!("{f}(..)"),
                _ => continue,
            };
            let line = 1 + code[..at].matches('\n').count();
            out.push(format!(
                "{name}:{line}: this transaction reads first ({what}); open it with begin_with(\"BEGIN IMMEDIATE\") so it \
                 waits for the busy timeout instead of failing with \"database is locked\" when another writer commits \
                 between the read and the write"
            ));
        }
    }
    out
}

/// Each deferred `begin`: its offset, and the offset right after its `.await`.
fn begins(code: &str) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = code.match_indices(BEGIN).map(|(at, b)| (at, at + b.len())).collect();
    for (at, _) in code.match_indices(ACQUIRE_BEGIN) {
        if let Some(k) = code[at..].find(AWAIT) {
            out.push((at, at + k + AWAIT.len()));
        }
    }
    out.sort_unstable();
    out
}

fn is_test_file(name: &str) -> bool {
    name.ends_with("_tests.rs") || name.ends_with("/tests.rs") || name.contains("/tests/")
}

/// The name after `let mut ` on the line of the `begin()`, else `tx`.
fn tx_name(code: &str, at: usize) -> &str {
    let line_start = code[..at].rfind('\n').map_or(0, |k| k + 1);
    code[line_start..at].split("let mut ").nth(1).map(ident_prefix).filter(|s| !s.is_empty()).unwrap_or("tx")
}

fn ident_prefix(s: &str) -> &str {
    let end = s.find(|c: char| !is_ident(c)).unwrap_or(s.len());
    &s[..end]
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The earlier of the first SQL literal and the first call taking `tx`. A query built from a
/// variable has no known verb: `None`, read as fine.
fn first_statement(window: &str, tx: &str) -> Option<Statement> {
    let sql = window.find("sqlx::query").map(|at| (at, sql_verb(&window[at..]).map(Statement::Sql)));
    let call = first_tx_call(window, tx).map(|(at, f)| (at, Some(Statement::Call(f))));
    match (sql, call) {
        (Some(s), Some(c)) if c.0 < s.0 => c.1,
        (Some(s), _) => s.1,
        (None, c) => c.and_then(|c| c.1),
    }
}

/// `sqlx::query…("VERB …` (also `query_scalar`, `query_as`, a turbofish, `&format!("…`, `r#"…`).
fn sql_verb(from_query: &str) -> Option<String> {
    let args = &from_query[from_query.find('(')? + 1..];
    let args = args.trim_start();
    let args = args.strip_prefix("&format!(").map_or(args, str::trim_start);
    let args = args.strip_prefix('r').map_or(args, |raw| raw.trim_start_matches('#'));
    let verb: String = args.strip_prefix('"')?.trim_start().chars().take_while(char::is_ascii_alphabetic).collect();
    (!verb.is_empty()).then(|| verb.to_ascii_uppercase())
}

/// Offset and name of the first `name(&mut tx`, `name(&mut *tx` or `name(&mut **tx`, with any
/// whitespace after `(` (rustfmt wraps long calls).
fn first_tx_call(window: &str, tx: &str) -> Option<(usize, String)> {
    for (at, needle) in window.match_indices("&mut ") {
        let arg = window[at + needle.len()..].trim_start_matches('*');
        let Some(after) = arg.strip_prefix(tx) else { continue };
        if after.starts_with(is_ident) {
            continue;
        }
        let Some(before) = window[..at].trim_end().strip_suffix('(') else { continue };
        let start = before.rfind(|c: char| !is_ident(c)).map_or(0, |k| k + 1);
        return Some((at, before[start..].to_string()));
    }
    None
}

fn crate_sources() -> Vec<(String, String)> {
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    files
}

#[test]
fn no_deferred_transaction_reads_first() {
    let found = offenders(&crate_sources());
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The spec's mutation, in memory: one IMMEDIATE turned back into `begin()` is reported at its line.
#[test]
fn turning_one_back_into_begin_is_caught_at_its_line() {
    let name = "src/commands/mcp_impact.rs";
    let (_, text) = crate_sources().into_iter().find(|(n, _)| n == name).unwrap();
    let text = text.replace("\r\n", "\n");
    let immediate = "db.begin_with(\"BEGIN IMMEDIATE\").await";
    let at = text.find(immediate).expect("mcp_impact.rs opens its transactions with BEGIN IMMEDIATE");
    let line = 1 + text[..at].matches('\n').count();
    let mutated = text.replacen(immediate, "db.begin().await", 1);

    let found = offenders(&[(name.to_string(), mutated)]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with(&format!("{name}:{line}: this transaction reads first (plan_delete(..))")), "{}", found[0]);
}

#[test]
fn the_guard_reads_sql_calls_and_test_modules() {
    let check = |name: &str, body: &str| offenders(&[(name.to_string(), body.to_string())]).len();
    let select = "let mut tx = db.begin().await?;\nsqlx::query_scalar::<_, i64>(\"SELECT 1\").fetch_one(&mut *tx).await?;\ntx.commit().await?;";
    assert_eq!(check("src/a.rs", select), 1);
    let insert = "let mut tx = db.begin().await?;\nsqlx::query(\n  \"INSERT INTO t VALUES (1)\").execute(&mut *tx).await?;\ntx.commit().await?;\nsqlx::query(\"SELECT 1\")";
    assert_eq!(check("src/a.rs", insert), 0);
    let helper = "let mut conn = db.begin().await?;\nlet plan = plan_delete(&mut conn, id).await?;\nconn.commit().await?;";
    assert_eq!(check("src/a.rs", helper), 1);
    let wrapped = "let mut tx = db.begin().await?;\nlet plan = plan_delete(\n    &mut tx,\n    id,\n)\n.await?;";
    assert_eq!(check("src/a.rs", wrapped), 1);
    let other_helper = "let mut tx = db.begin().await?;\nput(&mut *tx, k).await?;\nplan_delete(&mut tx, id).await?;";
    assert_eq!(check("src/a.rs", other_helper), 0);
    let formatted = "let mut tx = db.begin().await?;\nsqlx::query(&format!(\"select {cols} FROM t\")).fetch_all(&mut *tx).await?;";
    assert_eq!(check("src/a.rs", formatted), 1);
    let raw = "let mut tx = db.begin().await?;\nsqlx::query(r#\"SELECT '{}'\"#).fetch_one(&mut *tx).await?;";
    assert_eq!(check("src/a.rs", raw), 1);
    let raw_write = "let mut tx = db.begin().await?;\nsqlx::query(r#\"UPDATE t SET j = '{}'\"#).execute(&mut *tx).await?;";
    assert_eq!(check("src/a.rs", raw_write), 0);
    let acquire = "let mut tx = sqlx::Acquire::begin(&mut conn).await?;\nsqlx::query(\"SELECT 1\").fetch_one(&mut *tx).await?;";
    assert_eq!(check("src/a.rs", acquire), 1);
    let acquire_write = "let mut tx = sqlx::Acquire::begin(&mut conn).await?;\nsqlx::query(\"DELETE FROM t\").execute(&mut *tx).await?;";
    assert_eq!(check("src/a.rs", acquire_write), 0);
    let variable = "let mut tx = db.begin().await?;\nsqlx::query(sql).execute(&mut *tx).await?;";
    assert_eq!(check("src/a.rs", variable), 0);
    let immediate = "let mut tx = db.begin_with(\"BEGIN IMMEDIATE\").await?;\nsqlx::query(\"SELECT 1\")";
    assert_eq!(check("src/a.rs", immediate), 0);
    assert_eq!(check("src/a.rs", &format!("fn f() {{}}\nmod tests {{\n{select}")), 0);
    assert_eq!(check("src/x_tests.rs", select), 0);
    assert_eq!(check("src/x/tests.rs", select), 0);
    assert_eq!(check("src/x/tests/y.rs", select), 0);
    assert_eq!(offenders(&[("src/a.rs".to_string(), format!("\n\n{select}"))])[0].split(':').nth(1), Some("3"));
}
