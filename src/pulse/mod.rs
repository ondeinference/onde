//! Sends timing data to the Onde Inference dashboard.
//!
//! GresIQ credentials are embedded in the SDK at build time — consumer apps
//! never set them.  Telemetry activates automatically when the SDK was built
//! with a valid `.env` file containing `GRESIQ_API_KEY` and `GRESIQ_API_SECRET`.
//!
//! `ONDE_EDGE_ID` (read from the process environment at runtime) is what this
//! machine gets called in the dashboard.  Anything works — just keep it stable
//! across restarts or you'll end up with duplicate edges.  Defaults to
//! `"onde-unknown"`.
//!
//! `ONDE_PULSE_COUNTRY` (or `ChatEngine::with_pulse_country`) declares the
//! device's ISO 3166-1 alpha-2 country for the public Pulse globe. It is only
//! written with `ONDE_PULSE_DUAL_WRITE` and an Onde app id, and
//! `ONDE_DISABLE_PULSE_GEOGRAPHY=1` turns it off on its own. Leave it unset
//! and no location is ever sent.
//!
//! [`set_app_id`] and [`set_sending`] change the app id and the on/off state
//! while the process runs.

mod client;
mod events;
#[allow(dead_code)]
mod lock;
// The offline queue. Not wired to the engine yet.
#[allow(dead_code)]
mod recorder;
mod settings;
#[allow(dead_code)]
mod store;
#[allow(dead_code)]
mod wire;

pub use client::PulseClient;
#[cfg(all(test, onde_native))]
pub(crate) use client::SentEvent;
pub use events::{InferenceEvent, ModelLoadedEvent};
pub(crate) use settings::app_id_override;
#[cfg(all(test, onde_native))]
pub(crate) use settings::{reset as reset_settings, TEST_LOCK as SETTINGS_TEST_LOCK};
pub use settings::{set_app_id, set_sending};

use std::sync::atomic::{AtomicU64, Ordering};

/// Cheap unique ID per inference request.  No uuid crate needed.
/// Looks like `onde-1720000000000-42`.
pub(crate) fn next_request_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("onde-{}-{}", ms, seq)
}
