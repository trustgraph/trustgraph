//! Resolving DIDs: `did:key` locally, `did:web` and `did:webvh` over HTTPS,
//! with an on-disk cache.
//!
//! Fetching is all this module does. Every document and log is verified by
//! `trustgraph-core`, including those read back from the cache, so a
//! tampered cache can't make a forged credential verify.
//!
//! A signature that fails against a cached `did:web` or `did:webvh` gets
//! one more chance per run: the DID is fetched again and the signature
//! checked again ([`Resolver::with_resolved`]), so a key rotation shows up
//! as soon as it is used, not when the cache expires.
//!
//! Each `did:web` or `did:webvh` is resolved at most once per run: the
//! outcome, a failure included, is remembered until the command exits
//! ([`Resolver::resolve`]), so N credentials from one issuer cost one
//! lookup even when the cache can't be written.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use trustgraph_core::api::Verification;
use trustgraph_core::did::web::WebDid;
use trustgraph_core::did::webvh::{self, DidLog};
use trustgraph_core::did::{self, DidDocument, Method, Resolved};
use trustgraph_core::{ContentId, Did, TrustAtom, api, credential, jose};

use crate::did::Signer;
use crate::home::Home;

/// Largest document or log accepted.
const MAX_BODY: u64 = 8 * 1024 * 1024;
/// How long a fetched did:web document is used before fetching it again.
const WEB_TTL: SignedDuration = SignedDuration::from_secs(3600);
/// For tests only: fetch from this loopback origin instead of `https://<domain>`.
pub const ORIGIN_OVERRIDE_ENV: &str = "TRUST_DID_TEST_ORIGIN";

/// What the cache keeps for a DID: the raw bytes, as fetched.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cached {
    did: String,
    fetched: Timestamp,
    body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    witness: Option<String>,
}

#[derive(Debug)]
pub struct Resolver {
    home: Home,
    cache_dir: PathBuf,
    offline: bool,
    origin_override: Option<String>,
    /// Built on the first fetch, so a run that never fetches (offline, or
    /// `did:key` only) never reads the HTTP settings.
    agent: OnceCell<ureq::Agent>,
    /// DIDs fetched over the network in this run (or attempted).
    fetched: RefCell<HashSet<String>>,
    /// DIDs whose next resolution skips the cache (and `resolved`).
    bypass_cache: RefCell<HashSet<String>>,
    /// What each `did:web` and `did:webvh` resolved to in this run, or why
    /// it did not resolve. Shared, so a hit costs a reference count, not a
    /// copy of a whole `did:webvh` log.
    resolved: RefCell<HashMap<String, Result<Rc<Resolved>, String>>>,
}

impl Resolver {
    pub fn new(home: &Home, offline: bool) -> Result<Self> {
        let origin_override = std::env::var(ORIGIN_OVERRIDE_ENV).ok().filter(|o| !o.is_empty());
        if origin_override.as_deref().is_some_and(|origin| !is_loopback_origin(origin)) {
            bail!(
                "{ORIGIN_OVERRIDE_ENV} must be a loopback http:// origin, such as http://127.0.0.1:8080, with no \
                 user name or path (it is for tests)"
            );
        }
        Ok(Self {
            home: home.clone(),
            cache_dir: home.cache_dir().join("did"),
            offline,
            origin_override,
            agent: OnceCell::new(),
            fetched: RefCell::default(),
            bypass_cache: RefCell::default(),
            resolved: RefCell::default(),
        })
    }

    /// Whether the network is off limits (`--offline`).
    pub fn offline(&self) -> bool {
        self.offline
    }

    /// Resolves `did` and checks a signature with `check`. If that fails
    /// against a copy of a `did:web` or `did:webvh` read from the cache, the
    /// DID is fetched again and checked once more: its keys may have been
    /// rotated since it was cached. At most one such refetch per DID per
    /// run, and never offline.
    pub fn with_resolved<T>(&self, did: &str, check: impl Fn(&Resolved) -> Result<T>) -> Result<T> {
        let first = self.resolve(did).and_then(|resolved| check(&resolved));
        let remote = Method::of(did).is_ok_and(|m| m == Method::Web || m == Method::WebVh);
        match first {
            Err(_) if remote && !self.offline && !self.fetched.borrow().contains(did) => {
                self.bypass_cache.borrow_mut().insert(did.to_owned());
                check(&*self.resolve(did)?)
            }
            result => result,
        }
    }

