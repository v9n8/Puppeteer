//! Optional deadlines for the drain's `select!` arms.

use tokio::time::Instant;

/// Sleeps until `at`; pends forever while unarmed (`None`), so an arm waiting
/// on it never wins then.
pub(crate) async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending::<()>().await,
    }
}
