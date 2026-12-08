//! WebKitGTK's DMABUF renderer can leave the window blank on Linux (NVIDIA drivers, some Wayland
//! setups). Turning it off makes WebKit draw through shared memory: a bit more CPU, never blank.

use std::ffi::OsStr;

pub(crate) const DMABUF_VAR: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";

/// The value to set, or `None` to leave the environment alone. A value the user set always wins,
/// even `"0"` or `""`: WebKit reads `"0"` as "keep DMABUF", which is the opt-out.
fn dmabuf_override(os: &str, current: Option<&OsStr>) -> Option<&'static str> {
    (os == "linux" && current.is_none()).then_some("1")
}

/// Call first in `run()`, before the Tauri builder: GTK/WebKit read the variable when they start.
/// `set_var` races with reads on other threads; here the process has one thread (the only code that
/// runs before `main` is tauri-utils' `STARTING_BINARY` ctor, which spawns none), and the builder,
/// the async runtime and the shell probe start later. Safe fn on edition 2021; on edition 2024 it
/// needs `unsafe` with this same reason.
pub(crate) fn apply() {
    if let Some(value) = dmabuf_override(
        std::env::consts::OS,
        std::env::var_os(DMABUF_VAR).as_deref(),
    ) {
        std::env::set_var(DMABUF_VAR, value);
    }
}

#[cfg(test)]
mod tests {
    use super::dmabuf_override;
    use std::ffi::OsStr;

    #[test]
    fn dmabuf_is_disabled_on_linux_unless_the_user_set_it() {
        assert_eq!(dmabuf_override("linux", None), Some("1"));
        for user in ["0", "", "1"] {
            assert_eq!(
                dmabuf_override("linux", Some(OsStr::new(user))),
                None,
                "user value {user:?}"
            );
        }
        assert_eq!(dmabuf_override("macos", None), None);
        assert_eq!(dmabuf_override("windows", None), None);
    }
}
