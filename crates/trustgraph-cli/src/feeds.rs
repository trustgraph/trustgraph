//! Fetching feeds over HTTPS (or from local files), and remembering the
//! ones you follow.
//!
//! The feed format and its verification live in `trustgraph_core::feed`;
//! this module only finds and moves the bytes.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use trustgraph_core::ContentId;
use trustgraph_core::feed::{ATOMS_FILE, INDEX_FILE, WELL_KNOWN_DIR};

/// The largest `index.json` we will read.
const INDEX_LIMIT: u64 = 1024 * 1024;
/// The largest `atoms.ndjson` we will read: tens of thousands of atoms,
/// each verified and kept in memory (#277).
const ATOMS_LIMIT: u64 = 64 * 1024 * 1024;

/// Where a feed's `index.json` lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// An `http://` or `https://` URL.
    Web(String),
    /// A file on disk.
    Local(PathBuf),
}

impl Location {
    /// Resolves what the user typed into the location of a feed's index:
    ///
    /// - `https://host` (no path) → `https://host/.well-known/trust/index.json`
    /// - `https://host/dir/` or `https://host/dir` → `…/dir/index.json`
    /// - `https://host/…/name.json` → as is
    /// - `file:///path` or an existing local path (a directory or an index file)
    /// - `example.com` (a bare domain) → `https://example.com/.well-known/trust/index.json`
    ///
    /// A URL with a user name or password (`https://user:pw@host/`) is
    /// refused, and the error shows it as `https://***@host/`: feeds are
    /// public, so `trust` never sends credentials, and never prints or
    /// stores them.
    pub fn parse(input: &str) -> Result<Self> {
        let input = input.trim();
        if input.starts_with('@') && !Path::new(input).exists() {
            bail!("`{input}`: contacts name people (DIDs), not feeds; give the feed's URL, domain or path instead");
        }
        if has_scheme(input) && has_userinfo(input) {
            bail!(
                "`{}`: feed URLs cannot carry a user name or password; feeds are public, so trust sends no \
                 credentials",
                redact_userinfo_in_message(input)
            );
        }
        if let Some(path) = strip_prefix_ignore_case(input, "file://") {
            return Self::local(Path::new(path));
        }
        for scheme in ["https://", "http://"] {
            if let Some(rest) = strip_prefix_ignore_case(input, scheme) {
                return web(&format!("{scheme}{rest}"), scheme.len());
            }
        }
        if has_scheme(input) {
            bail!("`{}`: only https://, http:// and file:// feeds are supported", redact_userinfo_in_message(input));
        }
        let path = Path::new(input);
        if path.exists() {
            return Self::local(path);
        }
        let looks_like_domain = !input.is_empty()
            && input.contains('.')
            && !input.starts_with('.')
            && input.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
        if looks_like_domain {
            return Ok(Self::Web(format!("https://{input}/{WELL_KNOWN_DIR}/{INDEX_FILE}")));
        }
        bail!("`{}` is not a URL, a domain, or an existing file or directory", redact_userinfo_in_message(input))
    }

    fn local(path: &Path) -> Result<Self> {
        let path = fs::canonicalize(path).with_context(|| format!("{}: no such file or directory", path.display()))?;
        if !path.is_dir() {
            return Ok(Self::Local(path));
        }
        let well_known = path.join(WELL_KNOWN_DIR).join(INDEX_FILE);
        if !path.join(INDEX_FILE).exists() && well_known.exists() {
            return Ok(Self::Local(well_known));
        }
        Ok(Self::Local(path.join(INDEX_FILE)))
    }

    /// The location's canonical name, as stored in `following.json`.
    pub fn name(&self) -> String {
        match self {
            Self::Web(url) => url.clone(),
            Self::Local(path) => format!("file://{}", path.display()),
        }
    }
}

/// The authority of `input` (what follows `scheme://`, or the start when
/// there is no scheme) up to the first `/`, `?` or `#`, and where it starts
/// (0 when there is no scheme).
/// A `://` after the first `/`, `?`, `#` or `@` is not a scheme's
/// (`user:pw@host/?next=https://x` has none).
fn authority(input: &str) -> (usize, &str) {
    let start = input.find("://").filter(|&i| !input[..i].contains(['/', '?', '#', '@'])).map_or(0, |i| i + 3);
    let rest = &input[start..];
    (start, rest.split(['/', '?', '#']).next().unwrap_or_default())
}

