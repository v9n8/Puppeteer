//! One `run_usage` row out of a `result` stream event, split from its INSERT so the
//! INSERT can run on any connection: the pool for a live turn, a transaction for a
//! transcript rebuild that has to replace the old rows atomically.

use serde_json::Value;
use sqlx::SqliteConnection;

/// One `run_usage` row as a `result` event gives it, cost not yet settled.
pub(crate) struct UsageRow {
    pub input: i64,
    pub output: i64,
    pub cache_creation: i64,
    pub cache_read: i64,
    pub total: i64,
    /// The event's `model` (codex sets it), else the model captured from `system.init`.
    pub model: Option<String>,
    /// Cost estimated from the token counts.
    pub estimate: f64,
    /// The SDK's `total_cost_usd` (Claude): a session running total.
    pub reported: Option<f64>,
    pub num_turns: Option<i64>,
    pub duration_ms: Option<i64>,
}

/// `None` unless `value` is a `result` event.
pub(crate) fn usage_row(value: &Value, model: Option<&str>) -> Option<UsageRow> {
    if value.get("type").and_then(|v| v.as_str()) != Some("result") {
        return None;
    }
    let usage = value.get("usage");
    let tok = |k: &str| -> i64 { usage.and_then(|u| u.get(k)).and_then(|v| v.as_i64()).unwrap_or(0) };
    let input = tok("input_tokens");
    let output = tok("output_tokens");
    let cache_creation = tok("cache_creation_input_tokens");
    let cache_read = tok("cache_read_input_tokens");
    let model = value
        .get("model")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| model.map(str::to_string));
    let estimate = crate::runs::pricing::estimate_cost(
        model.as_deref().unwrap_or(""),
        input,
        output,
        crate::runs::pricing::CacheWrites::from_usage(usage),
        cache_read,
    );
    Some(UsageRow {
        input,
        output,
        cache_creation,
        cache_read,
        total: input + output + cache_creation + cache_read,
        model,
        estimate,
        reported: value.get("total_cost_usd").and_then(|v| v.as_f64()),
        num_turns: value.get("num_turns").and_then(|v| v.as_i64()),
        duration_ms: value.get("duration_ms").and_then(|v| v.as_i64()),
    })
}

/// Who the row belongs to and when it happened.
pub(crate) struct RowOwner<'a> {
    pub run_id: &'a str,
    pub project_id: &'a str,
    pub project_name: &'a str,
    pub engine: &'a str,
    pub created_at: &'a str,
}

/// Write `row` with its settled `cost` (`estimated` = 1 when it is an estimate).
pub(crate) async fn insert_row(
    conn: &mut SqliteConnection,
    owner: &RowOwner<'_>,
    row: &UsageRow,
    cost: f64,
    estimated: i64,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO run_usage (
            id, run_id, project_id, project_name, engine, model,
            input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens,
            total_tokens, cost_usd, cost_cumulative_usd, cost_estimated, num_turns, duration_ms,
            created_at, deleted_run
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(owner.run_id)
    .bind(owner.project_id)
    .bind(owner.project_name)
    .bind(owner.engine)
    .bind(row.model.as_deref())
    .bind(row.input)
    .bind(row.output)
    .bind(row.cache_creation)
    .bind(row.cache_read)
    .bind(row.total)
    .bind(cost)
    .bind(row.reported)
    .bind(estimated)
    .bind(row.num_turns)
    .bind(row.duration_ms)
    .bind(owner.created_at)
    .execute(conn)
    .await?;
    Ok(())
}
