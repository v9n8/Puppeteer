//! Settings keys an older Puppeteer wrote and this one no longer stores, mapped as a backup is read
//! so that its preview and its import both see today's keys. A module of its own because
//! `settings_backup.rs` is over the file-size cap.

use crate::commands::note_reminders::{LEAD_OFF, LEAD_SETTING};
use std::collections::BTreeMap;

/// The retired "Note deadline reminders" switch: Off is now the lead `off` (the upgrade migration
/// does the same to this machine's own rows).
const NOTE_REMINDERS_SWITCH: &str = "feature.productivity.note_reminders";

#[cfg(test)]
#[path = "retired_settings_tests.rs"]
mod tests;

/// Drops the retired switch; one that was off turns the lead to Off, over any lead in the same backup.
pub(super) fn upgrade(settings: &mut BTreeMap<String, String>) {
    if let Some(switch) = settings.remove(NOTE_REMINDERS_SWITCH) {
        if !crate::features::value_on(&switch) {
            settings.insert(LEAD_SETTING.to_string(), LEAD_OFF.to_string());
        }
    }
}