/// Where `input`'s user name and password are: the start of its authority
/// (see [`authority`]) and the index of the `@` that ends them, or `None`
/// when it has none.
///
/// The authority ends at the first `/`, `?` or `#`, and its user name and
/// password at its last `@`. A raw `/`, `?` or `#` in a password ends that
/// authority early, though (`https://user:pa/ss@host/`), so when what comes
/// before the first of them is not a host and port (`user:pa`), they run to
/// the last `@` of all. Input with no scheme is not a URL at all; there, a
/// `:` anywhere before the last `@` is enough (`https:/user:pw@host/`).
/// What still reads as a host and port is not caught: a password that is all
/// digits up to a raw `/` (`user:12/34@host`), or a bare user name with one
/// (`tok/en@host`); URL parsers read those as host `user` or `tok` too.
/// Nor is a raw `@` and then a raw `/` in a password (`user:p@ss/word@host`):
/// it ends at that `@`. Messages and printed `"feed"`s use
/// [`redact_userinfo_in_message`], which hides all of it.
/// An empty port (`https://example.com:/@alice`) is no user name, but only
/// when exactly `/` comes between it and that last `@`:
/// `https://first.last:/pw@host/`, `https://first.last:/pw/@host/` and
/// `https://first.last:#pw/@host/` are a user name and password. On Windows,
/// a `file://` URL's drive (`file://C:/x/@y`, or `file://C:\x\@y`, where
/// the drive ends at its `\`) is no user name either, when that last `@`
/// comes right after a `/` or `\`.
fn userinfo(input: &str) -> Option<(usize, usize)> {
    let (start, mut authority) = authority(input);
    let scheme = &input[..start];
    if let Some((drive, _)) =
        authority.split_at_checked(2).filter(|(drive, rest)| is_drive(scheme, drive) && rest.starts_with('\\'))
    {
        authority = drive;
    }
    if let Some(at) = authority.rfind('@') {
        return Some((start, start + at));
    }
    let last = start + input[start..].rfind('@')?;
    let shaped = if start == 0 {
        input[..last].contains(':')
    } else {
        let just_slash = &input[start + authority.len()..last] == "/";
        let after_slash = input[..last].ends_with(['/', '\\']);
        !(is_host_and_port(authority, just_slash) || after_slash && is_drive(scheme, authority))
    };
    shaped.then_some((start, last))
}

/// True if `authority` is a host with an optional numeric port
/// (`example.com`, `example.com:8443`, `[::1]:80`), not `user:pw`.
/// The port may be empty (RFC 3986 §3.2.3: `example.com:`) when
/// `empty_port` says so, and then only after an IP literal or a host with a
/// `.`, so `user:` still reads as a user name.
fn is_host_and_port(authority: &str, empty_port: bool) -> bool {
    let (host, after_host) = match authority.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((_, after)) => (None, after),
            None => return false,
        },
        None => authority.find(':').map_or((Some(authority), ""), |colon| {
            let (host, after) = authority.split_at(colon);
            (Some(host), after)
        }),
    };
    after_host.is_empty()
        || after_host.strip_prefix(':').is_some_and(|port| {
            port.bytes().all(|b| b.is_ascii_digit())
                && (!port.is_empty() || empty_port && host.is_none_or(|host| host.contains('.')))
        })
}

/// True if `authority`, after `scheme` (`file://`), is a Windows drive
/// (`C:`), as in `file://C:/x/@y` or `file://C:\x\@y`. Only on Windows:
/// elsewhere there are no drives, and `file://u:/pw/@host/x` is a user name
/// and password.
fn is_drive(scheme: &str, authority: &str) -> bool {
    cfg!(windows)
        && scheme.eq_ignore_ascii_case("file://")
        && matches!(authority.as_bytes(), [drive, b':'] if drive.is_ascii_alphabetic())
}

/// True if `input` starts with a URL scheme and then `://` (RFC 3986 §3.1:
/// a letter, then letters, digits, `+`, `-` or `.`), so `./w://d` is not a
/// URL but a path.
pub fn has_scheme(input: &str) -> bool {
    input.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    })
}

/// True if `input` has a user name or password (`user:pw@`).
fn has_userinfo(input: &str) -> bool {
    userinfo(input).is_some()
}

/// `input` with any user name and password replaced by `***`:
/// `https://user:pw@host/x` → `https://***@host/x`. Only the tests use it:
/// what `trust` prints goes through [`redact_userinfo_in_message`], which
/// also hides a password with a raw `@` and then a raw `/`.
#[cfg(test)]
pub fn redact_userinfo(input: &str) -> std::borrow::Cow<'_, str> {
    match userinfo(input) {
        Some((start, at)) => format!("{}***{}", &input[..start], &input[at..]).into(),
        None => input.into(),
    }
}

/// Like `redact_userinfo` (in the tests), for a message (an error, or a line on
/// stderr) or a printed `"feed"`, never a stored one: once `input` has a
/// user name or password, everything up to its last `@` is hidden. So a
/// password with a raw `@` and then a raw `/` (`https://user:p@ss/word@host/`)
/// shows as `https://***@host/`, not `https://***@ss/word@host/`. An `@` in
/// the path hides the host too (`https://u:pw@host/@alice` → `https://***@alice`):
/// that `pw@host/` could be the password, so this is the safe side.
/// A feed an older `trust` stored with a password that `userinfo` catches
/// is never pulled (its URL is refused), so hiding all of it costs no pull.
pub fn redact_userinfo_in_message(input: &str) -> std::borrow::Cow<'_, str> {
    match (userinfo(input), input.rfind('@')) {
        (Some((start, _)), Some(last)) => format!("{}***{}", &input[..start], &input[last..]).into(),
        _ => input.into(),
    }
}

/// `input` without any user name and password:
/// `https://user:pw@host/x`, or `https://***@host/x`, → `https://host/x`.
pub fn strip_userinfo(input: &str) -> std::borrow::Cow<'_, str> {
    match userinfo(input) {
        Some((start, at)) => format!("{}{}", &input[..start], &input[at + 1..]).into(),
        None => input.into(),
    }
}

fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &s[prefix.len()..])
}

