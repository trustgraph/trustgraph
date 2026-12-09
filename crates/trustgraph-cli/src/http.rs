//! The one HTTP client configuration, shared by the DID resolver and feeds.
//!
//! Blocking `ureq` with rustls; proxies are taken from the usual
//! environment variables (`HTTPS_PROXY`, `NO_PROXY`, ...).
//!
//! Every fetch has three limits:
//!
//! - **connect**: [`CONNECT_TIMEOUT`] to open the connection, TLS included;
//! - **stall**: [`STALL_TIMEOUT`] (or [`STALL_TIMEOUT_ENV`]) for any single
//!   wait on the server, whether for the response headers, the next bytes
//!   of the body, or a write. A server that goes quiet fails then, however
//!   much of the total remains;
//! - **total**: the `timeout` the caller passes to [`agent`], from the DNS
//!   lookup to the last byte of the body.
//!
//! Every body is read with [`read_body`], which caps the bytes after any
//! `Content-Encoding` is decoded (#269).

use std::ffi::OsStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};

/// The `User-Agent` of every request.
const USER_AGENT: &str = concat!("trust/", env!("CARGO_PKG_VERSION"), " (+https://trustgraph.net)");

/// The longest a fetch waits to connect (TCP, proxy and TLS handshake).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// The longest a fetch waits for the server to send (or take) anything.
pub const STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Overrides [`STALL_TIMEOUT`]: a whole number of seconds, at least 1.
pub const STALL_TIMEOUT_ENV: &str = "TRUST_HTTP_TIMEOUT";

/// An agent that reports every HTTP status as a response (callers decide
/// what a 304 or 404 means), and gives up after `timeout` in total, or
/// when the server stalls (see the module docs). `https_only` refuses plain
/// `http://` URLs. TLS is rustls with ring (see [`tls_config`]).
///
/// # Errors
///
/// If [`STALL_TIMEOUT_ENV`] is set to anything but a whole number of
/// seconds, at least 1.
pub fn agent(timeout: Duration, https_only: bool) -> Result<ureq::Agent> {
    let stall = stall_timeout()?;
    Ok(ureq::Agent::config_builder()
        .https_only(https_only)
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(stall))
        .timeout_per_write(Some(stall))
        .timeout_global(Some(timeout))
        .user_agent(USER_AGENT)
        .tls_config(tls_config())
        .build()
        .new_agent())
}

/// rustls with ring, whichever ureq 3.x resolves (#117). ureq is built
/// without a crypto provider and takes this one per agent, so it never
/// falls back to a process default. Should ureq move to a rustls other than
/// the workspace's, this fails to compile rather than at the first fetch.
///
/// rustls 0.23.48 deprecates the ring provider (no post-quantum key
/// exchange); ureq 3.5's own `rustls` feature used the same provider, so
/// this keeps today's TLS.
fn tls_config() -> ureq::tls::TlsConfig {
    #[allow(deprecated)]
    let ring = rustls::crypto::ring::default_provider();
    ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(Arc::new(ring)).build()
}

/// [`STALL_TIMEOUT`], or [`STALL_TIMEOUT_ENV`] if it is set.
fn stall_timeout() -> Result<Duration> {
    seconds_from_env(STALL_TIMEOUT_ENV, STALL_TIMEOUT)
}

/// Reads a [`STALL_TIMEOUT_ENV`] value (see [`parse_seconds`]).
#[cfg(test)]
fn parse_stall_timeout(value: Option<&OsStr>) -> Result<Duration> {
    parse_seconds(STALL_TIMEOUT_ENV, value, STALL_TIMEOUT)
}

/// Reads the environment variable `var` as a timeout (see [`parse_seconds`]).
///
/// # Errors
///
/// If `var` is set to anything but a whole number of seconds, at least 1.
pub fn seconds_from_env(var: &str, default: Duration) -> Result<Duration> {
    parse_seconds(var, std::env::var_os(var).as_deref(), default)
}

/// Reads the `value` of the environment variable `var` as a timeout: unset
/// or empty means `default`; otherwise a whole number of seconds, at least
/// 1, as Rust parses a `u64` (spaces around it are ignored, a leading `+`
/// is allowed). Anything else fails, naming `var`.
fn parse_seconds(var: &str, value: Option<&OsStr>, default: Duration) -> Result<Duration> {
    let Some(value) = value.filter(|v| !v.is_empty()) else {
        return Ok(default);
    };
    match value.to_str().and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(secs) if secs > 0 => Ok(Duration::from_secs(secs)),
        _ => bail!("{var} must be a whole number of seconds, at least 1"),
    }
}

