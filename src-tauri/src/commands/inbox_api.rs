use crate::commands::translate::TranslateState;
use crate::db::Db;
use crate::inbox_api::{self, server, InboxApiInfo, InboxApiState};
use crate::slack_threads::SlackThreadsState;
use tauri::{AppHandle, State};

/// The Inbox API's state. A remote desktop gets it without the bearer token:
/// holding the token lets anyone on this machine post to the API, so it stays
/// here (minting a new one is local-only too, see `remote::guard`).
#[tauri::command]
pub async fn get_inbox_api_info(
    webview: tauri::Webview,
    api: State<'_, InboxApiState>,
) -> Result<InboxApiInfo, String> {
    Ok(info_for_caller(
        api.inner(),
        crate::remote::guard::from_remote_bridge(&webview),
    ))
}

fn info_for_caller(api: &InboxApiState, from_remote: bool) -> InboxApiInfo {
    let mut info = api.info();
    if from_remote {
        info.token.clear();
    }
    info
}

/// Issue a new API token. The old token stops working immediately (the server
/// reads it from managed state on every request).
#[tauri::command]
pub async fn regenerate_inbox_api_token(
    db: State<'_, Db>,
    api: State<'_, InboxApiState>,
) -> Result<InboxApiInfo, String> {
    let token = inbox_api::generate_token();
    inbox_api::save_token(db.inner(), &token)
        .await
        .map_err(|e| e.to_string())?;
    api.set_token(token);
    Ok(api.info())
}

/// Turn the whole Inbox API on or off: persists `inbox_api_enabled`, then
/// starts the server (binding a port) or stops it (nothing listens). Turning
/// on is refused (`feature_disabled`) while the `integrations` module is off.
/// Sends `features:changed`: the key is `integrations.inbox_api`'s.
#[tauri::command]
pub async fn set_inbox_api_enabled(
    app: AppHandle,
    db: State<'_, Db>,
    api: State<'_, InboxApiState>,
    translate: State<'_, TranslateState>,
    slack: State<'_, SlackThreadsState>,
    enabled: bool,
) -> Result<InboxApiInfo, String> {
    let write = server::set_enabled(
        app.clone(),
        db.inner().clone(),
        api.inner().clone(),
        translate.inner().clone(),
        slack.inner().clone(),
        enabled,
    );
    crate::features::commands::write_legacy(&app, db.inner(), write).await?;
    Ok(api.info())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{guard::refuses_invoke, ipc::BRIDGE_LABEL};

    #[test]
    fn a_remote_caller_gets_the_info_without_the_token() {
        let api = InboxApiState::default();
        api.set_token("secret-token".into());
        api.set_port(Some(47821));
        let remote = info_for_caller(&api, true);
        assert_eq!(remote.token, "");
        assert_eq!(remote.port, Some(47821));
        assert_eq!(remote.base_url.as_deref(), Some("http://127.0.0.1:47821"));
        // The local UI is unchanged.
        assert_eq!(info_for_caller(&api, false).token, "secret-token");
    }

    #[test]
    fn only_this_machine_regenerates_the_token() {
        assert!(refuses_invoke(BRIDGE_LABEL, "regenerate_inbox_api_token"));
        assert!(!refuses_invoke("main", "regenerate_inbox_api_token"));
        // Reading the state stays open (the token is blanked instead).
        assert!(!refuses_invoke(BRIDGE_LABEL, "get_inbox_api_info"));
    }
}
