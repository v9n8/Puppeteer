//! Opening a downloaded Slack file with the OS default app, decided here and
//! not in the webview: the opener capability denies `open_path` on the whole
//! Slack download tree (`capabilities/default.json`), so script in a window
//! can never hand a downloaded `invoice.exe` to the OS. The UI asks by record
//! id; a risky file is refused (the UI reveals it instead).

use std::path::{Component, Path, PathBuf};

use super::file_safety::is_risky_file;
use super::store::SlackFile;
use super::CodedError;

/// The path to open for `file`, or why it must not be opened.
pub fn open_target(app_data: &Path, file: &SlackFile) -> Result<PathBuf, CodedError> {
    let path = match (&file.file_path, file.download_status.as_str()) {
        (Some(p), "done") => PathBuf::from(p),
        _ => return Err(CodedError::new("not_downloaded", "the file is not downloaded")),
    };
    // A restored settings backup writes `file_path` as it likes (`../`, an
    // absolute path): only plain names under the download tree are opened.
    let inside = path
        .strip_prefix(app_data.join("slack-threads"))
        .is_ok_and(|rest| {
            rest.components().next().is_some()
                && rest.components().all(|c| matches!(c, Component::Normal(_)))
        });
    if !inside {
        return Err(CodedError::new(
            "outside_slack_dir",
            "the file is not in the Slack download folder",
        ));
    }
    if file.is_risky || is_risky_file(&path.to_string_lossy()) {
        return Err(CodedError::new("risky_file", "an executable file is not opened"));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rel: Option<&str>, status: &str) -> (PathBuf, SlackFile) {
        let app_data = PathBuf::from("/data/root");
        let f = SlackFile {
            id: "f1".into(),
            slack_file_id: Some("F1".into()),
            message_ts: None,
            name: "a.pdf".into(),
            title: None,
            mime: None,
            filetype: None,
            size: 1,
            file_path: rel.map(|r| app_data.join(r).to_string_lossy().to_string()),
            download_status: status.into(),
            download_error: None,
            width: None,
            height: None,
            permalink: None,
            is_image: false,
            is_risky: false,
        };
        (app_data, f)
    }

    fn code(rel: Option<&str>, status: &str) -> String {
        let (app_data, f) = file(rel, status);
        open_target(&app_data, &f).unwrap_err().code
    }

    #[test]
    fn plain_download_opens() {
        let (app_data, f) = file(Some("slack-threads/t/files/F1/a.pdf"), "done");
        assert_eq!(
            open_target(&app_data, &f).unwrap(),
            app_data.join("slack-threads/t/files/F1/a.pdf")
        );
    }

    #[test]
    fn risky_saved_name_is_refused() {
        for name in ["X.EXE.", "a.pdf.url", "run.command", "b.Sh "] {
            let rel = format!("slack-threads/t/files/F1/{name}");
            assert_eq!(code(Some(&rel), "done"), "risky_file", "{name}");
        }
        // The flag the store computed is honoured too.
        let (app_data, mut f) = file(Some("slack-threads/t/files/F1/a.pdf"), "done");
        f.is_risky = true;
        assert_eq!(open_target(&app_data, &f).unwrap_err().code, "risky_file");
    }

    #[test]
    fn not_downloaded_is_refused() {
        assert_eq!(code(None, "done"), "not_downloaded");
        assert_eq!(code(Some("slack-threads/t/files/F1/a.pdf"), "pending"), "not_downloaded");
        assert_eq!(code(Some("slack-threads/t/files/F1/a.pdf"), "error"), "not_downloaded");
    }

    #[test]
    fn path_outside_slack_dir_is_refused() {
        for rel in [
            "../../x.pdf",
            "other/x.pdf",
            "slack-threads/../x.pdf",
            "slack-threads/t/../../x.pdf",
            "slack-threads",
            "/etc/x.pdf",
        ] {
            assert_eq!(code(Some(rel), "done"), "outside_slack_dir", "{rel}");
        }
    }

    #[test]
    fn capability_denies_open_but_not_reveal_in_slack_downloads() {
        let caps: serde_json::Value =
            serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap();
        let entry = |id: &str| {
            caps["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["identifier"] == id)
                .unwrap_or_else(|| panic!("{id} in default.json"))
                .clone()
        };
        let open = entry("opener:allow-open-path");
        let deny: Vec<&str> = open["deny"]
            .as_array()
            .map(|d| d.iter().filter_map(|p| p["path"].as_str()).collect())
            .unwrap_or_default();
        for root in ["$HOME/.puppeteer", "$HOME/.puppeteer-dev", "$APPDATA"] {
            assert!(deny.contains(&format!("{root}/slack-threads/**").as_str()), "{root}");
        }
        assert!(entry("opener:allow-reveal-item-in-dir").get("deny").is_none());
    }
}
