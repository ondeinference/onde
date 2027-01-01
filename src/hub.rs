//! Which Hub model files are downloaded from.
//!
//! The default is Hugging Face. [`set_hub_endpoint`] points the whole process
//! somewhere else that serves the same API. Native builds also honour the
//! `HF_ENDPOINT` environment variable, which mistral.rs reads.
//!
//! A Hugging Face token found on the device is sent along with downloads, so
//! only name a Hub you trust with it.

#[cfg(any(onde_web, test))]
pub(crate) const DEFAULT_ENDPOINT: &str = "https://huggingface.co";

#[cfg(onde_web)]
static ENDPOINT: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// Download models from `url` instead of Hugging Face. Call it once at startup,
/// before any model is downloaded or loaded.
///
/// The address must be https (http is allowed on localhost). Anything else is
/// refused and the current Hub stays.
pub fn set_hub_endpoint(url: &str) -> Result<(), InvalidEndpoint> {
    let endpoint = normalize(url)?;
    #[cfg(onde_web)]
    {
        *ENDPOINT
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(endpoint);
    }
    // mistral.rs builds its own Hub client and takes the address from here.
    #[cfg(not(onde_web))]
    std::env::set_var("HF_ENDPOINT", endpoint);
    Ok(())
}

/// The Hub the browser store downloads from.
#[cfg(onde_web)]
pub(crate) fn endpoint() -> String {
    ENDPOINT
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
        .unwrap_or_else(|| DEFAULT_ENDPOINT.to_string())
}

/// The address given to [`set_hub_endpoint`] was not usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidEndpoint;

impl std::fmt::Display for InvalidEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the Hub address must be an https URL (http is allowed on localhost)")
    }
}

impl std::error::Error for InvalidEndpoint {}

pub(crate) fn normalize(url: &str) -> Result<String, InvalidEndpoint> {
    let url = url.trim().trim_end_matches('/');
    let (scheme, rest) = url.split_once("://").ok_or(InvalidEndpoint)?;
    let authority = rest.split('/').next().unwrap_or_default();
    // No user name, query or fragment: none belongs in a Hub address.
    if authority.is_empty() || url.contains(['?', '#', '@', ' ']) {
        return Err(InvalidEndpoint);
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    let loopback = matches!(host, "localhost" | "127.0.0.1" | "::1");
    if scheme == "https" || (scheme == "http" && loopback) {
        Ok(url.to_string())
    } else {
        Err(InvalidEndpoint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_https_or_loopback_address_is_kept_without_its_slash() {
        assert_eq!(
            normalize(DEFAULT_ENDPOINT),
            Ok(DEFAULT_ENDPOINT.to_string())
        );
        assert_eq!(
            normalize("https://hub.example.com/"),
            Ok("https://hub.example.com".to_string())
        );
        assert!(normalize("http://localhost:3000").is_ok());
        assert!(normalize("http://[::1]:3000").is_ok());
    }

    #[test]
    fn an_address_that_would_expose_the_token_is_refused() {
        for url in [
            "",
            "hub.example.com",
            "http://hub.example.com",
            "http://localhost.example.com",
            "http://localhost@hub.example.com",
            "https://hub.example.com/?a=1",
            "ftp://localhost",
        ] {
            assert_eq!(normalize(url), Err(InvalidEndpoint), "{url}");
        }
    }
}
