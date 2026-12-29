use super::*;

/// Change the Claude account assigned to a run/session. Applies to the next
/// turn: a live sidecar runs on the account it spawned with, so it is replaced
/// (RT-04, `runs::account_switch`) — at once when idle, else when its turn ends.
#[tauri::command]
pub async fn set_run_claude_account(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
    account_id: Option<String>,
) -> Result<crate::runs::account_switch::SwitchOutcome, String> {
    set_run_claude_account_inner(db.inner(), registry.inner(), run_id, account_id).await
}

/// The body of [`set_run_claude_account`], callable without a Tauri `State`.
///
/// Split out so the Remote Control handler can reuse it: switching accounts is
/// not a plain column write — it re-resolves the runtime account and mirrors the
/// Claude transcript into that account's config dir — so the remote path must go
/// through exactly this logic rather than reimplementing it.
pub async fn set_run_claude_account_inner(
    db: &Db,
    registry: &RunRegistry,
    run_id: String,
    account_id: Option<String>,
) -> Result<crate::runs::account_switch::SwitchOutcome, String> {
    use sqlx::Row;

    let account_id = account_id.and_then(|v| {
        let v = v.trim().to_string();
        (!v.is_empty()).then_some(v)
    });

    let row = sqlx::query(
        "SELECT r.engine, r.status, r.session_id, r.transcript_path, r.project_id, r.worktree_path, r.session_cwd,
                p.path as project_path
         FROM runs r JOIN projects p ON p.id = r.project_id
         WHERE r.id = ?",
    )
    .bind(&run_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    let engine: String = row.get("engine");
    let status: String = row.get("status");
    let project_id: String = row.get("project_id");
    if engine != "claude" {
        // A session that never started takes its engine from the model picked
        // for its first message (`start_run`), so a Claude pick made after
        // switching to a Claude model is kept for that start. Nothing to mirror yet.
        if status != "fetched" {
            return Err("Only Claude runs can use Claude accounts".to_string());
        }
        effective_run_claude_account(db, &project_id, account_id.as_deref()).await?;
        sqlx::query("UPDATE runs SET claude_account_id = ? WHERE id = ?")
            .bind(account_id)
            .bind(&run_id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(crate::runs::account_switch::SwitchOutcome::Applied);
    }

    // `None` = the "Default" tier: mirror into the profile the next resume will
    // really use (project → default account), not the global `~/.claude`.
    let account = effective_run_claude_account(db, &project_id, account_id.as_deref()).await?;
    // Before the transcript is copied or the row changes.
    super::session_selection::check_account(db, &run_id, &engine, account.as_ref().map(|a| a.id.as_str())).await?;

    // The running turn is still writing its transcript under the old account,
    // so a copy now would miss its end. `resume_run` mirrors the transcript into
    // the new profile before the next turn, unless the CLI cuts the project's
    // folder name and that profile has no such folder yet (its run log says so).
    if status == "running" {
        sqlx::query("UPDATE runs SET claude_account_id = ? WHERE id = ?")
            .bind(account_id)
            .bind(&run_id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        // A sidecar kept alive between turns would take the next message on
        // the old account: replace it (RT-04).
        let account = account.as_ref().map(|a| a.id.as_str());
        return Ok(crate::runs::account_switch::apply(db, registry, &run_id, crate::runs::account_switch::Engine::Claude, account, STOP_GRACE * 2).await);
    }

    let session_id: Option<String> = row.get("session_id");
    let transcript_path: Option<String> = row.get("transcript_path");
    let project_path: String = row.get("project_path");
    let worktree_path: Option<String> = row.get("worktree_path");
    let session_cwd: Option<String> = row.get("session_cwd");
    // Copy into the folder the next resume runs in (`run_cwd`, as `resume_run` does): the CLI finds
    // the session by it, and a copy elsewhere would be left behind. A worker whose worktree is gone
    // or being removed is left to the resume, which adds it back first: a switch never re-adds a worktree.
    let worktree_gone = worktree_path.as_deref().map(Path::new).is_some_and(|w| {
        !w.is_dir() || crate::conductor::worktree_scripts::is_removing(w)
    });
    let cwd = match session_id.as_deref() {
        Some(_) if !worktree_gone => {
            // The account still applies when the folder cannot be found (e.g. the project is no
            // longer a git repository); the resume copies then, or says why it cannot.
            crate::commands::session_scope::run_cwd(&project_path, worktree_path, session_cwd, &run_id)
                .await
                .map_err(|error| tracing::warn!(event = "account_switch_mirror_skipped", run_id = %run_id, %error))
                .ok()
        }
        _ => None,
    };
    let mirrored = match (session_id.as_deref(), cwd) {
        (Some(sid), Some(cwd)) => {
            mirror_claude_transcript_for_account(
                db,
                &cwd,
                sid,
                transcript_path.as_deref(),
                account.as_ref().map(|a| a.config_dir.as_str()),
            )
            .await?
        }
        _ => None,
    };

    if let Some(path) = mirrored {
        sqlx::query(
            "UPDATE runs SET claude_account_id = ?, transcript_path = ?, transcript_synced_size = NULL WHERE id = ?",
        )
        .bind(account_id)
        .bind(path.to_string_lossy().as_ref())
        .bind(&run_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    } else {
        sqlx::query("UPDATE runs SET claude_account_id = ? WHERE id = ?")
            .bind(account_id)
            .bind(&run_id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(crate::runs::account_switch::SwitchOutcome::Applied)
}

/// Change the Codex account a run uses (`None` = the shared `~/.codex` login).
/// Like [`set_run_claude_account`], an idle live sidecar is replaced.
#[tauri::command]
pub async fn set_run_codex_account(
    db: State<'_, Db>,
    registry: State<'_, RunRegistry>,
    run_id: String,
    account_id: Option<String>,
) -> Result<crate::runs::account_switch::SwitchOutcome, String> {
    set_run_codex_account_inner(db.inner(), registry.inner(), run_id, account_id).await
}
