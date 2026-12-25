//! The job's DB writers for a fetched thread: messages + file rows, users,
//! channels, the token's identity, and the derived title / transcript.

use super::api::AuthInfo;
use super::fetched::{ts_key, FetchedThread, FetchedUser, LateSteps};
use super::files::{self, RemoteFile};
use super::job::{Fail, Job};
use super::mrkdwn::{self, Names, TextMessage};
use super::store::{self, DEFAULT_TITLE};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const TITLE_MAX_CHARS: usize = 120;
const USER_CACHE_MAX_AGE_DAYS: i64 = 7;

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// `(ts, user_id, bot_id, author_name, text_raw, text_vi)`
type MessageTextRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
);

impl Job<'_> {
    /// Write messages, file rows and thread metadata in one transaction.
    /// Returns the thread's remote files (unique, message order).
    /// `import`: a handed-over thread (`telegram::source`) is marked stored
    /// (`fetched_at`) in the same transaction, unless a newer one already waits.
    pub(super) async fn upsert_messages(
        &mut self,
        fetched: &FetchedThread,
        legacy: bool,
        import: bool,
    ) -> Result<Vec<RemoteFile>, Fail> {
        let (msgs, link) = (&fetched.messages, &fetched.link);
        let now = chrono::Utc::now().to_rfc3339();
        // IMMEDIATE: it reads before it writes, and a deferred BEGIN fails at once when another writer holds the lock.
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;

        // Files first: messages reference slack_files.id.
        let remote_files = fetched.unique_files();
        let seen: HashSet<&str> = remote_files
            .iter()
            .map(|f| f.slack_file_id.as_str())
            .collect();
        let existing_files: Vec<(String, String, Option<i64>)> = sqlx::query_as(
            "SELECT id, slack_file_id, remote_updated FROM slack_files \
             WHERE thread_id = ? AND slack_file_id IS NOT NULL",
        )
        .bind(&self.id)
        .fetch_all(&mut *tx)
        .await?;
        let existing_by_sid: HashMap<&str, (&str, Option<i64>)> = existing_files
            .iter()
            .map(|(id, sid, up)| (sid.as_str(), (id.as_str(), *up)))
            .collect();
        let mut file_row_ids: HashMap<String, String> = HashMap::new();
        for f in &remote_files {
            match existing_by_sid.get(f.slack_file_id.as_str()) {
                Some((row_id, updated)) => {
                    sqlx::query(
                        "UPDATE slack_files SET message_ts = ?, name = ?, title = ?, mime = ?, \
                         filetype = ?, size = ?, permalink = ?, width = ?, height = ?, \
                         download_status = CASE WHEN ? THEN 'pending' ELSE download_status END, \
                         remote_updated = ? WHERE id = ?",
                    )
                    .bind(&f.message_ts)
                    .bind(&f.name)
                    .bind(&f.title)
                    .bind(&f.mime)
                    .bind(&f.filetype)
                    .bind(f.size)
                    .bind(&f.permalink)
                    .bind(f.width)
                    .bind(f.height)
                    .bind(*updated != f.remote_updated)
                    .bind(f.remote_updated)
                    .bind(row_id)
                    .execute(&mut *tx)
                    .await?;
                    file_row_ids.insert(f.slack_file_id.clone(), row_id.to_string());
                }
                None => {
                    let row_id = Uuid::new_v4().to_string();
                    sqlx::query(
                        "INSERT INTO slack_files (id, thread_id, slack_file_id, message_ts, name, \
                         title, mime, filetype, size, remote_updated, permalink, width, height, \
                         download_status, created_at) \
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?)",
                    )
                    .bind(&row_id)
                    .bind(&self.id)
                    .bind(&f.slack_file_id)
                    .bind(&f.message_ts)
                    .bind(&f.name)
                    .bind(&f.title)
                    .bind(&f.mime)
                    .bind(&f.filetype)
                    .bind(f.size)
                    .bind(f.remote_updated)
                    .bind(&f.permalink)
                    .bind(f.width)
                    .bind(f.height)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    file_row_ids.insert(f.slack_file_id.clone(), row_id);
                }
            }
        }
        let gone_files: Vec<String> = existing_files
            .iter()
            .filter(|(_, sid, _)| !fetched.keeps_unseen() && !seen.contains(sid.as_str()))
            .map(|(_, sid, _)| sid.clone())
            .collect();
        for sid in &gone_files {
            sqlx::query("DELETE FROM slack_files WHERE thread_id = ? AND slack_file_id = ?")
                .bind(&self.id)
                .bind(sid)
                .execute(&mut *tx)
                .await?;
        }

        // Messages.
        let existing_msgs: Vec<(String, String)> =
            sqlx::query_as("SELECT ts, src_hash FROM slack_messages WHERE thread_id = ?")
                .bind(&self.id)
                .fetch_all(&mut *tx)
                .await?;
        let existing_hash: HashMap<&str, &str> = existing_msgs
            .iter()
            .map(|(ts, h)| (ts.as_str(), h.as_str()))
            .collect();
        let keep: HashSet<&str> = msgs.iter().map(|m| m.ts.as_str()).collect();
        // A partial fetch does not see every message: what it missed stays.
        for (ts, _) in existing_msgs.iter().filter(|_| !fetched.keeps_unseen()) {
            if !keep.contains(ts.as_str()) {
                sqlx::query("DELETE FROM slack_messages WHERE thread_id = ? AND ts = ?")
                    .bind(&self.id)
                    .bind(ts)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        for (seq, m) in msgs.iter().enumerate() {
            let hash = sha256_hex(&m.text);
            let reactions = serde_json::to_string(&m.reactions).unwrap_or_else(|_| "[]".into());
            let mut fids: Vec<&str> = Vec::new();
            for f in &m.files {
                if let Some(id) = file_row_ids.get(&f.slack_file_id) {
                    if !fids.contains(&id.as_str()) {
                        fids.push(id);
                    }
                }
            }
            let file_ids = serde_json::to_string(&fids).unwrap_or_else(|_| "[]".into());
            let tombstone = m.subtype.as_deref() == Some("tombstone");
            match existing_hash.get(m.ts.as_str()) {
                Some(old) if *old == hash && !tombstone => {
                    sqlx::query(
                        "UPDATE slack_messages SET seq = ?, user_id = ?, bot_id = ?, author_name = ?, \
                         author_icon_url = ?, subtype = ?, edited_ts = ?, reactions = ?, file_ids = ?, \
                         translate_status = CASE WHEN translate_status = 'error' THEN 'pending' \
                           ELSE translate_status END \
                         WHERE thread_id = ? AND ts = ?",
                    )
                    .bind(seq as i64)
                    .bind(&m.user_id)
                    .bind(&m.bot_id)
                    .bind(&m.author_name)
                    .bind(&m.author_icon_url)
                    .bind(&m.subtype)
                    .bind(&m.edited_ts)
                    .bind(&reactions)
                    .bind(&file_ids)
                    .bind(&self.id)
                    .bind(&m.ts)
                    .execute(&mut *tx)
                    .await?;
                }
                _ => {
                    // New or edited text → (re)translate; tombstones are kept as is.
                    let (vi, status) = if tombstone {
                        (Some(m.text.as_str()), "skipped")
                    } else {
                        (None, "pending")
                    };
                    sqlx::query(
                        "INSERT INTO slack_messages (thread_id, ts, seq, user_id, bot_id, author_name, \
                         author_icon_url, subtype, text_raw, text_vi, src_hash, translate_status, \
                         translate_error, edited_ts, reactions, file_ids) \
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?, ?) \
                         ON CONFLICT(thread_id, ts) DO UPDATE SET seq = excluded.seq, \
                         user_id = excluded.user_id, bot_id = excluded.bot_id, \
                         author_name = excluded.author_name, author_icon_url = excluded.author_icon_url, \
                         subtype = excluded.subtype, text_raw = excluded.text_raw, \
                         text_vi = excluded.text_vi, src_hash = excluded.src_hash, \
                         translate_status = excluded.translate_status, translate_error = NULL, \
                         edited_ts = excluded.edited_ts, reactions = excluded.reactions, \
                         file_ids = excluded.file_ids",
                    )
                    .bind(&self.id)
                    .bind(&m.ts)
                    .bind(seq as i64)
                    .bind(&m.user_id)
                    .bind(&m.bot_id)
                    .bind(&m.author_name)
                    .bind(&m.author_icon_url)
                    .bind(&m.subtype)
                    .bind(&m.text)
                    .bind(vi)
                    .bind(&hash)
                    .bind(status)
                    .bind(&m.edited_ts)
                    .bind(&reactions)
                    .bind(&file_ids)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }

        // Replies counted on what is stored: a partial fetch keeps rows it did not see.
        let mut stored = (msgs.len(), msgs.last().map(|m| m.ts.clone()));
        if fetched.keeps_unseen() {
            // Kept messages and fetched ones interleave: `seq` follows `ts` again.
            let mut all: Vec<String> =
                sqlx::query_scalar("SELECT ts FROM slack_messages WHERE thread_id = ?")
                    .bind(&self.id)
                    .fetch_all(&mut *tx)
                    .await?;
            all.sort_by_key(|ts| ts_key(ts));
            for (seq, ts) in all.iter().enumerate() {
                sqlx::query("UPDATE slack_messages SET seq = ? WHERE thread_id = ? AND ts = ?")
                    .bind(seq as i64)
                    .bind(&self.id)
                    .bind(ts)
                    .execute(&mut *tx)
                    .await?;
            }
            stored = (all.len(), all.last().cloned());
        }
        if legacy {
            sqlx::query("DELETE FROM slack_files WHERE thread_id = ? AND slack_file_id IS NULL")
                .bind(&self.id)
                .execute(&mut *tx)
                .await?;
        }
        let stored_mark = (import && !self.ctx.imports.has(&self.id)).then(|| now.clone());
        let r = sqlx::query(
            "UPDATE slack_threads SET team_id = ?, workspace = ?, workspace_domain = ?, \
             channel_id = ?, channel = COALESCE(?, channel, channel_id), thread_ts = ?, \
             thread_url = ?, reply_count = ?, last_reply_ts = ?, legacy = 0, \
             legacy_content = NULL, fetched_at = COALESCE(?, fetched_at) \
             WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&fetched.team_id)
        .bind(&fetched.team_name)
        // A source without links (an export) stores NULL, not "".
        .bind(Some(&link.host).filter(|h| !h.is_empty()))
        .bind(&link.channel_id)
        .bind(&fetched.channel_name)
        .bind(&link.thread_ts)
        .bind(Some(&link.canonical_url).filter(|u| !u.is_empty()))
        .bind(stored.0.saturating_sub(1) as i64)
        .bind(&stored.1)
        .bind(stored_mark)
        .bind(&self.id)
        .execute(&mut *tx)
        .await?;
        if r.rows_affected() == 0 {
            return Err(Fail::Deleted);
        }
        tx.commit().await?;

        // After commit: files of removed Slack files, and the old zip files
        // that sat directly in files/ (sub dirs are Slack files).
        for sid in &gone_files {
            files::remove_file_dir(&self.ctx.app_data, &self.id, sid);
        }
        let files_dir = store::thread_dir(&self.ctx.app_data, &self.id).join("files");
        if legacy && store::is_safe_id(&self.id) {
            if let Ok(rd) = std::fs::read_dir(&files_dir) {
                for entry in rd.flatten() {
                    if entry.file_type().is_ok_and(|t| t.is_file()) {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
        }
        self.ctx.emit_changed(&self.id, "updated");
        Ok(remote_files)
    }

    /// Authors + mentions (cached 7 days): profiles that came with the
    /// messages, then the source's lookups; avatars, bot icons and unlabeled
    /// `<#C…>` channel names.
    pub(super) async fn sync_users(
        &mut self,
        fetched: &FetchedThread,
        late: &dyn LateSteps,
    ) -> Result<(), Fail> {
        let team = fetched.team_id.as_str();
        let msgs = &fetched.messages;
        let now = chrono::Utc::now();
        let mut ids: Vec<String> = Vec::new();
        for m in msgs {
            for u in m
                .user_id
                .iter()
                .cloned()
                .chain(mrkdwn::mentioned_users(&m.text))
            {
                if !ids.contains(&u) {
                    ids.push(u);
                }
            }
        }
        let cached: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
            "SELECT user_id, fetched_at FROM slack_users WHERE team_id = ?",
        )
        .bind(team)
        .fetch_all(self.db())
        .await?
        .into_iter()
        .collect();
        let fresh = |uid: &str| {
            cached
                .get(uid)
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .is_some_and(|t| {
                    (now - t.with_timezone(&chrono::Utc)).num_days() < USER_CACHE_MAX_AGE_DAYS
                })
        };
        for u in &fetched.users {
            if fetched.users_always || !fresh(&u.user_id) {
                self.save_user(team, u).await?;
            }
        }
        let todo: Vec<String> = ids.iter().filter(|u| !fresh(u)).cloned().collect();
        late.fetch_users(self, &todo).await?;

        // Avatars (no token).
        let avatars: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT user_id, avatar_url, avatar_path FROM slack_users WHERE team_id = ?",
        )
        .bind(team)
        .fetch_all(self.db())
        .await?;
        for (uid, url, path) in avatars.into_iter().filter(|(u, _, _)| ids.contains(u)) {
            let Some(url) = url else { continue };
            let expected = store::avatar_rel_path(team, &uid, &url);
            let present = path.is_some()
                && path == expected
                && path
                    .as_ref()
                    .is_some_and(|p| self.ctx.app_data.join(p).is_file());
            if present {
                continue;
            }
            if let Some(rel) = files::ensure_avatar(self.ctx, team, &uid, &url).await {
                sqlx::query(
                    "UPDATE slack_users SET avatar_path = ? WHERE team_id = ? AND user_id = ?",
                )
                .bind(rel)
                .bind(team)
                .bind(&uid)
                .execute(self.db())
                .await?;
            }
        }
        let mut bots = HashSet::new();
        for m in msgs {
            if let (Some(bot), Some(url), None) = (&m.bot_id, &m.author_icon_url, &m.user_id) {
                if bots.insert((bot.clone(), url.clone())) {
                    files::ensure_avatar(self.ctx, team, bot, url).await;
                }
            }
        }

        // Unlabeled channel mentions.
        if late.can_fetch_channels() {
            let known: HashSet<String> = sqlx::query_scalar::<_, String>(
                "SELECT channel_id FROM slack_channels WHERE team_id = ?",
            )
            .bind(team)
            .fetch_all(self.db())
            .await?
            .into_iter()
            .collect();
            let mut wanted: Vec<String> = Vec::new();
            for m in msgs {
                for c in mrkdwn::unlabeled_channels(&m.text) {
                    if !known.contains(&c) && !wanted.contains(&c) {
                        wanted.push(c);
                    }
                }
            }
            late.fetch_channels(self, &wanted).await?;
        }
        self.ctx.emit_changed(&self.id, "updated");
        Ok(())
    }

    /// Recompute the auto title (unless user-chosen) and the search
    /// transcript from the stored messages (translated or not; only the
    /// originals while translation is off).
    pub(super) async fn refresh_derived(&mut self) -> Result<(), Fail> {
        let team: Option<String> = sqlx::query_scalar(
            "SELECT team_id FROM slack_threads WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&self.id)
        .fetch_optional(self.db())
        .await?
        .ok_or(Fail::Deleted)?;
        let all_names = store::load_names(self.db()).await?;
        let names = team
            .as_deref()
            .and_then(|t| all_names.get(t))
            .cloned()
            .unwrap_or_else(Names::default);
        let rows: Vec<MessageTextRow> = sqlx::query_as(
            "SELECT ts, user_id, bot_id, author_name, text_raw, text_vi FROM slack_messages \
                 WHERE thread_id = ? ORDER BY seq ASC",
        )
        .bind(&self.id)
        .fetch_all(self.db())
        .await?;
        let authors: Vec<String> = rows
            .iter()
            .map(|(_, uid, bot, name, _, _)| {
                uid.as_deref()
                    .and_then(|u| names.user(u))
                    .map(str::to_string)
                    .or_else(|| name.clone())
                    .or_else(|| uid.clone())
                    .or_else(|| bot.clone())
                    .unwrap_or_else(|| "Unknown".into())
            })
            .collect();
        let texts: Vec<TextMessage> = rows
            .iter()
            .zip(&authors)
            .map(|((_, _, _, _, raw, vi), author)| TextMessage {
                author,
                text_raw: raw,
                text_vi: vi.as_deref().filter(|_| self.translate_on),
            })
            .collect();
        let search_text = mrkdwn::transcript(&texts, &names);
        let auto_title = rows
            .first()
            .map(|(_, _, _, _, raw, vi)| {
                mrkdwn::first_line(
                    &mrkdwn::to_plain(
                        vi.as_deref().filter(|_| self.translate_on).unwrap_or(raw),
                        &names,
                        mrkdwn::Links::Label,
                    ),
                    TITLE_MAX_CHARS,
                )
            })
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| DEFAULT_TITLE.to_string());
        let r = sqlx::query(
            "UPDATE slack_threads SET search_text = ?, \
             title = CASE WHEN title_custom = 0 THEN ? ELSE title END \
             WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(&search_text)
        .bind(&auto_title)
        .bind(&self.id)
        .execute(self.db())
        .await?;
        if r.rows_affected() == 0 {
            return Err(Fail::Deleted);
        }
        Ok(())
    }

    /// Remember whose token fetched the thread (who "me" is in it). Not fatal.
    pub(super) async fn save_identity(&self, auth: &AuthInfo) {
        if let Err(e) = store::upsert_identity(self.db(), auth).await {
            tracing::warn!(event = "slack_identity_upsert_failed", error = %e);
        }
    }

    pub(super) async fn save_channel(
        &self,
        team: &str,
        channel_id: &str,
        name: Option<&str>,
        kind: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO slack_channels (team_id, channel_id, name, kind, fetched_at) \
             VALUES (?, ?, ?, ?, ?) ON CONFLICT(team_id, channel_id) DO UPDATE SET \
             name = COALESCE(excluded.name, name), kind = excluded.kind, fetched_at = excluded.fetched_at",
        )
        .bind(team)
        .bind(channel_id)
        .bind(name)
        .bind(kind)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(self.db())
        .await?;
        Ok(())
    }

    pub(super) async fn save_user(&self, team: &str, u: &FetchedUser) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO slack_users (team_id, user_id, display_name, real_name, avatar_url, \
             avatar_path, is_bot, fetched_at) VALUES (?, ?, ?, ?, ?, NULL, ?, ?) \
             ON CONFLICT(team_id, user_id) DO UPDATE SET display_name = excluded.display_name, \
             real_name = excluded.real_name, \
             avatar_path = CASE WHEN avatar_url IS excluded.avatar_url THEN avatar_path ELSE NULL END, \
             avatar_url = excluded.avatar_url, is_bot = excluded.is_bot, fetched_at = excluded.fetched_at",
        )
        .bind(team)
        .bind(&u.user_id)
        .bind(&u.display_name)
        .bind(&u.real_name)
        .bind(&u.avatar_url)
        .bind(u.is_bot as i64)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(self.db())
        .await?;
        Ok(())
    }
}
