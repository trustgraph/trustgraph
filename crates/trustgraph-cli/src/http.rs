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

use std::ffi::OsStr;
use std::io;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport, time::Duration as Wait,
};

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
/// `http://` URLs.
///
/// # Errors
///
/// If [`STALL_TIMEOUT_ENV`] is set to anything but a whole number of
/// seconds, at least 1.
pub fn agent(timeout: Duration, https_only: bool) -> Result<ureq::Agent> {
    let config = ureq::Agent::config_builder()
        .https_only(https_only)
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(timeout))
        .user_agent(USER_AGENT)
        .build();
    let connector = DefaultConnector::new().chain(StallGuard { stall: stall_timeout()? });
    Ok(ureq::Agent::with_parts(config, connector, DefaultResolver::default()))
}

/// [`STALL_TIMEOUT`], or [`STALL_TIMEOUT_ENV`] if it is set.
fn stall_timeout() -> Result<Duration> {
    parse_stall_timeout(std::env::var_os(STALL_TIMEOUT_ENV).as_deref())
}

/// Reads a [`STALL_TIMEOUT_ENV`] value: unset or empty means
/// [`STALL_TIMEOUT`]; otherwise a whole number of seconds, at least 1, as
/// Rust parses a `u64` (spaces around it are ignored, a leading `+` is
/// allowed).
fn parse_stall_timeout(value: Option<&OsStr>) -> Result<Duration> {
    let Some(value) = value.filter(|v| !v.is_empty()) else {
        return Ok(STALL_TIMEOUT);
    };
    match value.to_str().and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(secs) if secs > 0 => Ok(Duration::from_secs(secs)),
        _ => bail!("{STALL_TIMEOUT_ENV} must be a whole number of seconds, at least 1"),
    }
}

/// Turns a `ureq` error into one for people: a stall reads `timed out (the
/// server stalled for <n> s)`, a spent total `timed out (the whole fetch
/// took too long)`, and any other spent `ureq` budget `timed out (<the
/// step's name>)`.
pub fn error(err: ureq::Error) -> anyhow::Error {
    match err {
        ureq::Error::Timeout(ureq::Timeout::Global) => anyhow!("timed out (the whole fetch took too long)"),
        ureq::Error::Timeout(reason) => anyhow!("timed out ({reason})"),
        ureq::Error::Io(err) if err.kind() == io::ErrorKind::TimedOut => anyhow!("timed out ({err})"),
        other => anyhow::Error::new(other),
    }
}

/// The last link of the connector chain: wraps each connection in a
/// [`Stalling`] transport.
#[derive(Debug)]
struct StallGuard {
    stall: Duration,
}

impl Connector<Box<dyn Transport>> for StallGuard {
    type Out = Stalling;

    fn connect(
        &self,
        _: &ConnectionDetails,
        chained: Option<Box<dyn Transport>>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        Ok(chained.map(|inner| Stalling { inner, stall: self.stall }))
    }
}

/// A transport whose every read and write waits at most `stall`, or less if
/// `ureq`'s own budget for that step runs out first. A read that gets bytes
/// starts the next wait afresh, so a slow but steady body still arrives.
#[derive(Debug)]
struct Stalling {
    inner: Box<dyn Transport>,
    stall: Duration,
}

impl Stalling {
    /// Runs `step` with `timeout` capped at the stall timeout. A timeout
    /// that only the cap caused is reported as a stall; `ureq`'s own is
    /// passed on as it is.
    fn capped<T>(
        &mut self,
        timeout: NextTimeout,
        step: impl FnOnce(&mut dyn Transport, NextTimeout) -> Result<T, ureq::Error>,
    ) -> Result<T, ureq::Error> {
        let capped = timeout.after.is_not_happening() || *timeout.after > self.stall;
        if !capped {
            return step(&mut *self.inner, timeout);
        }
        match step(&mut *self.inner, NextTimeout { after: Wait::Exact(self.stall), reason: timeout.reason }) {
            Err(ureq::Error::Timeout(_)) => Err(ureq::Error::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("the server stalled for {} s", self.stall.as_secs()),
            ))),
            other => other,
        }
    }
}

impl Transport for Stalling {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.capped(timeout, |inner, timeout| inner.transmit_output(amount, timeout))
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.capped(timeout, Transport::await_input)
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

#[cfg(test)]
mod tests {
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
}
