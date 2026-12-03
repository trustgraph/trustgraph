//! The one HTTP client configuration, shared by the DID resolver and feeds.
//!
//! Blocking `ureq` with rustls; proxies are taken from the usual
//! environment variables (`HTTPS_PROXY`, `NO_PROXY`, ...).

use std::time::Duration;

/// The `User-Agent` of every request.
const USER_AGENT: &str = concat!("trust/", env!("CARGO_PKG_VERSION"), " (+https://trustgraph.net)");

/// An agent that reports every HTTP status as a response (callers decide
/// what a 304 or 404 means), and gives up after `timeout` in total.
/// `https_only` refuses plain `http://` URLs.
pub fn agent(timeout: Duration, https_only: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(https_only)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(timeout))
        .user_agent(USER_AGENT)
        .build()
        .into()
}