fn web(url: &str, scheme_len: usize) -> Result<Location> {
    let url = url.split(['#', '?']).next().unwrap_or_default();
    let (authority, path) = match url[scheme_len..].find('/') {
        Some(slash) => url.split_at(scheme_len + slash),
        None => (url, ""),
    };
    // An empty port is the default one (RFC 3986 §6.2.3): `host:/` is `host/`.
    let authority = authority.strip_suffix(':').unwrap_or(authority);
    if authority.len() == scheme_len {
        bail!("`{url}` has no host");
    }
    let index = if path.is_empty() || path == "/" {
        format!("{authority}/{WELL_KNOWN_DIR}/{INDEX_FILE}")
    } else if Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
        format!("{authority}{path}")
    } else {
        format!("{authority}{}/{INDEX_FILE}", path.trim_end_matches('/'))
    };
    Ok(Location::Web(index))
}

/// A feed's files, as fetched.
#[derive(Debug)]
pub struct Fetched {
    /// The parsed `index.json`.
    pub index: Json,
    /// The exact text of `atoms.ndjson`, unless it was skipped because the
    /// index's digest had not changed.
    pub atoms: Option<String>,
    /// The index's `ETag`, if the server sent one.
    pub etag: Option<String>,
}

/// What a fetch found.
#[derive(Debug)]
pub enum Fetch {
    /// The server said the index has not changed (`304 Not Modified`).
    NotModified,
    /// New files.
    Fetched(Fetched),
}

/// The text of a followed local feed's file at `path` (its `index.json` or
/// `atoms.ndjson`). Only a regular file is read, and on Unix it is opened
/// without blocking, so a FIFO there is refused, never waited on (#402).
/// Its owner is not checked: a local feed may be another user's
/// ([`crate::io::open_any_owner_file`]). So, as for a web feed, at most
/// `limit` bytes are read ([`INDEX_LIMIT`], [`ATOMS_LIMIT`]): a larger
/// file, even a sparse one, is refused with an error naming it (#420).
fn read_local(path: &Path, limit: u64) -> Result<String> {
    use std::io::Read;
    let reading = || format!("reading {}", path.display());
    let Some(file) = crate::io::open_any_owner_file(path)? else {
        bail!("reading {}: there is no such file", path.display());
    };
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes).with_context(reading)?;
    if u64::try_from(bytes.len()).map_or(true, |len| len > limit) {
        bail!("reading {}: it is over the {} MiB limit for a feed's file", path.display(), limit / (1024 * 1024));
    }
    String::from_utf8(bytes).with_context(reading)
}

/// Fetches a feed. `cached` is what the last pull saw: its `ETag` is sent as
/// `If-None-Match`, and if the index still has the same digest, the atoms
/// are not downloaded again.
pub fn fetch(location: &Location, cached: Option<&Followed>) -> Result<Fetch> {
    match location {
        Location::Local(path) => {
            let index = read_index(&read_local(path, INDEX_LIMIT)?).with_context(|| path.display().to_string())?;
            let atoms_path = path.with_file_name(ATOMS_FILE);
            let atoms = if unchanged(&index, cached) { None } else { Some(read_local(&atoms_path, ATOMS_LIMIT)?) };
            Ok(Fetch::Fetched(Fetched { index, atoms, etag: None }))
        }
        Location::Web(url) => {
            if strip_prefix_ignore_case(url, "http://").is_some() {
                eprintln!(
                    "warning: {url} is plain http: anyone on the network can see or block this fetch (its atoms are \
                     still checked against their signatures); use https:// where the host supports it"
                );
            }
            let agent = crate::http::agent(Duration::from_secs(300), false)?;
            let etag = cached.and_then(|c| c.etag.as_deref()).filter(|etag| is_entity_tag(etag));
            let Some((body, etag)) = get(&agent, url, etag, INDEX_LIMIT)? else {
                return Ok(Fetch::NotModified);
            };
            let index = read_index(&body).with_context(|| url.clone())?;
            let atoms = if unchanged(&index, cached) {
                None
            } else {
                let atoms_url = format!("{}/{ATOMS_FILE}", url.rsplit_once('/').map_or(url.as_str(), |(dir, _)| dir));
                let (atoms, _) = get(&agent, &atoms_url, None, ATOMS_LIMIT)?
                    .with_context(|| format!("{atoms_url}: unexpected 304 Not Modified"))?;
                Some(atoms)
            };
            Ok(Fetch::Fetched(Fetched { index, atoms, etag }))
        }
    }
}

/// True if the index has the same atoms digest as the last pull, so the
/// atoms need not be fetched again. Digests compare as content IDs, so a
/// legacy `Qm…` digest remembered in `following.json` matches the same
/// digest written `bafkrei…`.
fn unchanged(index: &Json, cached: Option<&Followed>) -> bool {
    let parse = |s: &str| s.parse::<ContentId>().ok();
    let digest = index.pointer("/credentialSubject/atomsDigest").and_then(Json::as_str).and_then(parse);
    let last = cached.and_then(|c| c.digest.as_deref()).and_then(parse);
    digest.is_some() && digest == last
}

/// Parses an index. A leading BOM is dropped: the index's proof is checked
/// over the parsed JSON (JCS), so the BOM is not part of what it signs. The
/// atoms are never stripped: `atomsDigest` hashes their exact bytes.
fn read_index(text: &str) -> Result<Json> {
    trustgraph_core::json::from_str(crate::io::strip_bom(text)).context("index is not valid JSON")
}