    /// Resolves any supported DID (`did:key`, `did:web`, `did:webvh`).
    ///
    /// A `did:web` or `did:webvh` is looked up once per run: later calls
    /// get the same document, or the same error, without touching the cache
    /// or the network. Only [`Self::with_resolved`]'s one refetch after a
    /// failed signature looks it up again; if that refetch fails, the
    /// earlier outcome stands.
    ///
    /// The result is shared with the memo: a repeat lookup hands out the
    /// same value, without copying it.
    pub fn resolve(&self, did: &str) -> Result<Rc<Resolved>> {
        let (did, rest) = did::split_did_url(did);
        if !rest.is_empty() {
            bail!("expected a DID, not a DID URL: `{did}{rest}`");
        }
        let method = Method::of(did)?;
        match method {
            Method::Key => return Ok(Rc::new(Resolved::did_key(&did.parse::<Did>()?))),
            Method::Web | Method::WebVh => {}
            _ => bail!("cannot resolve `{did}`: only did:key, did:web and did:webvh are supported"),
        }
        let refetch = self.bypass_cache.borrow().contains(did);
        if !refetch {
            if let Some(outcome) = self.resolved.borrow().get(did) {
                return outcome.clone().map_err(|err| anyhow!(err));
            }
        }
        let outcome =
            if method == Method::Web { self.resolve_web(did) } else { self.resolve_webvh(did).map(Resolved::Log) };
        let outcome = outcome.map(Rc::new).map_err(|err| self.explain_own_did(did, err));
        let mut resolved = self.resolved.borrow_mut();
        if outcome.is_ok() || !refetch || !resolved.contains_key(did) {
            resolved.insert(did.to_owned(), outcome.as_ref().map_err(|err| format!("{err:#}")).cloned());
        }
        outcome
    }

    /// Adds the likely cause to a failed lookup of the user's own DID: a
    /// key in this home signs for it (as `trust atom --key NAME` would), so
    /// it is most likely not published yet.
    fn explain_own_did(&self, did: &str, err: anyhow::Error) -> anyhow::Error {
        if self.offline {
            return err;
        }
        let own = self.home.list_keys().unwrap_or_default().into_iter().find_map(|(name, _)| {
            let identity = self.home.load_identity(&name).ok().flatten()?;
            let signs = identity.did == did && Signer::load(&self.home, &name).is_ok_and(|s| s.did() == did);
            signs.then_some(name)
        });
        match own {
            Some(name) => err.context(format!(
                "{did} is your own DID (key `{name}`): it is not published yet, or its host is unreachable"
            )),
            None => err,
        }
    }

    fn resolve_web(&self, did: &str) -> Result<Resolved> {
        let parse = |body: &str| -> Result<DidDocument> {
            let json = trustgraph_core::json::from_str(crate::io::strip_bom(body)).context("did.json is not JSON")?;
            let doc = DidDocument::from_json(&json)?;
            if doc.id != did {
                bail!("did.json is for `{}`, not `{did}`", doc.id);
            }
            Ok(doc)
        };
        let fresh = |c: &Cached, _: &DidDocument| Timestamp::now().duration_since(c.fetched) < WEB_TTL;
        if let Some(document) = self.cached(did, fresh, |c| parse(&c.body))? {
            return Ok(Resolved::Document(Box::new(document)));
        }
        let url = did.parse::<WebDid>()?.document_url();
        self.fetched.borrow_mut().insert(did.to_owned());
        let body = self.fetch(&url)?.ok_or_else(|| anyhow!("{did}: {url} was not found"))?;
        let entry = Cached { did: did.to_owned(), fetched: Timestamp::now(), body, witness: None };
        let document = parse(&entry.body).with_context(|| format!("resolving {did} from {url}"))?;
        self.store(&entry);
        Ok(Resolved::Document(Box::new(document)))
    }

