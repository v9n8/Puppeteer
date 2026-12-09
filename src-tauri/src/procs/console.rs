//! Windows: a console program started by the GUI app opens its own console
//! window, and closing that window kills the program. Every spawn hides it
//! (`hide_console`); the scan in `hide_console_tests.rs` keeps it that way.

/// Starts the process without a console window.
#[cfg_attr(not(windows), allow(dead_code))]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `existing` creation flags plus [`CREATE_NO_WINDOW`]; never drops a flag.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn flags(existing: u32) -> u32 {
    existing | CREATE_NO_WINDOW
}

/// `hide_console()` on a std or tokio `Command`; does nothing off Windows.
/// It sets the creation flags, replacing any set earlier; a spawn that needs
/// another flag gets a new helper in this file that calls `flags(EXTRA)`.
pub trait HideConsole {
    fn hide_console(&mut self) -> &mut Self;
}

impl HideConsole for std::process::Command {
    fn hide_console(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(flags(0));
        }
        self
    }
}

impl HideConsole for tokio::process::Command {
    fn hide_console(&mut self) -> &mut Self {
        // tokio's `creation_flags` is an inherent method on Windows.
        #[cfg(windows)]
        self.creation_flags(flags(0));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_add_no_window() {
        assert_eq!(flags(0), 0x0800_0000);
    }

    #[test]
    fn flags_keep_the_existing_ones() {
        // CREATE_NEW_CONSOLE, CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP
        for existing in [0x10, 0x0100_0000, 0x200, 0x0100_0210] {
            assert_eq!(flags(existing) & existing, existing);
            assert_eq!(flags(existing), existing | CREATE_NO_WINDOW);
        }
    }

    #[test]
    fn flags_are_idempotent() {
        assert_eq!(flags(flags(0x200)), flags(0x200));
    }

    #[test]
    fn hide_console_chains_on_std_and_tokio() {
        let mut std_cmd = std::process::Command::new("true");
        std_cmd.hide_console().arg("x");
        let mut tokio_cmd = tokio::process::Command::new("true");
        tokio_cmd.hide_console().arg("x");
        assert_eq!(std_cmd.get_args().count(), 1);
        assert_eq!(tokio_cmd.as_std().get_args().count(), 1);
    }
}