/// The warning for a fetch of `requested` that redirects to a different,
/// plain `http://` URL, `landed` (which is shown without any password).
/// A plain `http://` `requested` was already warned about before the fetch.
fn redirect_warning(requested: &str, landed: &ureq::http::Uri) -> Option<String> {
    let same = requested.parse::<ureq::http::Uri>().is_ok_and(|uri| uri == *landed);
    (!same && landed.scheme_str().is_some_and(|scheme| scheme.eq_ignore_ascii_case("http"))).then(|| {
        format!(
            "warning: {requested} redirected to plain http ({}): anyone on the network can see or block this fetch \
             (its atoms are still checked against their signatures)",
            redact_userinfo_in_message(&landed.to_string())
        )
    })
}

/// Whether `etag` is an RFC 9110 entity-tag: `"…"` or `W/"…"`, with only
/// `etagc` characters between the quotes. Anything else, `*` above all
/// (which matches every version in `If-None-Match`), is never stored or
/// sent (#272).
fn is_entity_tag(etag: &str) -> bool {
    let opaque = etag.strip_prefix("W/").unwrap_or(etag);
    opaque.len() >= 2
        && opaque.starts_with('"')
        && opaque.ends_with('"')
        && opaque[1..opaque.len() - 1].bytes().all(|b| b == 0x21 || (0x23..=0x7e).contains(&b) || b >= 0x80)
}

/// GETs `url`. Returns `None` on `304 Not Modified`.
fn get(agent: &ureq::Agent, url: &str, etag: Option<&str>, limit: u64) -> Result<Option<(String, Option<String>)>> {
    let mut request = agent.get(url);
    if let Some(etag) = etag {
        request = request.header("If-None-Match", etag);
    }
    let mut response = request.call().map_err(crate::http::error).with_context(|| format!("fetching {url}"))?;
    if let Some(warning) = redirect_warning(url, ureq::ResponseExt::get_uri(&response)) {
        eprintln!("{warning}");
    }
    match response.status().as_u16() {
        200 => {}
        304 if etag.is_some() => return Ok(None),
        status => bail!("fetching {url}: HTTP {status}"),
    }
    let etag = response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .filter(|etag| is_entity_tag(etag))
        .map(str::to_owned);
    let body = crate::http::read_body(&mut response, limit).with_context(|| format!("reading {url}"))?;
    Ok(Some((body, etag)))
}

/// A feed you follow, and what the last pull saw.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Followed {
    /// The feed's index location (see [`Location::name`]).
    pub feed: String,
    /// The owner's DID, pinned on the first pull: a later index signed by
    /// anyone else is rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// When the last pulled index was published (its `validFrom`). Older
    /// indexes are rejected, so a feed can't be rolled back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<Timestamp>,
    /// The digest (`atomsDigest`, a CIDv1) of the last pulled
    /// `atoms.ndjson`. A legacy `Qm…` digest from an older `trust` is still
    /// understood.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// The index's `ETag`, sent back as `If-None-Match`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    /// When the feed was last pulled successfully.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pulled: Option<Timestamp>,
}

/// The feeds you follow, kept in `following.json` in the home directory.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Following {
    /// Followed feeds, in the order they were followed.
    pub feeds: Vec<Followed>,
}

impl Following {
    /// Loads the list. A missing file is an empty list. A FIFO or another
    /// file that is not a regular one is refused, and on Unix so is a file
    /// another user owns ([`crate::io::open_home_file`]).
    pub fn load(path: &Path) -> Result<Self> {
        Ok(crate::io::read_json_file(path)?.unwrap_or_default())
    }

