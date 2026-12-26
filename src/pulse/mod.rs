//! Onde Pulse: anonymous counts of what runs on devices, shown at
//! <https://pulse.ondeinference.com>.
//!
//! Replies and model loads are counted on the device in five-minute totals per
//! model, written to a queue, and sent when there is a network. Nothing on the
//! inference path waits for any of it.
//!
//! A report holds the model's Hugging Face id (anything else is sent as
//! `local`), reply and load counts, timing histograms, token counts, the
//! country, the SDK version, the operating system and two random ids. It holds
//! no text, no file paths and nothing about the user.
//!
//! - [`set_sending`]`(false)` or `ONDE_DISABLE_PULSE=1` records nothing and
//!   deletes what is queued.
//! - `ONDE_DISABLE_PULSE_GEOGRAPHY=1` leaves the country out. It otherwise
//!   comes from the OS locale, or `ChatEngine::with_pulse_country` or
//!   `ONDE_PULSE_COUNTRY`.
//! - [`set_key`] or `ONDE_PULSE_KEY` files reports under your app.
//! - [`set_data_dir`] chooses where the queue is kept. Android needs it.
//! - `ONDE_EDGE_ID` replaces the random id of the installation.

mod agent;
mod client;
mod country;
mod events;
mod lock;
mod paths;
mod recorder;
mod settings;
mod store;
mod uploader;
mod wire;

#[allow(deprecated)]
pub use client::PulseClient;
pub use events::{InferenceEvent, ModelLoadedEvent};
pub(crate) use recorder::{Reply, Status};
#[cfg(test)]
pub(crate) use settings::{reset as reset_settings, TEST_LOCK as SETTINGS_TEST_LOCK};

use std::path::PathBuf;

/// Turn Pulse on or off from now on. Once called, this wins over
/// `ONDE_DISABLE_PULSE`. Turning it off deletes what is queued.
///
/// The choice is not saved. An app with its own switch calls this with `false`
/// on every start, before it calls anything else here or loads a model.
pub fn set_sending(sending: bool) {
    settings::override_sending(Some(sending));
    if !sending {
        agent::global().clear();
    }
}

/// File later reports under the app that owns this publishable key
/// (`onde_pk_…`). `None` reports anonymously. Anything that is not a
/// publishable key is ignored; never pass an inference API key.
pub fn set_key(key: Option<String>) {
    agent::global().set_key(settings::publishable(key));
}

/// Keep the queue in `dir`, a directory private to this app.
pub fn set_data_dir(dir: impl Into<PathBuf>) {
    agent::global().set_dir(dir.into());
}

/// Write the queue to disk, without using the network. For programs that exit
/// right after a reply.
pub fn flush() {
    agent::global().persist();
}

/// Does nothing. Reports are filed by publishable key since 1.8.0.
#[deprecated(since = "1.8.0", note = "use `set_key` with a publishable key")]
pub fn set_app_id(_app_id: Option<String>) {}

/// Whether the host has turned Pulse off.
fn switched_off() -> bool {
    match settings::sending_override() {
        Some(sending) => !sending,
        #[allow(deprecated)]
        None => PulseClient::disabled_by_env(),
    }
}

pub(crate) fn record_reply(model_id: &str, country: Option<&str>, reply: Reply) {
    let country = country::resolve(country);
    agent::global().record(|recorder, now| {
        recorder.reply(now, model_id, country.as_deref(), reply);
    });
}

pub(crate) fn record_load(model_id: &str, country: Option<&str>, load_ms: u64) {
    let country = country::resolve(country);
    agent::global().record(|recorder, now| {
        recorder.load(now, model_id, country.as_deref(), load_ms);
    });
}

/// The newest bucket this process holds for `model`.
#[cfg(all(test, onde_native))]
pub(crate) fn recorded(model: &str) -> Option<recorder::Bucket> {
    agent::global().bucket(model)
}

/// Parse an opt-in env flag: `1`, `true`, `yes` or `on`, case-insensitive.
fn flag_set(value: Option<&str>) -> bool {
    matches!(
        value.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("1") | Some("true") | Some("yes") | Some("on")
    )
}
