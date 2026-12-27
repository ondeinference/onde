//! What the host app can change about Pulse while it runs.
//!
//! The environment variables are read by a process that is already running
//! threads, so changing them later isn't safe. These setters are the way to
//! follow a sign-in, a sign-out or a "stop sending" switch without a restart.
//! They apply to the whole process.

use std::sync::{PoisonError, RwLock};

static SENDING: RwLock<Option<bool>> = RwLock::new(None);

pub(crate) fn override_sending(sending: Option<bool>) {
    *SENDING.write().unwrap_or_else(PoisonError::into_inner) = sending;
}

pub(crate) fn sending_override() -> Option<bool> {
    *SENDING.read().unwrap_or_else(PoisonError::into_inner)
}

/// `key` if it is a publishable key. Anything else, above all an inference API
/// key, must not leave the device.
pub(crate) fn publishable(key: Option<String>) -> Option<String> {
    let key = key?;
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    if !key.starts_with("onde_pk_") {
        log::warn!("pulse: ignoring a key that does not start with onde_pk_");
        return None;
    }
    Some(key.to_string())
}

/// `ONDE_EDGE_ID`, which replaces the random id of the installation.
pub(crate) fn edge_id() -> Option<String> {
    std::env::var("ONDE_EDGE_ID")
        .ok()
        .map(|id| {
            // The server takes 128 bytes.
            let mut id = id.trim().to_string();
            while id.len() > 128 {
                id.pop();
            }
            id
        })
        .filter(|id| !id.is_empty())
}

/// Held by tests that change the settings, or that expect to record.
#[cfg(test)]
pub(crate) static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Put the settings back to what a new process has.
#[cfg(test)]
pub(crate) fn reset() {
    override_sending(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_publishable_key_is_used() {
        let used = |key: &str| publishable(Some(key.to_string()));
        assert_eq!(used(" onde_pk_abc ").as_deref(), Some("onde_pk_abc"));
        assert_eq!(used("onde_abc"), None);
        assert_eq!(used(""), None);
    }
}
