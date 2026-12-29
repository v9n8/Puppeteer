//! Source guard: a deferred `begin()` whose first statement reads fails at once with "database is
//! locked" when another connection commits before its first write (WAL: the upgrade from a read
//! to a write lock does not wait for the busy timeout). Such a transaction opens with
//! `begin_with("BEGIN IMMEDIATE")`; a write-first one keeps `begin()` so it holds the write lock
//! no longer than it needs.
//!
//! Heuristic by design: the first statement after `.begin().await` (or
//! `sqlx::Acquire::begin(&mut conn).await`) is the first SQL literal, or the first call that takes
//! the transaction (`(&mut tx`, `(&mut *tx`, also wrapped onto the next line). What a helper does
//! first is only known by name: every helper called first after a deferred `begin()` is listed in
//! [`WRITE_FIRST`] (its first statement writes) or [`READ_FIRST`] (it reads, so its caller opens
//! with BEGIN IMMEDIATE); one in neither list is reported as unclassified, and a [`WRITE_FIRST`]
//! name no deferred `begin()` calls first any more is reported as stale; a [`READ_FIRST`] name
//! no non-test file defines is reported as undefined.
//!
//! Known limits, read as fine: a query built from a variable (no known verb); a call that takes
//! the transaction as a later argument (`f(id, &mut tx`); a `begin()` that rustfmt splits across
//! lines.

use crate::test_sources::sources;
use std::path::Path;

/// Helpers whose first statement is a read.
const READ_FIRST: [&str; 4] = ["plan_delete", "plan_disable", "plan_for", "upsert_chat"];

/// Helpers whose first statement is a write (each body checked).
const WRITE_FIRST: [&str; 5] = ["clear_project_links", "insert_rows", "insert_turn_rows", "put", "save_baseline"];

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

/// `(file, line, first statement)` of every deferred transaction whose first statement is known.
fn first_statements(files: &[(String, String)]) -> Vec<(String, usize, Statement)> {
    let mut out = Vec::new();
    for (name, text) in files {
        if is_test_file(name) {
            continue;
        }
        let text = text.replace("\r\n", "\n");
        let code = before_inline_tests(&text);
        for (at, opened) in begins(code) {
            let rest = &code[opened..];
            let window = rest.find(".commit()").map_or(rest, |end| &rest[..end]);
            let Some(first) = first_statement(window, tx_name(code, at)) else { continue };
            out.push((name.clone(), 1 + code[..at].matches('\n').count(), first));
        }
    }
    out
}

/// `file:line: why` for each deferred transaction that reads first, or calls an unclassified
/// helper first.
fn offenders(files: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (name, line, first) in first_statements(files) {
        let why = match first {
            Statement::Sql(verb) if verb == "SELECT" => reads_first("a SELECT"),
            Statement::Call(f) if READ_FIRST.contains(&f.as_str()) => reads_first(&format!("{f}(..)")),
            Statement::Call(f) if !WRITE_FIRST.contains(&f.as_str()) => format!(
                "unclassified helper `{f}`: add it to WRITE_FIRST if its first statement writes, otherwise open with \
                 BEGIN IMMEDIATE and add it to READ_FIRST"
            ),
            _ => continue,
        };
        out.push(format!("{name}:{line}: {why}"));
    }
    out
}

/// [`WRITE_FIRST`] names that no deferred transaction in `files` calls first.
fn stale_write_first(files: &[(String, String)]) -> Vec<&'static str> {
    let called: Vec<String> = first_statements(files)
        .into_iter()
        .filter_map(|(_, _, first)| match first {
            Statement::Call(f) => Some(f),
            Statement::Sql(_) => None,
        })
        .collect();
    WRITE_FIRST.into_iter().filter(|w| !called.iter().any(|c| c.as_str() == *w)).collect()
}

fn reads_first(what: &str) -> String {
    format!(
        "this transaction reads first ({what}); open it with begin_with(\"BEGIN IMMEDIATE\") so it waits for the busy \
         timeout instead of failing with \"database is locked\" when another writer commits between the read and the write"
    )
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

/// Inline test modules come last; cutting there keeps the line numbers right.
fn before_inline_tests(text: &str) -> &str {
    text.find("mod tests {").map_or(text, |k| &text[..k])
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

/// [`READ_FIRST`] names with no `fn name(` in a non-test file (outside its inline `mod tests {`).
/// They are called after the opening `BEGIN IMMEDIATE`, so `first_statements` never sees them: a
/// definition is what can still be checked.
fn undefined_read_first(files: &[(String, String)]) -> Vec<&'static str> {
    READ_FIRST
        .into_iter()
        .filter(|name| {
            let def = format!("fn {name}(");
            !files.iter().any(|(file, text)| !is_test_file(file) && before_inline_tests(text).contains(&def))
        })
        .collect()
}

/// A listed name nobody calls first any more is dead weight that would hide a rename: drop it.
#[test]
fn every_write_first_helper_is_still_called_first() {
    let stale = stale_write_first(&crate_sources());
    assert!(stale.is_empty(), "WRITE_FIRST names no deferred begin() calls first any more: {}", stale.join(", "));

    let one = [("src/a.rs".to_string(), "let mut tx = db.begin().await?;\nput(&mut *tx, k).await?;".to_string())];
    assert_eq!(stale_write_first(&one), ["clear_project_links", "insert_rows", "insert_turn_rows", "save_baseline"]);
}

/// A name defined only in a test file (as `plan_detach` once was) does not guard any real helper.
#[test]
fn every_read_first_helper_is_defined_outside_tests() {
    let missing = undefined_read_first(&crate_sources());
    assert!(missing.is_empty(), "READ_FIRST names no non-test file defines: {}", missing.join(", "));

    let defs = |name: &str| format!("async fn {name}(conn: &mut SqliteConnection) {{}}");
    let real = READ_FIRST.map(|n| (format!("src/{n}.rs"), defs(n)));
    assert!(undefined_read_first(&real).is_empty());
    let in_test = READ_FIRST.map(|n| (format!("src/{n}/tests.rs"), defs(n)));
    assert_eq!(undefined_read_first(&in_test), READ_FIRST);
    let inline = READ_FIRST.map(|n| (format!("src/{n}.rs"), format!("fn f() {{}}\nmod tests {{\n{}\n}}", defs(n))));
    assert_eq!(undefined_read_first(&inline), READ_FIRST);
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
    let write_helper = "let mut tx = db.begin().await?;\nsave_baseline(&mut tx, id, &b).await?;\ntx.commit().await?;";
    assert_eq!(check("src/a.rs", write_helper), 0);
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

/// A helper in neither list is not known to write first: it is named, not skipped.
#[test]
fn a_helper_in_neither_list_is_reported_as_unclassified() {
    let body = "let mut tx = db.begin().await?;\nload_state(&mut tx).await?;\ntx.commit().await?;";
    let found = offenders(&[("src/a.rs".to_string(), body.to_string())]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("src/a.rs:1: unclassified helper `load_state`: add it to WRITE_FIRST"), "{}", found[0]);
    assert!(found[0].contains("BEGIN IMMEDIATE") && found[0].contains("READ_FIRST"), "{}", found[0]);
}