    /// Saves the list, replacing the file atomically.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            crate::io::create_dir_keeping(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let mut json = serde_json::to_string_pretty(self)?;
        json.push('\n');
        crate::io::write_atomic(path, json.as_bytes(), crate::io::FileMode::Default)
            .with_context(|| format!("writing {}", path.display()))
    }

    /// Loads the list under its lock (`following.json.lock`, see
    /// [`crate::store::lock`]), lets `change` edit it, and saves it, so a
    /// `follow`, `unfollow` or `pull` in another process is never lost
    /// (#275). Nothing is saved when `change` fails.
    pub fn update<T>(path: &Path, change: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            crate::io::create_dir_keeping(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let _lock = crate::store::lock(path)?;
        let mut following = Self::load(path)?;
        let value = change(&mut following)?;
        following.save(path)?;
        Ok(value)
    }

    pub fn get(&self, feed: &str) -> Option<&Followed> {
        self.feeds.iter().find(|f| f.feed == feed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_entity_tags_are_kept() {
        for good in ["\"abc\"", "W/\"abc\"", "\"\""] {
            assert!(is_entity_tag(good), "{good}");
        }
        for bad in ["*", "abc", "\"abc", "W/abc", "\"a\"b\"", "\"a b\"", "w/\"abc\"", ""] {
            assert!(!is_entity_tag(bad), "{bad}");
        }
    }

    fn web_url(input: &str) -> String {
        match Location::parse(input).unwrap() {
            Location::Web(url) => url,
            Location::Local(path) => panic!("{input} parsed as {}", path.display()),
        }
    }

    #[test]
    fn resolves_urls_and_domains() {
        let well_known = "https://example.com/.well-known/trust/index.json";
        assert_eq!(web_url("example.com"), well_known);
        assert_eq!(web_url("https://example.com"), well_known);
        assert_eq!(web_url("HTTPS://example.com/"), well_known);
        assert_eq!(web_url("https://alice.github.io/trust"), "https://alice.github.io/trust/index.json");
        assert_eq!(web_url("https://alice.github.io/trust/"), "https://alice.github.io/trust/index.json");
        assert_eq!(web_url("https://h.example/f/feed.json?x=1"), "https://h.example/f/feed.json");
        assert_eq!(web_url("http://127.0.0.1:8080/feed"), "http://127.0.0.1:8080/feed/index.json");
        assert_eq!(web_url("localhost.test:8443"), "https://localhost.test:8443/.well-known/trust/index.json");
        for bad in ["@alice", "ftp://example.com", "https://", "not a thing", "./missing", "nodots"] {
            assert!(Location::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn warns_when_a_fetch_lands_on_plain_http() {
        let redirect_warning = |requested: &str, landed: &str| redirect_warning(requested, &landed.parse().unwrap());
        let https = "https://example.com/feed/index.json";
        let warning = redirect_warning(https, "http://user:hunter2@example.com/feed/index.json").unwrap();
        assert!(warning.contains("redirected to plain http (http://***@example.com/feed/index.json)"), "{warning}");
        assert!(redirect_warning(https, "http://EXAMPLE.com/x").is_some());
        assert!(redirect_warning(https, https).is_none());
        assert!(redirect_warning(https, "https://other.example/index.json").is_none());
        // Not redirected: the plain http URL was warned about before the fetch.
        assert!(redirect_warning("http://127.0.0.1:9/feed/index.json", "http://127.0.0.1:9/feed/index.json").is_none());
        // Redirected within plain http: the new URL is worth naming.
        assert!(redirect_warning("http://127.0.0.1:9/a/index.json", "http://127.0.0.1:9/b/index.json").is_some());
    }

    #[test]
    fn refuses_and_redacts_user_names_and_passwords() {
        for input in [
            "https://user:hunter2@example.com/feed",
            "http://user:hunter2@127.0.0.1:9/",
            "HTTPS://hunter2@example.com",
            "https://user:hunter2@",
            "file://user:hunter2@host/feed",
            "ftp://user:hunter2@example.com/",
            "https://us@er:hunter2@example.com/",
        ] {
            let err = Location::parse(input).expect_err(input).to_string();
            assert!(!err.contains("hunter2") && !err.contains("user:"), "{input}: {err}");
            assert!(err.contains("***@"), "{input}: {err}");
        }
        // A bare `user:pw@host` (no scheme) is not a URL; its error is redacted too.
        let err = Location::parse("user:hunter2@example.com").unwrap_err().to_string();
        assert!(!err.contains("hunter2"), "{err}");
        // An `@` past the host is a path, not a user name.
        assert_eq!(web_url("https://example.com/@alice/"), "https://example.com/@alice/index.json");
        assert_eq!(redact_userinfo("https://example.com/a@b"), "https://example.com/a@b");
        assert_eq!(redact_userinfo("https://example.com?a@b"), "https://example.com?a@b");
        assert_eq!(redact_userinfo("https://example.com#a@b"), "https://example.com#a@b");
        assert_eq!(redact_userinfo("https://u:p@h:1/x?y@z"), "https://***@h:1/x?y@z");
        // A URL in the query of a URL with no scheme does not hide its password.
        assert_eq!(redact_userinfo("u:hunter2@h/?next=https://x"), "***@h/?next=https://x");
        let err = Location::parse("u:hunter2@h/?next=https://x").unwrap_err().to_string();
        assert!(!err.contains("hunter2"), "{err}");
    }

    #[test]
    fn redacts_passwords_with_raw_delimiters_and_urls_without_a_scheme() {
        for (input, redacted) in [
            // A raw `/`, `?` or `#` in a password (see #162).
            ("https://user:hun/ter2@example.com/feed", "https://***@example.com/feed"),
            ("https://user:hun?ter2@example.com/feed", "https://***@example.com/feed"),
            ("https://user:hun#ter2@example.com/feed", "https://***@example.com/feed"),
            ("http://user:h/u?n#ter2@127.0.0.1:9/", "http://***@127.0.0.1:9/"),
            ("https://user:/hunter2@example.com", "https://***@example.com"),
            ("https://user:hun/ter2@example.com/@alice/", "https://***@alice/"),
            // No `://`, so not a URL at all (see #156).
            ("https:/user:hunter2@example.com/feed", "***@example.com/feed"),
            ("https:user:hunter2@example.com", "***@example.com"),
            ("htps//user:hunter2@example.com/feed", "***@example.com/feed"),
            ("user:hun/ter2@example.com", "***@example.com"),
        ] {
            assert_eq!(redact_userinfo(input), redacted, "{input}");
            assert_eq!(strip_userinfo(input), redacted.replace("***@", ""), "{input}");
            let err = Location::parse(input).expect_err(input).to_string();
            assert!(!err.contains("hun") && !err.contains("ter2"), "{input}: {err}");
            assert!(err.contains("***@"), "{input}: {err}");
        }
        // A host and port, then an `@` in the path, is no password.
        for input in ["https://example.com:8443/@alice/", "http://[::1]:8080/@a", "https://[::1]/@a", "example.com/@a"]
        {
            assert_eq!(redact_userinfo(input), input);
            assert_eq!(strip_userinfo(input), input);
        }
        assert_eq!(web_url("https://example.com:8443/@alice/"), "https://example.com:8443/@alice/index.json");
        assert_eq!(strip_userinfo("https://user:pw@example.com/x"), "https://example.com/x");
        assert_eq!(strip_userinfo("https://***@example.com/x"), "https://example.com/x");
    }

    #[test]
    fn resolves_local_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        assert_eq!(Location::parse(dir.path().to_str().unwrap()).unwrap(), Location::Local(root.join(INDEX_FILE)));

        let well_known = root.join(WELL_KNOWN_DIR);
        fs::create_dir_all(&well_known).unwrap();
        fs::write(well_known.join(INDEX_FILE), "{}").unwrap();
        let found = Location::parse(dir.path().to_str().unwrap()).unwrap();
        assert_eq!(found, Location::Local(well_known.join(INDEX_FILE)));

        let file_url = format!("file://{}", well_known.join(INDEX_FILE).display());
        assert_eq!(Location::parse(&file_url).unwrap(), found);
        assert_eq!(Location::parse(&found.name()).unwrap(), found, "names round-trip");
    }

    #[test]
    fn following_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("following.json");
        assert_eq!(Following::load(&path).unwrap().feeds.len(), 0);
        let mut following = Following::default();
        following.feeds.push(Followed { feed: "https://a.example/index.json".into(), ..Followed::default() });
        following.save(&path).unwrap();
        let loaded = Following::load(&path).unwrap();
        assert_eq!(loaded.feeds, following.feeds);
        assert!(loaded.get("https://a.example/index.json").is_some());
    }

    #[test]
    fn messages_hide_a_password_with_a_raw_at_then_a_raw_slash() {
        for (input, shown) in [
            ("https://user:p@ss/word@example.com/feed", "https://***@example.com/feed"),
            ("https://u:a@b/c@example.com/", "https://***@example.com/"),
            ("user:p@ss/word@example.com", "***@example.com"),
            ("https://user:pw@example.com/x", "https://***@example.com/x"),
        ] {
            assert_eq!(redact_userinfo_in_message(input), shown, "{input}");
            let err = Location::parse(input).expect_err(input).to_string();
            assert!(!err.contains("ss/word") && !err.contains("b/c") && !err.contains("pw"), "{input}: {err}");
            assert!(err.contains(shown), "{input}: {err}");
        }
        // No user name or password: nothing is hidden, `@` in the path or not.
        for input in ["https://example.com/@alice/", "https://example.com:8443/a@b", "/tmp/a@b"] {
            assert_eq!(redact_userinfo_in_message(input), input);
        }
    }

    #[test]
    fn an_empty_port_after_a_host_is_no_password() {
        // RFC 3986 §3.2.3 allows an empty port; it means the default one (see #189).
        for input in ["https://example.com:/@alice", "https://127.0.0.1:/@a", "http://[::1]:/@a"] {
            assert_eq!(redact_userinfo(input), input);
            assert_eq!(redact_userinfo_in_message(input), input);
            assert_eq!(strip_userinfo(input), input);
        }
        assert_eq!(web_url("https://example.com:/@alice"), "https://example.com/@alice/index.json");
        assert_eq!(web_url("https://example.com:"), "https://example.com/.well-known/trust/index.json");
        assert_eq!(web_url("https://example.com:/f/feed.json"), "https://example.com/f/feed.json");
        assert_eq!(web_url("http://[::1]:/@a"), "http://[::1]/@a/index.json");
        // A host with no `.` and an empty port still reads as a user name.
        for input in ["https://user:/hunter2@example.com", "https://localhost:/@alice"] {
            let err = Location::parse(input).expect_err(input).to_string();
            assert!(err.contains("user name or password"), "{input}: {err}");
        }
        assert!(Location::parse("https://:/x").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_file_url_with_a_windows_drive_has_no_user_name() {
        // `file://C:/x/@y` is the path `C:/x/@y`, not user `C` (see #189).
        for input in ["file://C:/x/@y", "FILE://c:/x/a@b/@y"] {
            assert_eq!(redact_userinfo(input), input);
            assert_eq!(redact_userinfo_in_message(input), input);
            if let Err(err) = Location::parse(input) {
                assert!(!err.to_string().contains("user name or password"), "{input}: {err}");
            }
        }
        // Not a drive: still a user name and password.
        for input in ["file://CD:/x/@y", "https://C:/x/@y", "file://u:p@host/x"] {
            assert!(Location::parse(input).expect_err(input).to_string().contains("user name or password"), "{input}");
        }
    }

    #[test]
    fn an_empty_port_or_a_drive_then_a_password_is_refused_and_hidden() {
        // An empty port or a drive is no user name only when the last `@`
        // comes right after a `/` (`example.com:/@alice`, `file://C:/x/@y`).
        // Otherwise it is a user name and a password, as before #189: never
        // sent (`first.last` resolved, `pw` in the path) nor printed.
        for (input, shown) in [
            ("https://first.last:/pw@host.example/", "https://***@host.example/"),
            ("https://first.last:/pw@host.example/feed", "https://***@host.example/feed"),
            ("http://127.0.0.1:/pw@host.example/", "http://***@host.example/"),
            ("file://u:/pw@host/x", "file://***@host/x"),
            ("FILE://C:/x/pw@host", "FILE://***@host"),
        ] {
            let err = format!("{:#}", Location::parse(input).expect_err(input));
            assert!(err.contains("user name or password") && err.contains(shown), "{input}: {err}");
            assert!(!err.contains("pw") && !err.contains("first.last") && !err.contains("u:/"), "{input}: {err}");
            assert_eq!(redact_userinfo_in_message(input), shown);
            assert!(!strip_userinfo(input).contains("pw"), "{input}");
        }
    }

    #[test]
    fn an_empty_port_then_a_password_ending_in_a_slash_is_refused_and_hidden() {
        // An empty port counts only when exactly `/` comes between the host
        // and the last `@`: a password that ends in a raw `/`, or starts
        // with a raw `#`, is still a password (`next` refused these).
        for input in ["https://first.last:/pw/@host.example/", "https://first.last:#pw/@host.example/"] {
            let err = format!("{:#}", Location::parse(input).expect_err(input));
            assert!(
                err.contains("user name or password") && err.contains("https://***@host.example/"),
                "{input}: {err}"
            );
            assert!(!err.contains("pw") && !err.contains("first.last"), "{input}: {err}");
            assert_eq!(redact_userinfo_in_message(input), "https://***@host.example/");
            assert!(!strip_userinfo(input).contains("pw"), "{input}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn a_drive_is_no_path_off_windows() {
        // A drive is read only on Windows: elsewhere `file://u:/pw/@host/x`
        // is user `u` and password `/pw/`, refused and hidden.
        for (input, shown) in [
            ("file://u:/pw/@host/x", "file://***@host/x"),
            ("file://C:/x/@y", "file://***@y"),
            (r"file://C:\x\@y", "file://***@y"),
        ] {
            let err = format!("{:#}", Location::parse(input).expect_err(input));
            assert!(err.contains("user name or password") && err.contains(shown), "{input}: {err}");
            assert!(!err.contains("pw") && !err.contains("u:/") && !err.contains("C:/"), "{input}: {err}");
            assert_eq!(redact_userinfo_in_message(input), shown);
        }
    }

    #[cfg(windows)]
    #[test]
    fn resolves_a_file_url_with_a_drive_and_an_at_in_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let feed = dir.path().join("@y");
        fs::create_dir(&feed).unwrap();
        let url = format!("file://{}", feed.display().to_string().replace('\\', "/"));
        let expected = Location::Local(fs::canonicalize(&feed).unwrap().join(INDEX_FILE));
        assert_eq!(Location::parse(&url).unwrap(), expected, "{url}");
    }

    #[cfg(windows)]
    #[test]
    fn a_file_url_with_a_drive_and_backslashes_has_no_user_name() {
        // `file://C:\x\@y`, as a Windows user pastes it, is the path
        // `C:\x\@y`, not user `C:\x\` (see #249).
        let dir = tempfile::tempdir().unwrap();
        let feed = dir.path().join("@y");
        fs::create_dir(&feed).unwrap();
        let url = format!("file://{}", feed.display());
        assert!(url.contains('\\'), "{url}");
        let expected = Location::Local(fs::canonicalize(&feed).unwrap().join(INDEX_FILE));
        assert_eq!(Location::parse(&url).unwrap(), expected, "{url}");
        for input in [r"file://C:\x\@y", r"FILE://c:\x\a@b\@y", r"file://C:\x/@y"] {
            assert_eq!(redact_userinfo(input), input);
            assert_eq!(redact_userinfo_in_message(input), input);
            assert_eq!(strip_userinfo(input), input);
            if let Err(err) = Location::parse(input) {
                assert!(!err.to_string().contains("user name or password"), "{input}: {err}");
            }
        }
        // As with `/`: a drive then a password is still refused and hidden.
        for (input, shown) in
            [(r"file://C:\x\pw@host", "file://***@host"), (r"file://C:\x/pw@host/y", "file://***@host/y")]
        {
            let err = format!("{:#}", Location::parse(input).expect_err(input));
            assert!(err.contains("user name or password") && err.contains(shown), "{input}: {err}");
            assert!(!err.contains("pw"), "{input}: {err}");
            assert_eq!(redact_userinfo_in_message(input), shown);
        }
    }

    #[test]
    fn a_file_url_with_a_user_name_is_refused_everywhere() {
        // The drive fix for #249 leaves a real user name refused on every platform.
        for (input, shown) in [("file://u:p@host/x", "file://***@host/x"), (r"file://u:p@host\x", r"file://***@host\x")]
        {
            let err = format!("{:#}", Location::parse(input).expect_err(input));
            assert!(err.contains("user name or password") && err.contains(shown), "{input}: {err}");
            assert!(!err.contains("u:p"), "{input}: {err}");
        }
    }

    #[test]
    fn only_a_scheme_then_colon_slash_slash_makes_a_url() {
        for url in ["https://x", "HTTP://x", "git+ssh://x", "a.b-c1://x", "file:///x"] {
            assert!(has_scheme(url), "{url}");
        }
        for path in ["./w://d/me:x@example.com", "w/://x", "1a://x", "://x", r"C:\x://y", "/a/b://c", "example.com"] {
            assert!(!has_scheme(path), "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_with_colon_slash_slash_in_it_is_no_url() {
        // See #191: `w://d` is a path when no scheme starts it.
        let dir = tempfile::tempdir().unwrap();
        let feed = dir.path().join("w:").join("d").join("me:x@example.com");
        fs::create_dir_all(&feed).unwrap();
        let typed = format!("{}/w://d/me:x@example.com", dir.path().display());
        let expected = Location::Local(fs::canonicalize(&feed).unwrap().join(INDEX_FILE));
        assert_eq!(Location::parse(&typed).unwrap(), expected, "{typed}");
        // Missing, it is not a URL either, and its error hides what may be a password.
        let err = Location::parse("./w://d/me:x@example.com").unwrap_err().to_string();
        assert!(err.contains("is not a URL") && !err.contains("me:x"), "{err}");
    }

    #[test]
    fn a_redirect_warning_hides_a_password_with_a_raw_at_then_a_raw_slash() {
        // See #188: `u:a@b/c@host` reads as user `u`, password `a`, host `b`
        // to a URL parser, but `a@b/c` may be the password.
        let landed = "http://u:a@b/c@example.com/x".parse().unwrap();
        let warning = redirect_warning("https://example.com/feed/index.json", &landed).unwrap();
        assert!(warning.contains("(http://***@example.com/x)"), "{warning}");
        assert!(!warning.contains("b/c") && !warning.contains("u:a"), "{warning}");
    }

    /// #402: a FIFO at a followed local feed's `index.json` or
    /// `atoms.ndjson` is refused at once, naming it: never waited on for a
    /// writer. Each fetch runs on its own thread, so one that blocks fails
    /// the test instead of hanging it.
    #[cfg(unix)]
    #[test]
    fn a_fifo_in_a_local_feed_is_refused_not_waited_on() {
        let dir = tempfile::tempdir().unwrap();
        let fifo_index = dir.path().join("a").join(INDEX_FILE);
        let fifo_atoms = dir.path().join("b").join(ATOMS_FILE);
        let regular_index = fifo_atoms.with_file_name(INDEX_FILE);
        for fifo in [&fifo_index, &fifo_atoms] {
            fs::create_dir_all(fifo.parent().unwrap()).unwrap();
            assert!(std::process::Command::new("mkfifo").arg(fifo).status().unwrap().success(), "mkfifo");
        }
        fs::write(&regular_index, "{}").unwrap();
        for (index, fifo) in [(fifo_index.clone(), &fifo_index), (regular_index, &fifo_atoms)] {
            let (sent, received) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                sent.send(fetch(&Location::Local(index), None).map(drop).map_err(|e| format!("{e:#}")))
            });
            let result = received.recv_timeout(Duration::from_secs(10));
            let err = result.unwrap_or_else(|_| panic!("{}: waited on the FIFO", fifo.display())).unwrap_err();
            assert!(err.contains(&format!("opening {}: it is not a regular file", fifo.display())), "{err}");
        }
    }

    /// #409 refuses a link at a file in the trust home, but a followed
    /// local feed is not one: its `index.json` and `atoms.ndjson` are
    /// still read through a symbolic link (`open_regular_or`, which follows).
    #[cfg(unix)]
    #[test]
    fn a_local_feed_is_read_through_symbolic_links() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        let feed = dir.path().join("feed");
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(&feed).unwrap();
        fs::write(real.join(INDEX_FILE), "{}").unwrap();
        fs::write(real.join(ATOMS_FILE), "the atoms\n").unwrap();
        for name in [INDEX_FILE, ATOMS_FILE] {
            std::os::unix::fs::symlink(real.join(name), feed.join(name)).unwrap();
        }
        let Fetch::Fetched(fetched) = fetch(&Location::Local(feed.join(INDEX_FILE)), None).unwrap() else {
            panic!("a local feed is never NotModified");
        };
        assert_eq!(fetched.atoms.as_deref(), Some("the atoms\n"));
    }

    /// #420: a followed local feed's files are read up to the web path's
    /// limits and no further. A larger `index.json` or `atoms.ndjson` (here
    /// sparse, as another user's could be at no cost to them) is refused,
    /// naming it, before it is read into memory.
    #[test]
    fn a_local_feed_over_the_size_limits_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let index = dir.path().join(INDEX_FILE);
        let atoms = dir.path().join(ATOMS_FILE);
        let local = Location::Local(index.clone());
        let refused = || format!("{:#}", fetch(&local, None).unwrap_err());
        fs::File::create(&index).unwrap().set_len(INDEX_LIMIT + 1).unwrap();
        let err = refused();
        assert!(err.contains(&format!("reading {}: it is over the 1 MiB limit", index.display())), "{err}");
        fs::write(&index, "{}").unwrap();
        fs::File::create(&atoms).unwrap().set_len(ATOMS_LIMIT).unwrap();
        let Fetch::Fetched(fetched) = fetch(&local, None).unwrap() else {
            panic!("a local feed is never NotModified");
        };
        let at_limit = usize::try_from(ATOMS_LIMIT).unwrap();
        assert_eq!(fetched.atoms.map(|text| text.len()), Some(at_limit), "a file at the limit is read");
        fs::OpenOptions::new().write(true).open(&atoms).unwrap().set_len(ATOMS_LIMIT + 1).unwrap();
        let err = refused();
        assert!(err.contains(&format!("reading {}: it is over the 64 MiB limit", atoms.display())), "{err}");
    }
}
