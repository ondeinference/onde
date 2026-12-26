//! One report over HTTP, and what each answer means for the queue.

use std::time::Duration;

/// The longest wait between attempts, and the wait after a refused key.
pub(crate) const MAX_DELAY: Duration = Duration::from_secs(6 * 3_600);
const FIRST_DELAY: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Stored. Buckets the server refused are not sent again either.
    Accepted,
    /// The server will never take this report.
    Refused,
    UnknownKey,
    Busy(Duration),
    /// Offline, or the server failed.
    Failed,
}

pub(crate) fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        // A redirect would take the key somewhere else.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()
}

pub(crate) async fn post(
    client: &reqwest::Client,
    url: &str,
    key: Option<&str>,
    body: Vec<u8>,
) -> Answer {
    let mut request = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body);
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            log::debug!("pulse: the report was not sent: {error}");
            return Answer::Failed;
        }
    };
    log::debug!("pulse: the server answered {}", response.status());
    match response.status().as_u16() {
        200..=299 => Answer::Accepted,
        400 | 413 => Answer::Refused,
        401 => Answer::UnknownKey,
        429 => {
            let seconds = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse().ok())
                .unwrap_or(FIRST_DELAY.as_secs());
            Answer::Busy(Duration::from_secs(seconds).min(MAX_DELAY))
        }
        _ => Answer::Failed,
    }
}

/// The wait after `failures` attempts in a row: one minute, doubling to six
/// hours. `random` spreads devices that lost the network together by ±20%.
pub(crate) fn backoff(failures: u32, random: u8) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    let base = FIRST_DELAY.saturating_mul(1 << doublings).min(MAX_DELAY);
    base.mul_f64(0.8 + 0.4 * f64::from(random) / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_doubles_up_to_six_hours() {
        let middle = |failures| backoff(failures, 128).as_secs_f64().round() as u64;
        assert_eq!(middle(1), 60);
        assert_eq!(middle(2), 120);
        assert_eq!(middle(40), 21_617);
        assert_eq!(backoff(1, 0), Duration::from_secs(48));
        assert_eq!(backoff(1, 255), Duration::from_secs(72));
    }
}