    fn resolve_webvh(&self, did: &str) -> Result<DidLog> {
        let verify = |c: &Cached| {
            #[cfg(test)]
            tests::VERIFIED_LOGS.with(|n| n.set(n.get() + 1));
            webvh::verify_log(did, &c.body, c.witness.as_deref(), Some(Timestamp::now()))
        };
        // A cached log is verified once per lookup (#274): its freshness
        // reads the TTL from the log already verified.
        let fresh = |c: &Cached, log: &DidLog| {
            Timestamp::now().duration_since(c.fetched)
                < SignedDuration::from_secs(i64::try_from(log.parameters().ttl).unwrap_or(i64::MAX))
        };
        if let Some(log) = self.cached(did, fresh, |c| verify(c).map_err(Into::into))? {
            return Ok(log);
        }
        let web: WebDid = did.parse()?;
        let url = web.document_url();
        self.fetched.borrow_mut().insert(did.to_owned());
        let body = self.fetch(&url)?.ok_or_else(|| anyhow!("{did}: {url} was not found"))?;
        // A leading BOM is dropped, as from a `--log FILE` (see #246): each
        // entry's hash covers its parsed JSON, not the file's bytes.
        let body = crate::io::strip_bom(&body).to_owned();
        let witness = if webvh::uses_witnesses(&body) { self.fetch(&web.file_url("did-witness.json"))? } else { None };
        let witness = witness.map(|w| crate::io::strip_bom(&w).to_owned());
        let entry = Cached { did: did.to_owned(), fetched: Timestamp::now(), body, witness };
        let log = verify(&entry).with_context(|| format!("resolving {did} from {url}"))?;
        Ok(self.store_webvh(&entry, log, &format!("{url} served")))
    }

    /// Verifies a `did:webvh` log given by the user (for example, from a
    /// file), and caches it so that later offline verification can use it.
    /// Later lookups of `did` in this run share the returned value.
    ///
    /// As with a fetched log, a log that does not extend the cached one is
    /// not used: the cached log is kept, and returned ([`Self::store_webvh`]).
    pub fn add_webvh_log(&self, did: &str, log: String, witness: Option<String>) -> Result<Rc<Resolved>> {
        let verified = webvh::verify_log(did, &log, witness.as_deref(), Some(Timestamp::now()))?;
        let entry = Cached { did: did.to_owned(), fetched: Timestamp::now(), body: log, witness };
        let verified = self.store_webvh(&entry, verified, "the given log is");
        let resolved = Rc::new(Resolved::Log(verified));
        self.resolved.borrow_mut().insert(did.to_owned(), Ok(Rc::clone(&resolved)));
        Ok(resolved)
    }

    /// Caches a verified `did:webvh` log, `log` (verified from `entry`), and
    /// returns the log to use. When the cache already holds a log for the DID
    /// that verifies, `log` replaces it only if it extends it: it holds every
    /// cached version, with the same version ids (and so the same entry
    /// hashes), in the same places. Otherwise the host (or the user) gave a
    /// shorter or rewritten history, which could bring back a rotated-out
    /// key: the cached log is kept and returned, and a warning names `source`.
    fn store_webvh(&self, entry: &Cached, log: DidLog, source: &str) -> DidLog {
        let did = &entry.did;
        let prior = self
            .read_cache(did)
            .and_then(|c| webvh::verify_log(did, &c.body, c.witness.as_deref(), Some(Timestamp::now())).ok());
        if let Some(prior) = prior.filter(|prior| !extends(&log, prior)) {
            eprintln!(
                "warning: {did}: {source} a log that does not extend the cached one (it is shorter, or its history \
                 was rewritten: version {} instead of {}); keeping the cached log. If the cached log is the \
                 fork, drop it with `trust did forget {did}` and resolve again",
                log.latest().version_id,
                prior.latest().version_id,
            );
            return prior;
        }
        self.store(entry);
        log
    }

    /// The cache entry for `did`, if there is one that parses. Not verified.
    fn read_cache(&self, did: &str) -> Option<Cached> {
        fs::read_to_string(self.cache_path(did))
            .ok()
            .and_then(|json| crate::io::parse_json_file::<Cached>(&json).ok())
            .filter(|c| c.did == did)
    }

