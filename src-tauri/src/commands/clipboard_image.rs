//! The clipboard's PNG image, for a composer paste on Linux. WebKitGTK puts no image
//! in the `paste` event's clipboardData, for Ctrl+V or Ctrl+Shift+V, under X11 or
//! Wayland (AU-33 QA, WebKitGTK 2.52), so the composer asks here when a paste
//! carried nothing. WebView2 and WKWebView hand the image to the page themselves.
//!
//! Not exposed to the phone Controller, like `read_clipboard_text`: it must never read
//! this machine's clipboard (the secret vault copies secrets to it).

use base64::Engine as _;
use serde::Serialize;

#[cfg(target_os = "linux")]
mod linux;

/// Same cap as the composer's pasted images (`MAX_IMAGE_BYTES`, ~10 MB).
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// The error past the cap, which the composer turns into its sentence.
const IMAGE_TOO_LARGE: &str = "image_too_large";

/// A pasted image as the composer stores it: raw base64, no data-URL prefix.
#[derive(Debug, PartialEq, Serialize)]
pub struct ClipboardImage {
    media_type: &'static str,
    data: String,
}

/// What the clipboard's `image/png` bytes become: `None` when they are not a PNG
/// (empty: the clipboard holds no image), an error past the cap.
fn png_attachment(bytes: &[u8]) -> Result<Option<ClipboardImage>, String> {
    if !bytes.starts_with(PNG_SIGNATURE) {
        return Ok(None);
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(IMAGE_TOO_LARGE.into());
    }
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(Some(ClipboardImage { media_type: "image/png", data }))
}

/// The clipboard's PNG image, or `None` when it holds none (always `None` off Linux).
/// Async so it runs off the main thread, which the GTK read is queued on.
#[tauri::command]
pub async fn read_clipboard_image() -> Result<Option<ClipboardImage>, String> {
    let bytes = tauri::async_runtime::spawn_blocking(read_png).await.map_err(|e| e.to_string())??;
    bytes.map_or(Ok(None), |b| png_attachment(&b))
}

#[cfg(target_os = "linux")]
use linux::read_png;

#[cfg(not(target_os = "linux"))]
fn read_png() -> Result<Option<Vec<u8>>, String> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(len: usize) -> Vec<u8> {
        let mut b = PNG_SIGNATURE.to_vec();
        b.resize(len.max(PNG_SIGNATURE.len()), 0);
        b
    }

    #[test]
    fn empty_or_other_data_is_no_image() {
        assert_eq!(png_attachment(&[]), Ok(None));
        assert_eq!(png_attachment(b"BM\x36\x00"), Ok(None), "a BMP is not taken");
        assert_eq!(png_attachment(&PNG_SIGNATURE[..4]), Ok(None), "a cut signature is not a PNG");
    }

    #[test]
    fn png_becomes_raw_base64() {
        let got = png_attachment(&png(12)).unwrap().unwrap();
        assert_eq!(got.media_type, "image/png");
        assert!(!got.data.starts_with("data:"));
        let back = base64::engine::general_purpose::STANDARD.decode(&got.data).unwrap();
        assert_eq!(back, png(12));
    }

    #[test]
    fn cap_is_inclusive() {
        assert!(png_attachment(&png(MAX_IMAGE_BYTES)).unwrap().is_some());
        assert_eq!(png_attachment(&png(MAX_IMAGE_BYTES + 1)), Err("image_too_large".into()));
    }

    #[test]
    fn serializes_as_the_composer_reads_it() {
        let json = serde_json::to_value(png_attachment(&png(8)).unwrap()).unwrap();
        assert_eq!(json["media_type"], "image/png");
        assert!(json["data"].is_string());
    }
}
