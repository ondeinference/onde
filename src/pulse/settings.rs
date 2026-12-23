//! What the host app can change about telemetry while it runs.
//!
//! The environment variables are read by a process that is already running
//! threads, so changing them later isn't safe. These setters are the way to
//! follow a sign-in, a sign-out or a "stop sending" switch without a restart.
//! They apply to every `ChatEngine` in the process, including ones a library
//! created on the app's behalf.

use std::sync::{PoisonError, RwLock};

#[derive(Debug, Default)]
struct Settings {
    sending: Option<bool>,
    app_id: Option<String>,
}

static SETTINGS: RwLock<Settings> = RwLock::new(Settings {
    sending: None,
    app_id: None,
});

/// Turn telemetry on or off from now on. Once called, this wins over
/// `ONDE_DISABLE_PULSE`.
pub fn set_sending(sending: bool) {
    SETTINGS
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .sending = Some(sending);
}

/// Report later events under this Onde app. Once set, this wins over the id
/// given to the engine and over `ONDE_APP_ID`. `None` or an empty string goes
/// back to those.
pub fn set_app_id(app_id: Option<String>) {
    SETTINGS
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .app_id = app_id.filter(|id| !id.is_empty());
}

pub(crate) fn sending_override() -> Option<bool> {
    SETTINGS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .sending
}

pub(crate) fn app_id_override() -> Option<String> {
    SETTINGS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .app_id
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test: the settings are process-wide, so two would race.
    #[test]
    fn the_host_can_change_sending_and_the_app_while_running() {
        assert_eq!(sending_override(), None);
        assert_eq!(app_id_override(), None);

        set_sending(false);
        assert!(crate::pulse::PulseClient::switched_off());
        set_sending(true);
        assert!(!crate::pulse::PulseClient::switched_off());

        set_app_id(Some("app-a".into()));
        assert_eq!(app_id_override().as_deref(), Some("app-a"));
        set_app_id(Some("app-b".into()));
        assert_eq!(app_id_override().as_deref(), Some("app-b"));
        set_app_id(Some(String::new()));
        assert_eq!(app_id_override(), None);
    }
}