    /// What a usable cache entry holds, as `valid` read it (once): a fresh
    /// entry, or (offline) any valid one. Online with a stale entry, returns
    /// `None` so the DID is fetched again.
    fn cached<T>(
        &self,
        did: &str,
        fresh: impl Fn(&Cached, &T) -> bool,
        valid: impl Fn(&Cached) -> Result<T>,
    ) -> Result<Option<T>> {
        let entry = self.read_cache(did).and_then(|c| valid(&c).ok().map(|value| (c, value)));
        let bypass = self.bypass_cache.borrow_mut().remove(did);
        match entry {
            Some(_) if bypass && !self.offline => Ok(None),
            Some((entry, value)) if self.offline || fresh(&entry, &value) => Ok(Some(value)),
            None if self.offline => bail!(
                "offline: {did} is not in the cache (resolve it once online, or use `trust did resolve {did} --log FILE`)"
            ),
            _ => Ok(None),
        }
    }

    /// Drops `did`'s cache entry, so the next lookup fetches it again and
    /// takes whatever log the host serves (#292). Returns whether there was
    /// one. The way out when a forked `did:webvh` log was cached first.
    pub fn forget(&self, did: &str) -> Result<bool> {
        let path = self.cache_path(did);
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
        }
    }

    fn cache_path(&self, did: &str) -> PathBuf {
        self.cache_dir.join(format!("{}.json", ContentId::of_bytes(did.as_bytes())))
    }

    /// Caching is best effort: a failure only costs a fetch next time.
    fn store(&self, entry: &Cached) {
        let path = self.cache_path(&entry.did);
        let written = fs::create_dir_all(&self.cache_dir)
            .and_then(|()| fs::write(&path, serde_json::to_vec(entry).unwrap_or_default()));
        if let Err(e) = written {
            eprintln!("warning: could not cache {}: {e}", entry.did);
        }
    }

    /// The HTTP agent, built on first use.
    fn agent(&self) -> Result<&ureq::Agent> {
        if let Some(agent) = self.agent.get() {
            return Ok(agent);
        }
        let agent = crate::http::agent(Duration::from_secs(20), self.origin_override.is_none())?;
        Ok(self.agent.get_or_init(|| agent))
    }

    /// GETs `url`. `Ok(None)` if it does not exist (404 or 410).
    fn fetch(&self, url: &str) -> Result<Option<String>> {
        if self.offline {
            bail!("offline: not fetching {url}");
        }
        let target = match &self.origin_override {
            Some(origin) => {
                let path_at =
                    url.find("://").and_then(|i| url[i + 3..].find('/').map(|j| i + 3 + j)).unwrap_or(url.len());
                format!("{origin}{}", &url[path_at..])
            }
            None => url.to_owned(),
        };
        let mut response =
            self.agent()?.get(&target).call().map_err(crate::http::error).with_context(|| format!("fetching {url}"))?;
        let status = response.status().as_u16();
        if status == 404 || status == 410 {
            return Ok(None);
        }
        if !(200..300).contains(&status) {
            bail!("fetching {url}: HTTP {status}");
        }
        let body = crate::http::read_body(&mut response, MAX_BODY).with_context(|| format!("reading {url}"))?;
        Ok(Some(body))
    }

    /// Verifies a signed credential from any supported issuer, resolving
    /// the issuer's DID if it is not a `did:key`. A JSON string is a
    /// `vc+jwt` ([`Self::verify_vc_jwt`]).
    pub fn verify(&self, credential: &Json) -> Verification {
        if let Json::String(jwt) = credential {
            return self.verify_vc_jwt(jwt);
        }
        let issuer = match credential::from_credential(credential) {
            Ok(atom) => atom.source,
            Err(_) => return api::verify(credential),
        };
        if Method::of(&issuer).is_ok_and(|m| m == Method::Key) {
            return api::verify(credential);
        }
        match self.verify_resolved(credential, &issuer) {
            Ok((id, atom)) => Verification {
                valid: true,
                id: Some(id.to_string()),
                credential_id: credential::credential_id(credential).ok().map(|id| id.to_string()),
                issuer: Some(atom.source.clone()),
                atom: Some(atom),
                error: None,
            },
            Err(err) => Verification {
                valid: false,
                id: None,
                credential_id: None,
                issuer: None,
                atom: None,
                error: Some(format!("{err:#}")),
            },
        }
    }

    fn verify_resolved(&self, credential: &Json, issuer: &str) -> Result<(ContentId, TrustAtom)> {
        let atom = self.with_resolved(issuer, |resolved| {
            Ok(did::verify_atom_with(credential, &resolved.document_for(credential)?)?)
        })?;
        Ok((atom.id()?, atom))
    }

    /// Verifies an `application/vc+jwt` from any supported issuer, with the
    /// same key lookup as Data Integrity credentials: `did:key` offline,
    /// `did:web` and `did:webvh` through their resolved DID documents (for
    /// `did:webvh`, the version in force at the credential's `validFrom`).
    pub fn verify_vc_jwt(&self, jwt: &str) -> Verification {
        let issuer = match jose::claimed_issuer(jwt) {
            Some(issuer) if !Method::of(&issuer).is_ok_and(|m| m == Method::Key) => issuer,
            _ => return api::verify_vc_jwt(jwt),
        };
        let checked = self
            .with_resolved(&issuer, |resolved| {
                Ok(jose::verify_with(jwt, &resolved.document_at(jose::signed_at(jwt))?)?)
            })
            .and_then(|verified| Ok((verified.atom.id()?, verified.atom)));
        match checked {
            Ok((id, atom)) => Verification {
                valid: true,
                id: Some(id.to_string()),
                credential_id: Some(jose::credential_id(jwt).to_string()),
                issuer: Some(atom.source.clone()),
                atom: Some(atom),
                error: None,
            },
            Err(err) => Verification {
                valid: false,
                id: None,
                credential_id: None,
                issuer: None,
                atom: None,
                error: Some(format!("{err:#}")),
            },
        }
    }
}

