//! The one wall clock string the app stores: RFC 3339, UTC.

pub(crate) fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}
