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
/// The largest `atoms.ndjson` we will read.
const ATOMS_LIMIT: u64 = 256 * 1024 * 1024;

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
        if input.contains("://") && has_userinfo(input) {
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
        if input.contains("://") {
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
/// it ends at that `@`. Messages use [`redact_userinfo_in_message`], which
/// hides all of it; a printed `"feed"` of one an older `trust` stored does not.
fn userinfo(input: &str) -> Option<(usize, usize)> {
    let (start, authority) = authority(input);
    if let Some(at) = authority.rfind('@') {
        return Some((start, start + at));
    }
    let last = start + input[start..].rfind('@')?;
    let shaped = if start == 0 { input[..last].contains(':') } else { !is_host_and_port(authority) };
    shaped.then_some((start, last))
}

/// True if `authority` is a host with an optional numeric port
/// (`example.com`, `example.com:8443`, `[::1]:80`), not `user:pw`.
fn is_host_and_port(authority: &str) -> bool {
    let after_host = match authority.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((_, after)) => after,
            None => return false,
        },
        None => authority.find(':').map_or("", |colon| &authority[colon..]),
    };
    after_host.is_empty()
        || after_host.strip_prefix(':').is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
}

/// True if `input` has a user name or password (`user:pw@`).
fn has_userinfo(input: &str) -> bool {
    userinfo(input).is_some()
}

/// `input` with any user name and password replaced by `***`, so neither
/// reaches a message: `https://user:pw@host/x` → `https://***@host/x`.
pub fn redact_userinfo(input: &str) -> std::borrow::Cow<'_, str> {
    match userinfo(input) {
        Some((start, at)) => format!("{}***{}", &input[..start], &input[at..]).into(),
        None => input.into(),
    }
}

/// Like [`redact_userinfo`], for a message (an error, or a line on
/// stderr), never a stored or printed `"feed"`: once `input` has a user
/// name or password, everything up to its last `@` is hidden. So a password
/// with a raw `@` and then a raw `/` (`https://user:p@ss/word@host/`) shows
/// as `https://***@host/`, not `https://***@ss/word@host/`. An `@` in the
/// path hides the host too (`https://u:pw@host/@alice` → `https://***@alice`),
/// which is the safe side for a message.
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
    if authority.len() == scheme_len {
        bail!("`{url}` has no host");
    }
    let index = if path.is_empty() || path == "/" {
        format!("{authority}/{WELL_KNOWN_DIR}/{INDEX_FILE}")
    } else if Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
        url.to_owned()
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

/// Fetches a feed. `cached` is what the last pull saw: its `ETag` is sent as
/// `If-None-Match`, and if the index still has the same digest, the atoms
/// are not downloaded again.
pub fn fetch(location: &Location, cached: Option<&Followed>) -> Result<Fetch> {
    match location {
        Location::Local(path) => {
            let index = read_index(&fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?)
                .with_context(|| path.display().to_string())?;
            let atoms_path = path.with_file_name(ATOMS_FILE);
            let atoms = if unchanged(&index, cached) {
                None
            } else {
                Some(fs::read_to_string(&atoms_path).with_context(|| format!("reading {}", atoms_path.display()))?)
            };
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
            let etag = cached.and_then(|c| c.etag.as_deref());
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
    let etag = response.headers().get("etag").and_then(|v| v.to_str().ok()).map(str::to_owned);
    let body = response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
        .map_err(crate::http::error)
        .with_context(|| format!("reading {url}"))?;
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
    /// Loads the list. A missing file is an empty list.
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(json) => {
                trustgraph_core::json::from_str_as(&json).with_context(|| format!("parsing {}", path.display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Saves the list, replacing the file atomically.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let mut json = serde_json::to_string_pretty(self)?;
        json.push('\n');
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).with_context(|| format!("writing {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))
    }

    pub fn get(&self, feed: &str) -> Option<&Followed> {
        self.feeds.iter().find(|f| f.feed == feed)
    }

    pub fn get_mut(&mut self, feed: &str) -> Option<&mut Followed> {
        self.feeds.iter_mut().find(|f| f.feed == feed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