/// Reads the whole body of `response` as UTF-8, failing with
/// [`ureq::Error::BodyExceedsLimit`] once it passes `limit` bytes: at most
/// one byte past `limit` is read ([`crate::io::read_capped`]).
///
/// The cap counts the body as `trust` sees it, after ureq has decoded any
/// `Content-Encoding: gzip`. ureq's own `.limit(n)` sits below the decoder
/// and counts the compressed bytes, so a small gzip body could decode to
/// about 1000 times the limit (#269). Never read a body any other way.
///
/// # Errors
///
/// If the body passes `limit`, is not UTF-8, or the read fails (see
/// [`error`]).
pub fn read_body(response: &mut ureq::http::Response<ureq::Body>, limit: u64) -> Result<String> {
    let Some(bytes) =
        crate::io::read_capped(response.body_mut().as_reader(), limit).map_err(|err| error(ureq::Error::from(err)))?
    else {
        return Err(error(ureq::Error::BodyExceedsLimit(limit)));
    };
    String::from_utf8(bytes).map_err(|err| anyhow!("the response body is not UTF-8: {err}"))
}

/// The most characters of a `ureq` error's text that [`error`] keeps.
const MAX_ERROR_CHARS: usize = 1024;

/// Turns a `ureq` error into one for people: a stall reads `timed out (the
/// server stalled for <n> s)`, a spent total `timed out (the whole fetch
/// took too long)`, and any other spent `ureq` budget `timed out (<the
/// step's name>)`. Any other error's text is cut to its first
/// [`MAX_ERROR_CHARS`] characters and `…`: some carry what the server sent,
/// such as a malformed `Location` header of tens of KB, which a resolver
/// would print for every credential of that issuer and keep to exit
/// (#484, S-3).
pub fn error(err: ureq::Error) -> anyhow::Error {
    match err {
        ureq::Error::Timeout(ureq::Timeout::PerRead | ureq::Timeout::PerWrite) => {
            // `agent` already refused a bad override, so this is the value it used.
            let stall = stall_timeout().unwrap_or(STALL_TIMEOUT);
            anyhow!("timed out (the server stalled for {} s)", stall.as_secs())
        }
        ureq::Error::Timeout(ureq::Timeout::Global) => anyhow!("timed out (the whole fetch took too long)"),
        ureq::Error::Timeout(reason) => anyhow!("timed out ({reason})"),
        other => {
            let text = format!("{:#}", anyhow::Error::new(other));
            match text.char_indices().nth(MAX_ERROR_CHARS) {
                None => anyhow!(text),
                Some((end, _)) => anyhow!("{}…", &text[..end]),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn parse(value: Option<&str>) -> Result<Duration> {
        parse_stall_timeout(value.map(OsStr::new))
    }

    #[test]
    fn unset_or_empty_means_the_default() {
        assert_eq!(parse(None).ok(), Some(STALL_TIMEOUT));
        assert_eq!(parse(Some("")).ok(), Some(STALL_TIMEOUT));
    }

    #[test]
    fn whole_seconds_parse_like_a_u64() {
        assert_eq!(parse(Some("5")).ok(), Some(Duration::from_secs(5)));
        assert_eq!(parse(Some(" 5 ")).ok(), Some(Duration::from_secs(5)));
        assert_eq!(parse(Some("+5")).ok(), Some(Duration::from_secs(5)));
        assert_eq!(parse(Some(&u64::MAX.to_string())).ok(), Some(Duration::from_secs(u64::MAX)));
    }

    #[test]
    fn anything_else_is_refused() {
        let too_big = format!("{}0", u64::MAX);
        for value in ["0", " ", "-5", "1.5", "5s", "soon", too_big.as_str()] {
            let err = parse(Some(value)).expect_err(value).to_string();
            assert!(err.contains("TRUST_HTTP_TIMEOUT must be a whole number of seconds"), "{value}: {err}");
        }
    }

    /// #484, S-3: an error's text is cut to [`MAX_ERROR_CHARS`] characters
    /// and `…`; a short one is kept whole.
    #[test]
    fn a_long_error_text_is_cut() {
        let long = format!("{}", error(ureq::Error::BadUri("é".repeat(60_000))));
        assert_eq!(long.chars().count(), MAX_ERROR_CHARS + 1, "{}", long.chars().take(100).collect::<String>());
        assert!(
            long.starts_with("bad uri: éé") && long.ends_with("é…"),
            "{}",
            long.chars().take(100).collect::<String>()
        );
        assert_eq!(error(ureq::Error::BadUri("x".into())).to_string(), "bad uri: x");
    }

    /// A body source that fails if read: `read_body` must stop before it.
    struct PastTheCap;

    impl Read for PastTheCap {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("read past the cap"))
        }
    }

    fn response(body: impl Read + Send + Sync + 'static) -> ureq::http::Response<ureq::Body> {
        ureq::http::Response::new(ureq::Body::builder().reader(body))
    }

    /// The cap takes a body of exactly `limit` bytes, refuses `limit + 1`,
    /// and reads no further than that (#269).
    #[test]
    fn read_body_caps_at_the_limit_and_reads_no_further() {
        let at = read_body(&mut response(std::io::repeat(b' ').take(4)), 4);
        assert_eq!(at.ok().as_deref(), Some("    "));
        let past = read_body(&mut response(std::io::repeat(b' ').take(5).chain(PastTheCap)), 4);
        assert_eq!(
            past.err().map(|e| e.to_string()).as_deref(),
            Some("the response body is larger than request limit: 4")
        );
    }
}