/// Whether `new` extends `old`: it holds every version of `old`, with the
/// same version id (`<number>-<entryHash>`) at the same place. Each entry
/// hash covers the one before it, so this pins the whole shared history.
/// True if `origin` is a loopback `http://` origin: a scheme, a host of
/// `127.0.0.1`, `localhost` or `[::1]` and an optional port, and nothing
/// else (no user name, which could hide another host, and no path) (#277).
fn is_loopback_origin(origin: &str) -> bool {
    let Ok(uri) = origin.parse::<ureq::http::Uri>() else { return false };
    let Some(authority) = uri.authority() else { return false };
    uri.scheme_str() == Some("http")
        && origin.strip_prefix("http://") == Some(authority.as_str())
        && !authority.as_str().contains('@')
        && matches!(authority.host(), "127.0.0.1" | "localhost" | "[::1]")
}

fn extends(new: &DidLog, old: &DidLog) -> bool {
    new.versions.len() >= old.versions.len()
        && old
            .versions
            .iter()
            .zip(&new.versions)
            .all(|(old, new)| old.version_number == new.version_number && old.version_id == new.version_id)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Panicking is how tests fail.

    use super::*;
    use trustgraph_core::Keypair;

    thread_local! {
        /// How many times this thread verified a `did:webvh` log in
        /// [`Resolver::resolve_webvh`].
        pub(super) static VERIFIED_LOGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A fork of the cached log, the same length but with a different last
    /// version, does not replace it, through `add_webvh_log` (the path a
    /// refetch shares, [`Resolver::store_webvh`]) or in [`extends`] (#270).
    #[test]
    fn a_forked_webvh_log_of_the_same_length_never_replaces_the_cached_one() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let (first, second) = (Keypair::from_seed(&[1; 32]), Keypair::from_seed(&[2; 32]));
        let created: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        let (did, v1) = webvh::create_identity("example.com", &first, &[], false, created).unwrap();
        let at = |day: i64| created.checked_add(SignedDuration::from_hours(24 * day)).unwrap();
        let cached = webvh::rotate_identity(&did, &v1, &first, &second, None, at(1)).unwrap();
        let fork = webvh::rotate_identity(&did, &v1, &first, &second, None, at(2)).unwrap();
        let (cached_log, fork_log) = (
            webvh::verify_log(&did, &cached, None, None).unwrap(),
            webvh::verify_log(&did, &fork, None, None).unwrap(),
        );
        assert_eq!(cached_log.versions.len(), fork_log.versions.len());
        assert_ne!(cached_log.latest().version_id, fork_log.latest().version_id);
        assert!(!extends(&fork_log, &cached_log), "same length, different versionId");
        assert!(extends(&cached_log, &cached_log));

        let resolver = Resolver::new(&home, true).unwrap();
        resolver.add_webvh_log(&did, cached.clone(), None).unwrap();
        let kept = resolver.add_webvh_log(&did, fork, None).unwrap();
        let Resolved::Log(kept) = &*kept else { panic!("a did:webvh resolves to a log") };
        assert_eq!(kept.latest().version_id, cached_log.latest().version_id, "the cached log is used");
        assert_eq!(resolver.read_cache(&did).unwrap().body, cached, "and stays in the cache");
    }

    /// A repeat lookup of a `did:webvh` shares the memo's value: no copy of
    /// the verified log per hit (#187).
    #[test]
    fn repeat_lookups_share_the_memoized_log() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let keypair = Keypair::from_seed(&[7; 32]);
        let (did, log) = webvh::create_identity("example.com", &keypair, &[], false, Timestamp::now()).unwrap();
        let resolver = Resolver::new(&home, true).unwrap();

        let added = resolver.add_webvh_log(&did, log, None).unwrap();
        let first = resolver.resolve(&did).unwrap();
        let second = resolver.resolve(&did).unwrap();
        assert!(matches!(*first, Resolved::Log(_)));
        assert!(Rc::ptr_eq(&added, &first), "the lookup shares what add_webvh_log memoized");
        assert!(Rc::ptr_eq(&first, &second), "a repeat lookup shares the first one's value");

        // A lookup that reads the log itself (here from the cache, offline)
        // stores the very value it returns: the second lookup, a memo hit,
        // shares it rather than a copy (#264).
        let fresh = Resolver::new(&home, true).unwrap();
        let looked_up = fresh.resolve(&did).unwrap();
        let hit = fresh.resolve(&did).unwrap();
        assert!(matches!(*looked_up, Resolved::Log(_)));
        assert!(!Rc::ptr_eq(&looked_up, &first), "a new resolver has its own memo");
        assert!(Rc::ptr_eq(&looked_up, &hit), "the memo keeps the first lookup's value, not a copy");
    }

    /// A lookup that reads a `did:webvh` log from the cache verifies it once,
    /// not once to check it, again for its TTL and again to return it (#274).
    #[test]
    fn a_cached_webvh_log_is_verified_once_per_lookup() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let keypair = Keypair::from_seed(&[9; 32]);
        let (did, log) = webvh::create_identity("example.com", &keypair, &[], false, Timestamp::now()).unwrap();
        Resolver::new(&home, true).unwrap().add_webvh_log(&did, log, None).unwrap();
        for offline in [true, false] {
            let resolver = Resolver::new(&home, offline).unwrap();
            VERIFIED_LOGS.with(|n| n.set(0));
            assert!(matches!(*resolver.resolve(&did).unwrap(), Resolved::Log(_)), "offline: {offline}");
            assert_eq!(VERIFIED_LOGS.with(std::cell::Cell::get), 1, "offline: {offline}");
        }
    }

    /// Only a loopback `http://` origin, with no user name or path, may
    /// stand in for a DID's host (#277).
    #[test]
    fn the_test_origin_must_be_loopback_with_no_user_name() {
        for good in ["http://127.0.0.1:8080", "http://localhost:1", "http://[::1]:9", "http://localhost"] {
            assert!(is_loopback_origin(good), "{good}");
        }
        for bad in [
            "http://localhost:@evil.example",
            "http://127.0.0.1:x@evil.example",
            "http://localhost@evil.example:80",
            "http://127.0.0.1.evil.example:80",
            "https://127.0.0.1:8080",
            "http://127.0.0.1:8080/path",
            "http://evil.example",
            "127.0.0.1:8080",
        ] {
            assert!(!is_loopback_origin(bad), "{bad}");
        }
    }
}
