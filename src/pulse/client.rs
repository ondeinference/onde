//! The interface Pulse had before 1.8.0, kept so that code using it builds.
//! It records into the same queue as the engine.

#![allow(deprecated)]

use smbcloud_gresiq_sdk::Environment;

use super::recorder::{Reply, Status};

/// Records events for Pulse.
#[deprecated(
    since = "1.8.0",
    note = "`ChatEngine` reports by itself; see `set_key` and `set_sending`"
)]
#[derive(Debug, Clone)]
pub struct PulseClient {
    country_code: Option<String>,
}

impl PulseClient {
    /// Returns true when Pulse is disabled by `ONDE_DISABLE_PULSE`.
    pub fn disabled_by_env() -> bool {
        super::flag_set(std::env::var("ONDE_DISABLE_PULSE").ok().as_deref())
    }

    /// `None` while Pulse is switched off. The environment, edge id and app id
    /// are no longer used.
    pub fn new(
        _environment: Environment,
        _edge_id: String,
        _onde_app_id: Option<String>,
        country_code: Option<String>,
    ) -> Option<Self> {
        (!super::switched_off()).then_some(Self { country_code })
    }

    /// Count a model load.
    pub async fn record_model_loaded(
        &self,
        model_id: String,
        _model_name: String,
        load_duration_ms: u64,
    ) {
        super::record_load(&model_id, self.country_code.as_deref(), load_duration_ms);
    }

    /// Count a reply. `status` is `success`, `cancelled` or `error`.
    pub fn record_inference(
        &self,
        model_id: String,
        _request_id: String,
        duration_ms: u64,
        ttft_ms: Option<u64>,
        status: String,
    ) {
        let status = match status.as_str() {
            "success" => Status::Success,
            "cancelled" => Status::Cancelled,
            _ => Status::Error,
        };
        super::record_reply(
            &model_id,
            self.country_code.as_deref(),
            Reply {
                status,
                duration_ms,
                ttft_ms,
                completion_tokens: 0,
                generation_ms: 0,
            },
        );
    }
}
