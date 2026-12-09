//! Resolving DIDs: `did:key` locally, `did:web` and `did:webvh` over HTTPS,
//! with an on-disk cache.
//!
//! Fetching is all this module does. Every document and log is verified by
//! `trustgraph-core`, including those read back from the cache, so a
//! tampered `did:webvh` log in the cache can't make a forged credential
//! verify. A `did:web` document is not self-certifying: the cache is only
//! as trustworthy as whoever can write it. On Unix, a cache entry (or the
//! cache directory) another user owns, planted in a shared `--home`, is
//! skipped with a warning and the DID is fetched again (#391, S-5); so is
//! the whole cache when another user owns `cache/` or the trust home, or
//! `cache/` is a link (#405). A refused `did:webvh` entry that is a regular
//! file fails the lookup instead: it may be the log a new one must extend
//! (#438).
//!
//! A signature that fails against a cached `did:web` or `did:webvh` gets
//! one more chance per run: the DID is fetched again and the signature
//! checked again ([`Resolver::with_resolved`]), so a key rotation shows up
//! as soon as it is used, not when the cache expires.
//!
//! Each `did:web` or `did:webvh` is resolved at most once per run: the
//! outcome, a failure included, is remembered until the command exits
//! ([`Resolver::resolve`]), so N credentials from one issuer cost one
//! lookup even when the cache can't be written. The documents a run keeps
//! (for a `did:webvh`, its whole log) have a total budget
//! ([`MEMO_BUDGET`], #469): past it, the oldest are dropped and looked up
//! again when next used, so a lookup never fails for the budget (#481).

use std::borrow::{Borrow, Cow};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use trustgraph_core::api::Verification;
use trustgraph_core::did::web::WebDid;
use trustgraph_core::did::webvh::{self, DidLog};
use trustgraph_core::did::{self, DidDocument, IndexedDocument, Method, Resolved};
use trustgraph_core::jose::Verified;
use trustgraph_core::{ContentId, Did, TrustAtom, api, credential, jose};

use crate::did::Signer;
use crate::home::Home;

/// Largest document or log accepted.
const MAX_BODY: u64 = 8 * 1024 * 1024;
/// How long a fetched did:web document is used before fetching it again.
const WEB_TTL: SignedDuration = SignedDuration::from_secs(3600);
/// The longest a cached did:webvh log is used online before fetching it
/// again, whatever its `ttl` (up to 2^31 s) says (#344, S-5): an issuer's
/// rotation or deactivation shows within a day.
const MAX_WEBVH_TTL: SignedDuration = SignedDuration::from_secs(24 * 3600);
/// For tests only: fetch from this loopback origin instead of `https://<domain>`.
pub const ORIGIN_OVERRIDE_ENV: &str = "TRUST_DID_TEST_ORIGIN";
/// The most bytes of DID documents, as JSON ([`weight`]), one run keeps
/// (#469, S-2): two documents at [`MAX_BODY`]. Each `did:web` or
/// `did:webvh` resolved is kept (the memo, and the index of each document
/// a signature was checked against), and a parsed document takes many
/// times its size in memory. A lookup that would pass the budget drops the
/// documents kept longest until it fits ([`Resolver::charge`]); a dropped
/// DID is looked up again when next used. A lookup never fails for the
/// budget (#481): that would let a large document skip an honest issuer,
/// or ignore its `replaces`.
const MEMO_BUDGET: usize = 16 * 1024 * 1024;
/// The most characters of a served document an error repeats (#469, S-3),
/// as the core's errors do (#431): the error is kept for the run, and
/// given again for each credential of that issuer.
const MAX_ECHO_CHARS: usize = 100;

#[cfg(test)]
thread_local! {
    /// A smaller [`MEMO_BUDGET`] for the resolvers of this thread's test.
    pub(crate) static TEST_MEMO_BUDGET: Cell<Option<usize>> = const { Cell::new(None) };
}

/// [`MEMO_BUDGET`], or a test's own (`TEST_MEMO_BUDGET`).
fn memo_budget() -> usize {
    #[cfg(test)]
    if let Some(budget) = TEST_MEMO_BUDGET.with(Cell::get) {
        return budget;
    }
    MEMO_BUDGET
}

/// What [`Resolver::cached`] found: a value to use, or a reason to fetch
/// the DID again, with the valid cached value (if any) it must not roll back.
enum Cache<T> {
    Use(T),
    Refetch(Option<(Cached, T)>),
}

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

/// A cache file: the [`Cached`] entry and, for a `did:webvh` log, `served`,
/// the version id of the longest log its domain served (#391, S-4). A log
/// given with `--log` may extend that log, and is never marked as fetched.
///
/// A `did:webvh` file always has the `served` field, `null` when the domain
/// served nothing yet ([`Resolver::write_cache`]). One without the field was
/// written before #408, when a missing field could also mean a log the
/// domain served: it is read as a cache miss (#416,
/// [`Resolver::cache_file`]), so it is fetched again and replaced.
#[derive(Debug, Serialize, Deserialize)]
struct CacheFile<E> {
    #[serde(flatten)]
    entry: E,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    served: Option<String>,
}

/// Whether reading a cache entry failed only because it does not parse:
/// not JSON, or not UTF-8. Such an entry is stale, not refused.
fn unparsable(e: &anyhow::Error) -> bool {
    let cause = e.root_cause();
    cause.is::<serde_json::Error>()
        || cause.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::InvalidData)
}

/// Whether a `did:webvh` cache entry whose read was refused fails the
/// lookup ([`Resolver::cache_file`]), with `meta` its `lstat`: a regular
/// file does (#438), as it may hold the log a new one must extend; so does
/// an entry `lstat` cannot read, other than a missing one, as its kind is
/// unknown (#468, S-4): a refusal never becomes a cache miss. A link, or
/// anything else that is not a regular file, is skipped.
fn refused_in_place(meta: impl Borrow<std::io::Result<fs::Metadata>>) -> bool {
    match meta.borrow() {
        Ok(meta) => meta.is_file(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// What to do about the refused `did:webvh` cache entry of `did` at
/// `path`, a regular file whose `lstat` is `meta` ([`Resolver::cache_file`]).
/// Only when the caller owns the entry and no one else can write it
/// ([`crate::io::check_owner`]; always, elsewhere than Unix) is its content
/// the caller's (the refusal is, say, a second link): then restoring it
/// keeps the log it must extend. Otherwise another user may have written
/// it, and putting it back would keep their log as that floor (#484, S-2).
fn refused_entry_advice(did: &str, path: &Path, meta: &fs::Metadata) -> String {
    if entry_is_ours(path, meta) {
        format!(
            "{did}: its cached log was refused, and it is the log any new one must extend, so it is not replaced; \
             fix what the refusal names and restore the entry as one file you own (move it aside, check it, and \
             copy it back), which keeps that log. `trust did forget {did}` also clears this, but it drops the \
             rollback protection for {did}: the next lookup trusts whatever log its host serves"
        )
    } else {
        format!(
            "{did}: its cached log was refused, and it is the log any new one must extend, so it is not replaced; \
             another user owns the entry or can write it, so its content may be theirs and must not be put back. \
             Remove it with `trust did forget {did}`, then resolve {did} again: forgetting drops the rollback \
             protection for {did}, so that lookup trusts whatever log its host serves"
        )
    }
}

/// Whether the refused cache entry at `path`, whose `lstat` is `meta`, is
/// the caller's: owned by them, and no one else can write it
/// ([`crate::io::check_owner`]; always, elsewhere than Unix).
fn entry_is_ours(path: &Path, meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        crate::io::check_owner(path, meta).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = (path, meta);
        true
    }
}

/// The remedy [`crate::io::check_owner`] ends its refusal of a group- or
/// world-writable file with. It keeps the file's content.
const CHMOD_REMEDY: &str = "; `chmod go-w` it, after checking it";

/// The error for the refused `did:webvh` cache entry of `did` at `path`
/// (see [`refused_entry_advice`]), from the refusal `refusal`. When the
/// entry is not the caller's, the refusal's own `chmod go-w` remedy is
/// left out: it would keep content another user may have written as the
/// log every later one must extend (#484, S-2).
fn refused_entry_error(did: &str, path: &Path, meta: &fs::Metadata, refusal: anyhow::Error) -> anyhow::Error {
    let advice = refused_entry_advice(did, path, meta);
    if entry_is_ours(path, meta) {
        return refusal.context(advice);
    }
    let reason = format!("{refusal:#}").replace(CHMOD_REMEDY, "");
    anyhow!("{advice}: {reason}")
}

/// `s` for an error message: whole if it has at most [`MAX_ECHO_CHARS`]
/// characters, else its first [`MAX_ECHO_CHARS`] and `…` (#469, S-3).
fn bounded(s: &str) -> Cow<'_, str> {
    match s.char_indices().nth(MAX_ECHO_CHARS) {
        None => Cow::Borrowed(s),
        Some((end, _)) => Cow::Owned(format!("{}…", &s[..end])),
    }
}

/// What a resolved DID counts against [`MEMO_BUDGET`]: the size of what
/// the run keeps of it as JSON, counted without writing the text out. For a
/// `did:web`, its document; for a `did:webvh`, every version's id, `state`
/// and `parameters`, and the witnesses that approved it (#469, S-2: a host
/// can pad a log through its parameters, such as `watchers`, as well as
/// through its documents). A list or witness set the versions share is
/// counted once, as it is kept once. For most DIDs about the size of the
/// body it was read from (a number may be written longer than it was
/// served), and it grows with what the run keeps in memory.
fn weight(resolved: &Resolved) -> usize {
    match resolved {
        Resolved::Document(document) => json_len(&**document),
        Resolved::Log(log) => {
            // The address of each shared list and witness set counted so far.
            let mut seen = HashSet::new();
            let mut once = |address: *const (), len: usize| if seen.insert(address) { len } else { 0 };
            let mut total = 0usize;
            for version in &log.versions {
                let parameters = &version.parameters;
                let mut size = [
                    version.version_id.len(),
                    json_len(&version.state),
                    parameters.method.len(),
                    parameters.scid.len(),
                ]
                .into_iter()
                .fold(0, usize::saturating_add);
                for list in [&parameters.update_keys, &parameters.next_key_hashes, &parameters.watchers] {
                    size = size.saturating_add(once(list.as_ptr().cast(), json_len(list)));
                }
                for witnesses in [&parameters.witness, &version.witnessed_by].into_iter().flatten() {
                    size = size.saturating_add(once(std::sync::Arc::as_ptr(witnesses).cast(), json_len(&**witnesses)));
                }
                total = total.saturating_add(size);
            }
            total
        }
    }
}

/// The size of `value` as compact JSON, counted without writing the text.
fn json_len(value: &impl Serialize) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(buf.len());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // Serializing a document or a JSON value into a counter cannot fail.
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

/// Whether `did` is a `did:webvh`, whose cache file keeps `served`.
fn is_webvh(did: &str) -> bool {
    Method::of(did).is_ok_and(|m| m == Method::WebVh)
}

/// The DIDs whose documents the memo keeps and counts against
/// [`MEMO_BUDGET`], with their [`weight`], oldest first.
#[derive(Debug, Default)]
struct Kept {
    /// Each counted DID's weight, and the number of the lookup that kept it.
    weights: HashMap<String, (u64, usize)>,
    /// The counted DIDs by that number, oldest first. An entry whose number
    /// is no longer its DID's was released, or replaced by a later one.
    order: VecDeque<(u64, String)>,
    /// The number of the next lookup kept.
    next: u64,
}

impl Kept {
    /// Counts `did`'s document, of `size`, as the newest.
    fn keep(&mut self, did: &str, size: usize) {
        let number = self.next;
        self.next += 1;
        self.weights.insert(did.to_owned(), (number, size));
        self.order.push_back((number, did.to_owned()));
    }

    /// Stops counting `did`'s document. Returns its size, if it was counted.
    fn release(&mut self, did: &str) -> Option<usize> {
        self.weights.remove(did).map(|(_, size)| size)
    }

    /// The DID counted longest, if any (still counted: the caller releases it).
    fn oldest(&mut self) -> Option<String> {
        while let Some((number, did)) = self.order.pop_front() {
            if self.weights.get(&did).is_some_and(|(kept, _)| *kept == number) {
                return Some(did);
            }
        }
        None
    }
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
    /// DIDs this run warned about a cache another user could fill
    /// ([`Self::cache_usable`], #406) or a cache entry it refused to read
    /// ([`Self::cache_file`], #418), so each is warned about once.
    cache_refused: RefCell<HashSet<String>>,
    /// What each `did:web` and `did:webvh` resolved to in this run, or why
    /// it did not resolve. Shared, so a hit costs a reference count, not a
    /// copy of a whole `did:webvh` log. A document dropped for the budget
    /// ([`Self::charge`]) is no longer here.
    resolved: RefCell<HashMap<String, Result<Rc<Resolved>, String>>>,
    /// The [`weight`] of the documents `resolved` keeps (and the indexes
    /// hold) now, counted against [`MEMO_BUDGET`].
    memo_bytes: Cell<usize>,
    /// Which documents `memo_bytes` counts, oldest first ([`Kept`]).
    kept: RefCell<Kept>,
    /// The issuers' documents that signatures in this run were checked
    /// against, indexed from the second signature on (#361).
    indexes: DocumentIndexes,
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
            cache_refused: RefCell::default(),
            resolved: RefCell::default(),
            memo_bytes: Cell::new(0),
            kept: RefCell::default(),
            indexes: DocumentIndexes::default(),
        })
    }

    /// For tests: caches `document`, a `did:web` DID document, in `home`
    /// as fetched just now.
    #[cfg(test)]
    pub(crate) fn cache_web_document(home: &Home, document: &Json) {
        let did = document["id"].as_str().unwrap_or_default().to_owned();
        let entry = Cached { did, fetched: Timestamp::now(), body: document.to_string(), witness: None };
        Self::new(home, true).unwrap_or_else(|e| panic!("{e:#}")).store(&entry);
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
    ///
    /// A lookup that fails is not tried again: its error stands for the run
    /// ([`Self::resolve`]). Online, a lookup fails before a fetch only for
    /// a DID that does not parse, which fails the same way again, or a
    /// refused `did:webvh` cache entry ([`Self::cache_file`]), which a
    /// refetch would read again for each credential (#468, S-5). The
    /// budget never fails a lookup ([`Self::charge`]).
    pub fn with_resolved<T>(&self, did: &str, check: impl Fn(&Rc<Resolved>) -> Result<T>) -> Result<T> {
        let first = check(&self.resolve(did)?);
        let remote = Method::of(did).is_ok_and(|m| m == Method::Web || m == Method::WebVh);
        match first {
            Err(_) if remote && !self.offline && !self.fetched.borrow().contains(did) => {
                self.bypass_cache.borrow_mut().insert(did.to_owned());
                check(&self.resolve(did)?)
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
    /// same value, without copying it. Except that a document the memo
    /// dropped for [`MEMO_BUDGET`] ([`Self::charge`]) is looked up again
    /// (offline, read from the cache again): the budget never fails a
    /// lookup (#481).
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
        let outcome = outcome
            .map(|resolved| self.charge(did, resolved))
            .map(Rc::new)
            .map_err(|err| self.explain_own_did(did, err));
        let mut resolved = self.resolved.borrow_mut();
        if outcome.is_ok() || !refetch || !resolved.contains_key(did) {
            resolved.insert(did.to_owned(), outcome.as_ref().map_err(|err| format!("{err:#}")).cloned());
        }
        outcome
    }

    /// Counts `resolved`, just looked up for `did`, against the run's
    /// [`MEMO_BUDGET`] (#469, S-2), and returns it for the memo to keep.
    /// The document it replaces (a refetch) is no longer counted. When the
    /// documents kept would pass the budget, those kept longest are dropped
    /// from the memo, with their indexes, until it fits (#481): never the
    /// lookup, which would skip an honest issuer, or ignore its `replaces`.
    /// A dropped DID is looked up again when next used. One document that
    /// alone passes the budget is kept alone, until the next lookup that
    /// is counted. A log given with `--log` ([`Self::add_webvh_log`]) is
    /// the user's own, and is neither counted nor dropped.
    fn charge(&self, did: &str, resolved: Resolved) -> Resolved {
        let size = weight(&resolved);
        self.release(did);
        let budget = memo_budget();
        while self.memo_bytes.get().saturating_add(size) > budget {
            let Some(oldest) = self.kept.borrow_mut().oldest() else { break };
            self.release(&oldest);
            self.resolved.borrow_mut().remove(&oldest);
        }
        self.kept.borrow_mut().keep(did, size);
        self.memo_bytes.set(self.memo_bytes.get().saturating_add(size));
        resolved
    }

    /// Stops counting the document the memo keeps for `did`, if it is
    /// counted, and drops the indexes of the one it keeps (counted or
    /// not), so that neither holds it once the memo lets it go.
    fn release(&self, did: &str) {
        if let Some(size) = self.kept.borrow_mut().release(did) {
            self.memo_bytes.set(self.memo_bytes.get().saturating_sub(size));
        }
        if let Some(Ok(kept)) = self.resolved.borrow().get(did) {
            self.indexes.forget(kept);
        }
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
            // Each echo of the body is bounded (#469, S-3): a duplicate key,
            // or an `id`, can be megabytes long.
            let json = trustgraph_core::json::from_str(crate::io::strip_bom(body))
                .map_err(|e| anyhow!("did.json is not JSON: {}", bounded(&e.to_string())))?;
            let doc = DidDocument::from_json(&json)?;
            if doc.id != did {
                bail!("did.json is for `{}`, not `{did}`", bounded(&doc.id));
            }
            Ok(doc)
        };
        let fresh = |c: &Cached, _: &DidDocument| fetched_within(c, WEB_TTL);
        if let Cache::Use(document) = self.cached(did, fresh, |c| parse(&c.body), |_| None)? {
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
        let prior = match self.cached_webvh(did)? {
            Cache::Use(log) => return Ok(log),
            Cache::Refetch(prior) => prior,
        };
        let verify = |c: &Cached| verify_webvh(c);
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
        self.store_webvh(&entry, log, prior, &format!("{url} served"))
    }

    /// [`Self::cached`] for a `did:webvh` log. A cached log is verified once
    /// per lookup (#274): its freshness reads the TTL from the log already
    /// verified, and a refetch hands that log to [`Self::store_webvh`] as
    /// the one a fetched log must extend. A cached log that is valid but
    /// for the clock (the local clock runs behind its last `versionTime`) is
    /// not used as it is, but is still that floor (#419,
    /// [`verify_webvh_floor`]): when the new log does not extend it, it is
    /// kept and used ([`Self::store_webvh`]). Offline, the error for such a
    /// log names the clock (#429).
    fn cached_webvh(&self, did: &str) -> Result<Cache<DidLog>> {
        let fresh = |c: &Cached, log: &DidLog| {
            let ttl = SignedDuration::from_secs(i64::try_from(log.parameters().ttl).unwrap_or(i64::MAX));
            fetched_within(c, ttl.min(MAX_WEBVH_TTL))
        };
        self.cached(did, fresh, |c| verify_webvh(c).map_err(Into::into), |c| verify_webvh_floor(c).ok())
    }

    /// Verifies a `did:webvh` log given by the user (for example, from a
    /// file), and caches it so that later offline verification can use it.
    /// Later lookups of `did` in this run share the returned value.
    ///
    /// As with a fetched log, a log that does not extend the cached one is
    /// not used: the cached log is kept, and returned ([`Self::store_webvh`]).
    ///
    /// The log proves the DID's history, not that its domain serves it, so
    /// it is cached as never fetched (#344, S-5): offline it is used, but
    /// the first online lookup fetches the log from the domain. The cache
    /// keeps the longest log the domain served, and the domain's log
    /// replaces a given one that does not extend it, unless it is an older
    /// copy of it or drops a version the domain served (#391, S-4). The
    /// cached log, given again, keeps its entry.
    pub fn add_webvh_log(&self, did: &str, log: String, witness: Option<String>) -> Result<Rc<Resolved>> {
        let entry = Cached { did: did.to_owned(), fetched: Timestamp::UNIX_EPOCH, body: log, witness };
        let verified = verify_webvh(&entry)?;
        let verified = self.store_webvh(&entry, verified, None, "the given log is")?;
        let resolved = Rc::new(Resolved::Log(verified));
        self.resolved.borrow_mut().insert(did.to_owned(), Ok(Rc::clone(&resolved)));
        Ok(resolved)
    }

    /// Caches a verified `did:webvh` log, `log` (verified from `entry`), and
    /// returns the log to use. If the cache holds a valid log for the DID,
    /// `log` replaces it only if it extends it: it holds every
    /// cached version, with the same version ids (and so the same entry
    /// hashes), in the same places. Otherwise the host (or the user) gave a
    /// shorter or rewritten history, which could bring back a rotated-out
    /// key: the cached log is kept and returned, and a warning names `source`.
    /// Except that a log fetched from the domain replaces a cached log
    /// given with `--log` (see [`Self::add_webvh_log`]) though it does not
    /// extend it, with a warning (#391, S-4): a suffix the domain never
    /// served must not outrank the domain's log. But only if it is not an
    /// older copy of the cached log (a prefix) and it extends the longest
    /// log the domain served (kept in the cache file, [`CacheFile`]): no
    /// replacement drops a version the domain served, which could bring
    /// back a key rotated out since. A given log is never marked as fetched,
    /// and the cached log, given again, writes nothing. A log from the
    /// domain that keeps the longest one it served becomes it, also when
    /// the cached log is kept because it extends it (#403).
    ///
    /// A cache directory [`Self::cache_usable`] refuses is neither read nor
    /// written, and takes no lock (#406): the log is still checked and used.
    ///
    /// The read, the check and the write happen under the DID's cache lock
    /// (`<entry>.json.lock`, see [`crate::store::lock`]), so a log another
    /// run cached meanwhile is never replaced by one that does not extend it
    /// (#320). `prior` is the entry the caller read before its fetch, and
    /// its verified log: if the cache still holds those bytes, that log is
    /// used rather than verifying it again (#274).
    ///
    /// # Errors
    ///
    /// When the lock is still held after `TRUST_LOCK_TIMEOUT`, or that
    /// variable is not a whole number of seconds. A lock that cannot be
    /// made (a read-only cache) only skips caching, with a warning. When
    /// the cache entry is refused ([`Self::cache_file`], #438): it is not
    /// replaced.
    fn store_webvh(
        &self,
        entry: &Cached,
        log: DidLog,
        prior: Option<(Cached, DidLog)>,
        source: &str,
    ) -> Result<DidLog> {
        let did = &entry.did;
        let path = self.cache_path(did);
        // A cache directory another user could fill takes no lock and no
        // entry (#406), and is not read either ([`Self::cache_usable`] warns
        // once). It is checked before anything is made in it, so nothing is
        // made through a linked `cache/` or in a home another user owns.
        let locked = if self.cache_usable(did) {
            crate::io::create_dir_keeping(&self.cache_dir)
                .with_context(|| format!("creating {}", self.cache_dir.display()))
                .and_then(|()| crate::store::lock(&path).map(Some))
        } else {
            Ok(None)
        };
        let lock = match locked {
            Ok(lock) => lock,
            // Caching is best effort (see `store`): a cache that cannot be
            // written cannot be rolled back either. The check still runs.
            Err(e) if e.downcast_ref::<std::io::Error>().is_some() => {
                warn(&format!("could not cache {did}: {e:#}"));
                None
            }
            Err(e) => return Err(e),
        };
        let cached = self.cache_file(did)?;
        // A log from the domain (fetched), or given with `--log` (never
        // fetched, and never marked as fetched, whatever it replaces).
        let from_domain = entry.fetched != Timestamp::UNIX_EPOCH;
        // A given log equal to the cached one writes nothing (#391, S-4).
        let unchanged = !from_domain
            && cached.as_ref().is_some_and(|c| c.entry.body == entry.body && c.entry.witness == entry.witness);
        let prior = match (cached, prior) {
            (None, _) => None,
            (Some(now), Some((seen, log))) if now.entry.body == seen.body && now.entry.witness == seen.witness => {
                Some((now, log))
            }
            // The cached log is only the floor here, so it is checked
            // without the clock (#419): a clock behind its last version
            // must not make it absent, and let any log in.
            (Some(now), _) => verify_webvh_floor(&now.entry).ok().map(|log| (now, log)),
        };
        let served = prior.as_ref().and_then(|(file, _)| file.served.clone());
        // The rule (#391, S-4): with S the longest log the domain served, C
        // the cached log and N this one, N is taken only if it extends S,
        // and either extends C or comes from the domain and is not an older
        // copy (a prefix) of C. So no replacement drops a version the domain
        // served, and a suffix it never served gives way to the domain's.
        // Whenever N comes from the domain and extends S, S becomes N, also
        // when C is kept because it extends N (#403); never for a refused fork.
        if let Some((file, prior)) = prior {
            let keeps_served = served.as_ref().is_none_or(|s| log.versions.iter().any(|v| &v.version_id == s));
            if !(keeps_served && (extends(&log, &prior) || (from_domain && !extends(&prior, &log)))) {
                let newly_served = &log.latest().version_id;
                if lock.is_some() && from_domain && keeps_served && served.as_ref() != Some(newly_served) {
                    self.write_cache(&file.entry, Some(newly_served.clone()));
                }
                warn(&if extends(&prior, &log) {
                    // Only older: the cached log is right, and `forget`
                    // would accept a rollback (#344, S-10).
                    format!(
                        "{did}: {source} an older copy of the cached log, which does not extend the cached one \
                         (version {} instead of {}); keeping the cached log",
                        log.latest().version_id,
                        prior.latest().version_id,
                    )
                } else {
                    format!(
                        "{did}: {source} a log that does not extend the cached one (it is shorter, or its history \
                         was rewritten: version {} instead of {}); keeping the cached log. If the cached log is the \
                         fork, drop it with `trust did forget {did}` and resolve again",
                        log.latest().version_id,
                        prior.latest().version_id,
                    )
                });
                return Ok(prior);
            }
            if !extends(&log, &prior) {
                warn(&format!(
                    "{did}: {source} a log that does not extend the one given with `--log` (version {} instead of \
                     {}); using the domain's log, and dropping the given one",
                    log.latest().version_id,
                    prior.latest().version_id,
                ));
            }
        }
        if lock.is_some() && !unchanged {
            // Tests check the lock is still held at the write (#320).
            #[cfg(test)]
            tests::LOCKED_AT_WRITE.with(|seen| seen.borrow_mut().push(crate::store::lock_path(&path).exists()));
            let served = if from_domain { Some(log.latest().version_id.clone()) } else { served };
            self.write_cache(entry, served);
        }
        Ok(log)
    }

    /// The cache entry for `did`, as [`Self::cache_file`] reads it, with a
    /// refused `did:webvh` entry read as none. For tests.
    #[cfg(test)]
    fn read_cache(&self, did: &str) -> Option<Cached> {
        self.read_cache_file(did).map(|file| file.entry)
    }

    /// [`Self::cache_file`], with a refused `did:webvh` entry read as none.
    /// For tests.
    #[cfg(test)]
    fn read_cache_file(&self, did: &str) -> Option<CacheFile<Cached>> {
        self.cache_file(did).ok().flatten()
    }

    /// The cache file for `did`, if there is one that parses. Not verified.
    ///
    /// An entry that is not a regular file is skipped, and on Unix so is
    /// one another user owns or a symbolic link, one others can write or
    /// with another hard link, or any entry in a cache directory another
    /// user owns (#391, S-5, #415): in a shared `--home`, they could have
    /// planted a `did:web` document with their own key. Each is skipped
    /// with a warning, once per DID per run (#418: a `did:webvh` lookup
    /// reads the entry twice), so the DID is fetched again. The cache
    /// directories are checked by [`Self::cache_usable`].
    ///
    /// Except a refused `did:webvh` entry that is a regular file, the kind
    /// the cache writes: it may hold the log a new one must extend, so
    /// reading it as absent would let any log replace it (#438, arc6 S-1:
    /// another user's hard link to it is refused, and they need no write
    /// access to `cache/did/` to make one). The lookup fails instead, with
    /// the refusal and what to do: nothing is fetched, and the entry is not
    /// replaced. When the caller owns the entry and no one else can write
    /// it (so the refusal is a second link), the error says to restore the
    /// entry as one file, which keeps that log; `trust did forget` drops the
    /// floor (#468, S-1), so it is named only with that caveat. Otherwise
    /// the entry's content may be another user's, and the error says not to
    /// put it back but to forget it, with that caveat
    /// ([`refused_entry_advice`], #484, S-2). A log given with `--log` is not
    /// named as a way to keep the entry: the host's log replaces it
    /// ([`Self::add_webvh_log`]), so it guards nothing here. An entry whose kind `lstat` cannot
    /// tell fails the lookup too ([`refused_in_place`], #468, S-4). An
    /// entry that does not parse is only stale, and a
    /// `did:webvh` entry with no `served` field was written before #408, and
    /// is a cache miss (#416, [`CacheFile`]).
    ///
    /// # Errors
    ///
    /// A refused `did:webvh` entry that is a regular file, as above.
    fn cache_file(&self, did: &str) -> Result<Option<CacheFile<Cached>>> {
        if !self.cache_usable(did) {
            return Ok(None);
        }
        let path = self.cache_path(did);
        let json = match crate::io::read_json_file::<Json>(&path) {
            Ok(None) => return Ok(None),
            Ok(Some(json)) => json,
            // An entry that does not parse (or is not UTF-8) is only stale.
            Err(e) if unparsable(&e) => return Ok(None),
            Err(e) => {
                // One `lstat`, read by both checks: a second could see the
                // entry gone and name the directory for it.
                let lstat = is_webvh(did).then(|| fs::symlink_metadata(&path));
                if let Some(lstat) = lstat.filter(|lstat| refused_in_place(lstat)) {
                    return Err(match lstat {
                        Ok(meta) => refused_entry_error(did, &path, &meta, e),
                        // `lstat` fails when it cannot search `cache/did`: the
                        // cause is the directory, not the entry (#468, S-4).
                        Err(cause) => {
                            let cache_dir = self.cache_dir.display();
                            e.context(format!(
                                "{did}: its cached log was refused, and it is the log any new one must extend, so \
                                 it is not replaced; the cause is the cache directory {cache_dir}, which cannot be \
                                 read ({cause}): make it a directory you own and can read, and the entry in it is \
                                 read again"
                            ))
                        }
                    });
                }
                if self.cache_refused.borrow_mut().insert(did.to_owned()) {
                    warn(&format!("not using the cached copy of {did}: {e:#}"));
                }
                return Ok(None);
            }
        };
        if is_webvh(did) && json.get("served").is_none() {
            return Ok(None);
        }
        Ok(serde_json::from_value::<CacheFile<Cached>>(json).ok().filter(|c| c.entry.did == did))
    }

    /// Whether the DID cache may be read or written for `did`. On Unix it
    /// may not when another user owns `cache/did`, `cache/` or the trust home
    /// above them, or when `cache/` is a symbolic link (#391, S-5, #405):
    /// they could plant an entry, or swap in an older copy of `cache/did`
    /// and so roll a `did:webvh` log back. The first refusal for `did` in a
    /// run is a warning naming it; later ones are silent (#406).
    fn cache_usable(&self, did: &str) -> bool {
        #[cfg(unix)]
        if let Err(e) = self.check_cache_dirs() {
            if self.cache_refused.borrow_mut().insert(did.to_owned()) {
                warn(&format!("not using the cached copy of {did}: {e}"));
            }
            return false;
        }
        #[cfg(not(unix))]
        let _ = did;
        true
    }

    /// The checks of [`Self::cache_usable`]: `cache/did` first, then
    /// `cache/`, then the trust home. A directory not there yet, or not
    /// read, is skipped: nothing in it is read.
    #[cfg(unix)]
    fn check_cache_dirs(&self) -> std::io::Result<()> {
        let cache = self.home.cache_dir();
        for (dir, may_link) in [(self.cache_dir.as_path(), true), (cache.as_path(), false), (self.home.dir(), true)] {
            let meta = if may_link { fs::metadata(dir) } else { fs::symlink_metadata(dir) };
            let Ok(meta) = meta else { continue };
            if meta.is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "refusing to use {}: it is a symbolic link, which could name an older copy of the cache; \
                         have it removed",
                        dir.display()
                    ),
                ));
            }
            crate::io::check_owner(dir, &meta)?;
        }
        Ok(())
    }

    /// The cache entry for `did`, as `valid` read it (once per lookup).
    /// [`Cache::Use`] a fresh entry, or (offline) any valid one. Online with
    /// a stale entry, or one [`Self::with_resolved`] bypasses, returns
    /// [`Cache::Refetch`] with the valid entry, if any, so the DID is
    /// fetched again without reading the cache a second time.
    ///
    /// An entry `valid` refuses is not used. `floor` accepts one that `valid`
    /// refuses only for the clock: a `did:webvh` log dated ahead of this
    /// machine's clock (#419). Online it is still the value to refetch
    /// against. Offline the error says the clock refused it (#429), not that
    /// the DID is not in the cache.
    ///
    /// # Errors
    ///
    /// Offline, when there is no valid entry; and a refused `did:webvh`
    /// entry ([`Self::cache_file`], #438).
    fn cached<T>(
        &self,
        did: &str,
        fresh: impl Fn(&Cached, &T) -> bool,
        valid: impl Fn(&Cached) -> Result<T>,
        floor: impl Fn(&Cached) -> Option<T>,
    ) -> Result<Cache<T>> {
        // Taken first, so a refused entry (an error below) never leaves the
        // DID bypassed for the rest of the run.
        let bypass = self.bypass_cache.borrow_mut().remove(did) && !self.offline;
        let entry = self.cache_file(did)?.map(|file| {
            let value = valid(&file.entry).map_err(|e| (floor(&file.entry), e));
            (file.entry, value)
        });
        match entry {
            Some((entry, Ok(value))) if !bypass && (self.offline || fresh(&entry, &value)) => Ok(Cache::Use(value)),
            Some((entry, Ok(value) | Err((Some(value), _)))) if !self.offline => {
                Ok(Cache::Refetch(Some((entry, value))))
            }
            Some((_, Err((Some(_), e)))) if self.offline => bail!(
                "offline: the cached log of {did} is dated ahead of this machine's clock ({e:#}); check the clock, \
                 or resolve it online"
            ),
            // Offline, a valid entry was used above.
            _ if self.offline => bail!(
                "offline: {did} is not in the cache (resolve it once online, or use `trust did resolve {did} --log FILE`)"
            ),
            _ => Ok(Cache::Refetch(None)),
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
    ///
    /// A `did:webvh` log is cached by [`Self::store_webvh`]: the only
    /// production caller of this function is [`Self::resolve_web`], so its
    /// `did:webvh` branch is reached only from tests, which seed the cache
    /// with it (#430). One stored here as fetched is recorded as the log its
    /// domain served, and one never fetched as none (as a file without
    /// `served` read before #416).
    fn store(&self, entry: &Cached) {
        let fetched = entry.fetched != Timestamp::UNIX_EPOCH;
        let served = (fetched && is_webvh(&entry.did))
            .then(|| verify_webvh_floor(entry).ok().map(|log| log.latest().version_id.clone()))
            .flatten();
        self.write_cache(entry, served);
    }

    /// Writes `entry`'s cache file, with `served` (see [`CacheFile`]), as
    /// [`Self::store`] does. A `did:webvh` file always has the field, `null`
    /// when `served` is `None` (#416).
    fn write_cache(&self, entry: &Cached, served: Option<String>) {
        let path = self.cache_path(&entry.did);
        // Never into a cache another user could fill (#406): skipped, and
        // [`Self::cache_usable`] warns once. Checked before the directory is
        // made, so nothing is made in it either.
        if !self.cache_usable(&entry.did) {
            return;
        }
        let written = crate::io::create_dir_keeping(&self.cache_dir).and_then(|()| {
            // Whole or not at all: a crash never leaves half an entry (#289).
            let mut file = serde_json::to_value(CacheFile { entry, served }).unwrap_or_default();
            if let Some(fields) = file.as_object_mut().filter(|_| is_webvh(&entry.did)) {
                fields.entry("served").or_insert(Json::Null);
            }
            crate::io::write_atomic(&path, &serde_json::to_vec(&file).unwrap_or_default(), crate::io::FileMode::Home)
        });
        if let Err(e) = written {
            warn(&format!("could not cache {}: {e}", entry.did));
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
                // The error may quote a DID host's text (#344, S-11).
                error: Some(crate::io::escape_controls(&format!("{err:#}")).into_owned()),
            },
        }
    }

    fn verify_resolved(&self, credential: &Json, issuer: &str) -> Result<(ContentId, TrustAtom)> {
        let atom = self.with_resolved(issuer, |resolved| Ok(self.indexes.verify_atom(resolved, credential)?))?;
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
            .with_resolved(&issuer, |resolved| Ok(self.indexes.verify_jwt(resolved, jwt)?))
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
                // The error may quote a DID host's text (#344, S-11).
                error: Some(crate::io::escape_controls(&format!("{err:#}")).into_owned()),
            },
        }
    }
}

/// The DID documents that signatures were checked against, each indexed
/// once it is used a second time, so that a stream of signatures by one
/// issuer costs one lookup each, however many keys its document lists
/// (#361). A lone signature is checked against the document as it is
/// (one pass over its key lists), as before: indexing it would cost more.
///
/// Each document is told apart by its address, under the [`Resolved`] it
/// belongs to. That owner's entry holds it, so while the entry exists the
/// document stays where it is and no other document can take its address.
/// A refetched DID is a new [`Resolved`], with new documents and a new
/// entry. [`Self::forget`] drops an owner's entry, so that a document the
/// memo dropped is not kept here (#481).
#[derive(Debug, Default)]
pub struct DocumentIndexes {
    seen: RefCell<HashMap<*const Resolved, Seen>>,
}

/// An owner whose documents [`DocumentIndexes`] has seen.
#[derive(Debug)]
struct Seen {
    /// What the documents belong to: held, so their addresses stay their own.
    _owner: Rc<Resolved>,
    /// Each document seen, and its index, built on the document's second use.
    documents: HashMap<*const DidDocument, Option<Rc<IndexedDocument>>>,
}

impl DocumentIndexes {
    /// Drops what was seen of `owner`'s documents, and their indexes.
    pub fn forget(&self, owner: &Rc<Resolved>) {
        self.seen.borrow_mut().remove(&Rc::as_ptr(owner));
    }

    /// Verifies a signed Trust Atom credential by `owner`, against the
    /// document in force when it was signed ([`Resolved::document_for`]):
    /// as [`did::verify_atom_with`], with the same results and errors.
    pub fn verify_atom(&self, owner: &Rc<Resolved>, credential: &Json) -> trustgraph_core::Result<TrustAtom> {
        self.check(
            owner,
            |owner| owner.document_for(credential),
            |document| did::verify_atom_with(credential, document),
            |indexed| indexed.verify_atom(credential),
        )
    }

    /// Verifies a `vc+jwt` by `owner`, against the document in force at
    /// [`jose::signed_at`]: as [`jose::verify_with`], with the same results
    /// and errors.
    pub fn verify_jwt(&self, owner: &Rc<Resolved>, jwt: &str) -> trustgraph_core::Result<Verified> {
        self.check(
            owner,
            |owner| owner.document_at(jose::signed_at(jwt)),
            |document| jose::verify_with(jwt, document),
            |indexed| jose::verify_indexed(jwt, indexed),
        )
    }

    /// Checks a signature against the document `select` picks from
    /// `owner`: with `plain` the first time, then with `indexed`, against an
    /// index of the document built once. The document must be `owner`'s
    /// own (what `select` borrows from it), so that its entry pins it.
    fn check<T>(
        &self,
        owner: &Rc<Resolved>,
        select: impl for<'r> FnOnce(&'r Resolved) -> trustgraph_core::Result<&'r DidDocument>,
        plain: impl FnOnce(&DidDocument) -> trustgraph_core::Result<T>,
        indexed: impl FnOnce(&IndexedDocument) -> trustgraph_core::Result<T>,
    ) -> trustgraph_core::Result<T> {
        let document = select(owner)?;
        // A `did:key` document lists one key: nothing to index, and a fresh
        // `Resolved` each time, which an entry would keep alive for nothing.
        if Method::of(&document.id).is_ok_and(|m| m == Method::Key) {
            return plain(document);
        }
        let mut seen = self.seen.borrow_mut();
        let documents = &mut seen
            .entry(Rc::as_ptr(owner))
            .or_insert_with(|| Seen { _owner: Rc::clone(owner), documents: HashMap::new() })
            .documents;
        let index = match documents.entry(std::ptr::from_ref(document)) {
            Entry::Vacant(entry) => {
                entry.insert(None);
                None
            }
            Entry::Occupied(mut entry) => Some(Rc::clone(entry.get_mut().get_or_insert_with(|| {
                #[cfg(test)]
                tests::INDEXED_DOCUMENTS.with(|n| n.set(n.get() + 1));
                Rc::new(IndexedDocument::new(document.clone()))
            }))),
        };
        drop(seen);
        match index {
            None => plain(document),
            Some(index) => indexed(&index),
        }
    }
}

/// Whether the cache entry `c` was fetched less than `ttl` ago. An entry
/// dated in the future (cached while the clock ran ahead, or planted) is
/// stale (#391, S-7), as `pull` ignores a future date of the last pull.
fn fetched_within(c: &Cached, ttl: SignedDuration) -> bool {
    let age = Timestamp::now().duration_since(c.fetched);
    !age.is_negative() && age < ttl
}

/// Prints `message` as a warning on stderr, its control characters escaped
/// ([`crate::io::escape_controls`]): it may hold a remote DID, and a
/// `did:webvh` path may carry Unicode bidirectional controls (#391, S-8).
fn warn(message: &str) {
    let warning = format!("warning: {}", crate::io::escape_controls(message));
    #[cfg(test)]
    tests::WARNINGS.with(|seen| seen.borrow_mut().push(warning.clone()));
    eprintln!("{warning}");
}

/// Verifies a `did:webvh` log as fetched or cached, as of now. Every
/// verify in this module goes through here (or [`verify_webvh_floor`]), so
/// the tests can count them.
fn verify_webvh(entry: &Cached) -> trustgraph_core::Result<DidLog> {
    #[cfg(test)]
    tests::VERIFIED_LOGS.with(|n| n.set(n.get() + 1));
    webvh::verify_log(&entry.did, &entry.body, entry.witness.as_deref(), Some(Timestamp::now()))
}

/// Verifies a cached `did:webvh` log as the floor a new log must extend,
/// with no clock bound (#419): it was verified as of its fetch when it was
/// cached, and the entry is owner-checked. With the bound, a local clock
/// running behind its last `versionTime` made it absent, so any log the
/// host served replaced it, and became `served`. A log used, or newly
/// fetched, keeps the bound ([`verify_webvh`]).
fn verify_webvh_floor(entry: &Cached) -> trustgraph_core::Result<DidLog> {
    #[cfg(test)]
    tests::VERIFIED_LOGS.with(|n| n.set(n.get() + 1));
    webvh::verify_log(&entry.did, &entry.body, entry.witness.as_deref(), None)
}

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

/// Whether `new` extends `old`: it holds every version of `old`, with the
/// same version id (`<number>-<entryHash>`) at the same place. Each entry
/// hash covers the one before it, so this pins the whole shared history.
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
    #[cfg(unix)]
    use crate::test_fs::create_dir;
    use crate::test_fs::{create_dir_all, tempdir, write};
    use trustgraph_core::Keypair;

    thread_local! {
        /// How many times this thread verified a `did:webvh` log in
        /// [`Resolver::resolve_webvh`].
        pub(super) static VERIFIED_LOGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// For each `did:webvh` log this thread cached in
        /// [`Resolver::store_webvh`], whether the DID's lock file existed
        /// at the write.
        pub(super) static LOCKED_AT_WRITE: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
        /// How many documents this thread indexed in
        /// [`DocumentIndexes::check`].
        pub(super) static INDEXED_DOCUMENTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Each warning this thread printed with [`warn`], as printed.
        pub(super) static WARNINGS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// A fork of the cached log, the same length but with a different last
    /// version, does not replace it, through `add_webvh_log` (the path a
    /// refetch shares, [`Resolver::store_webvh`]) or in [`extends`] (#270).
    #[test]
    fn a_forked_webvh_log_of_the_same_length_never_replaces_the_cached_one() {
        let tmp = tempdir().unwrap();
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

    /// Two runs caching logs of one `did:webvh` at once never leave the
    /// cache on a log that does not extend the other's (#320). A run that
    /// read the cached log (`v1`) and then got a fork of the next version
    /// waits for the DID's cache lock; another run, holding it, caches its
    /// own next version (`v2`). The first run then checks the fork against
    /// `v2`, as the cache holds it now, not against the `v1` it read first,
    /// and keeps `v2`. (Without the lock it cached the fork before `v2`
    /// existed, and used it: the 300 ms makes that ordering likely. With
    /// the lock the test passes in any ordering.)
    #[test]
    fn racing_webvh_caches_keep_the_log_cached_meanwhile() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let (first, second) = (Keypair::from_seed(&[11; 32]), Keypair::from_seed(&[12; 32]));
        let created: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        let (did, v1) = webvh::create_identity("example.com", &first, &[], false, created).unwrap();
        let at = |day: i64| created.checked_add(SignedDuration::from_hours(24 * day)).unwrap();
        let v2 = webvh::rotate_identity(&did, &v1, &first, &second, None, at(1)).unwrap();
        let fork = webvh::rotate_identity(&did, &v1, &first, &second, None, at(2)).unwrap();
        let v2_id = webvh::verify_log(&did, &v2, None, None).unwrap().latest().version_id.clone();

        let resolver = Resolver::new(&home, true).unwrap();
        resolver.add_webvh_log(&did, v1, None).unwrap();
        let held = crate::store::lock(&resolver.cache_path(&did)).unwrap();
        let racer = {
            let (home, did) = (home.clone(), did.clone());
            std::thread::spawn(move || {
                let kept = Resolver::new(&home, true).unwrap().add_webvh_log(&did, fork, None).unwrap();
                let Resolved::Log(kept) = &*kept else { panic!("a did:webvh resolves to a log") };
                kept.latest().version_id.clone()
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(300));
        // The run holding the lock caches `v2`, which extends `v1`.
        let entry = Cached { did: did.clone(), fetched: Timestamp::now(), body: v2.clone(), witness: None };
        resolver.store(&entry);
        drop(held);

        assert_eq!(racer.join().unwrap(), v2_id, "the racing run uses the log cached meanwhile");
        assert_eq!(resolver.read_cache(&did).unwrap().body, v2, "and the cache keeps it");
    }

    /// The DID's cache lock is still held when [`Resolver::store_webvh`]
    /// writes the log it checked (#320): a lock taken and dropped before
    /// the write would let another run cache a log in between that the
    /// written one does not extend.
    #[test]
    fn the_webvh_cache_lock_is_held_at_the_write() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let (first, second) = (Keypair::from_seed(&[13; 32]), Keypair::from_seed(&[14; 32]));
        let created: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        let (did, v1) = webvh::create_identity("example.com", &first, &[], false, created).unwrap();
        let v2 = webvh::rotate_identity(
            &did,
            &v1,
            &first,
            &second,
            None,
            created.checked_add(SignedDuration::from_hours(24)).unwrap(),
        )
        .unwrap();
        let resolver = Resolver::new(&home, true).unwrap();
        LOCKED_AT_WRITE.with(|seen| seen.borrow_mut().clear());
        resolver.add_webvh_log(&did, v1, None).unwrap();
        resolver.add_webvh_log(&did, v2.clone(), None).unwrap();
        assert_eq!(LOCKED_AT_WRITE.with(|seen| seen.borrow().clone()), [true, true], "both writes held the lock");
        assert_eq!(resolver.read_cache(&did).unwrap().body, v2);
        assert!(!crate::store::lock_path(&resolver.cache_path(&did)).exists(), "and released it after");
    }

    /// A resolve that read the cached log (`v1`) before its fetch, and then
    /// fetched a fork of the next version, checks the fork against the log
    /// the cache holds when it takes the lock (`v2`, cached meanwhile by
    /// another run), not against the `v1` it read first (#320). The log it
    /// read is reused only when the cache still holds the same bytes (#274).
    #[test]
    fn a_resolve_checks_its_fetch_against_the_log_cached_meanwhile() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let (first, second) = (Keypair::from_seed(&[15; 32]), Keypair::from_seed(&[16; 32]));
        let created: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        let (did, v1) = webvh::create_identity("example.com", &first, &[], false, created).unwrap();
        let at = |day: i64| created.checked_add(SignedDuration::from_hours(24 * day)).unwrap();
        let v2 = webvh::rotate_identity(&did, &v1, &first, &second, None, at(1)).unwrap();
        let fork = webvh::rotate_identity(&did, &v1, &first, &second, None, at(2)).unwrap();
        let entry =
            |body: &str| Cached { did: did.clone(), fetched: Timestamp::now(), body: body.to_owned(), witness: None };
        let (v1_entry, v2_entry, fork_entry) = (entry(&v1), entry(&v2), entry(&fork));
        let (v1_log, fork_log) = (verify_webvh(&v1_entry).unwrap(), verify_webvh(&fork_entry).unwrap());
        assert!(extends(&fork_log, &v1_log), "the fork extends the log the resolve read");
        let v2_id = verify_webvh(&v2_entry).unwrap().latest().version_id.clone();

        let resolver = Resolver::new(&home, false).unwrap();
        resolver.store(&v2_entry);
        let kept = resolver.store_webvh(&fork_entry, fork_log, Some((v1_entry, v1_log)), "the host served").unwrap();
        assert_eq!(kept.latest().version_id, v2_id, "the log cached meanwhile is used");
        assert_eq!(resolver.read_cache(&did).unwrap().body, v2, "and the cache keeps it");
    }

    /// A repeat lookup of a `did:webvh` shares the memo's value: no copy of
    /// the verified log per hit (#187).
    #[test]
    fn repeat_lookups_share_the_memoized_log() {
        let tmp = tempdir().unwrap();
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
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let keypair = Keypair::from_seed(&[9; 32]);
        let (did, log) = webvh::create_identity("example.com", &keypair, &[], false, Timestamp::now()).unwrap();
        // As fetched from its domain just now: a log given by hand is never
        // fresh online (#344).
        let entry = Cached { did: did.clone(), fetched: Timestamp::now(), body: log, witness: None };
        Resolver::new(&home, true).unwrap().store(&entry);
        for offline in [true, false] {
            let resolver = Resolver::new(&home, offline).unwrap();
            VERIFIED_LOGS.with(|n| n.set(0));
            assert!(matches!(*resolver.resolve(&did).unwrap(), Resolved::Log(_)), "offline: {offline}");
            assert_eq!(VERIFIED_LOGS.with(std::cell::Cell::get), 1, "offline: {offline}");
        }
    }

    /// Serves `body` for every GET on a loopback port, for as long as the
    /// test runs, and returns its origin.
    fn serve(body: String) -> String {
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        serve_raw([head.into_bytes(), body.into_bytes()].concat())
    }

    /// Answers every GET on a loopback port with `response`, status line and
    /// headers included, for as long as the test runs, and returns its origin.
    fn serve_raw(response: Vec<u8>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let _ = stream.write_all(&response);
            }
        });
        origin
    }

    /// #484, S-3: a host that answers with a redirect whose `Location` is
    /// 60 KB and malformed fails the lookup with an error of at most a few
    /// KB, which the memo keeps and gives again: not the header whole.
    #[test]
    fn a_long_malformed_location_is_not_echoed_whole() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let mut response = b"HTTP/1.1 302 Found\r\nLocation: /".to_vec();
        response.extend(std::iter::repeat_n(0xFF, 60_000));
        response.extend(b"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let mut resolver = Resolver::new(&home, false).unwrap();
        resolver.origin_override = Some(serve_raw(response));
        for lookup in ["first", "memoised"] {
            let err = format!("{:#}", resolver.resolve("did:web:example.com").unwrap_err());
            assert!(err.contains("location header is malformed"), "{lookup}: {err}");
            assert!(err.len() < 4 * 1024 && err.ends_with('…'), "{lookup}: {} bytes", err.len());
        }
    }

    /// A lookup that refetches a cached `did:webvh` log verifies the cached
    /// log once, as the log the fetched one must extend, and the fetched log
    /// once: past the TTL, and on [`Resolver::with_resolved`]'s refetch
    /// after a failed signature, which a remote party can trigger (#274).
    #[test]
    fn a_refetched_webvh_log_verifies_the_cached_log_once_per_lookup() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let keypair = Keypair::from_seed(&[10; 32]);
        let (did, log) = webvh::create_identity("example.com", &keypair, &[], false, Timestamp::now()).unwrap();
        let origin = serve(log.clone());
        let online = || {
            let mut resolver = Resolver::new(&home, false).unwrap();
            resolver.origin_override = Some(origin.clone());
            resolver
        };
        let count = || VERIFIED_LOGS.with(std::cell::Cell::get);

        // Past the TTL: one verify of the cached log (for its TTL, and as
        // the log to extend), one of the fetched log.
        let resolver = online();
        resolver.add_webvh_log(&did, log, None).unwrap();
        let mut stale = resolver.read_cache(&did).unwrap();
        stale.fetched = stale.fetched.checked_sub(SignedDuration::from_hours(24 * 400)).unwrap();
        resolver.store(&stale);
        let resolver = online();
        VERIFIED_LOGS.with(|n| n.set(0));
        assert!(matches!(*resolver.resolve(&did).unwrap(), Resolved::Log(_)));
        assert!(resolver.fetched.borrow().contains(&did), "a stale entry is fetched again");
        assert_eq!(count(), 2, "past the TTL: the cached log once, the fetched log once");

        // A failed signature against the (now fresh) cached log: the first
        // lookup verifies it once; the refetch verifies it once more, as the
        // log to extend, and the fetched log once.
        let resolver = online();
        VERIFIED_LOGS.with(|n| n.set(0));
        let tries = std::cell::Cell::new(0);
        let checked = resolver.with_resolved(&did, |_| {
            tries.set(tries.get() + 1);
            if tries.get() == 1 {
                bail!("bad signature");
            }
            Ok(())
        });
        checked.unwrap();
        assert_eq!(tries.get(), 2, "the failed check is retried after a refetch");
        assert!(resolver.fetched.borrow().contains(&did));
        assert_eq!(count(), 3, "lookup: the cached log once; refetch: the cached log once, the fetched log once");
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

    /// A cache entry is replaced whole, never rewritten in place (#289): a
    /// hard link to the old entry keeps the old bytes.
    #[cfg(unix)]
    #[test]
    fn cache_entries_are_replaced_whole() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let resolver = Resolver::new(&home, true).unwrap();
        let entry =
            Cached { did: "did:web:example.com".into(), fetched: Timestamp::now(), body: "{}".into(), witness: None };
        let path = resolver.cache_path(&entry.did);
        create_dir_all(path.parent().unwrap()).unwrap();
        write(&path, "old").unwrap();
        let old = tmp.path().join("old");
        fs::hard_link(&path, &old).unwrap();
        resolver.store(&entry);
        assert_eq!(resolver.read_cache(&entry.did).unwrap().body, "{}");
        assert_eq!(fs::read_to_string(&old).unwrap(), "old", "replaced, not truncated and rewritten");
    }

    /// A `did:web` issuer's document listing `extra` other keys ahead of its
    /// signing key `#key-1` (seed 11), as JSON.
    fn issuer_document(did: &str, extra: usize) -> Json {
        let other = Keypair::from_seed(&[8; 32]).public().to_multibase();
        let mut methods: Vec<Json> = (0..extra)
            .map(
                |n| serde_json::json!({ "id": format!("#other-{n}"), "type": "Multikey", "publicKeyMultibase": other }),
            )
            .collect();
        let key = Keypair::from_seed(&[11; 32]).public().to_multibase();
        methods.push(serde_json::json!({ "id": "#key-1", "type": "Multikey", "publicKeyMultibase": key }));
        let mut listed: Vec<Json> = (0..extra).map(|n| Json::from(format!("#other-{n}"))).collect();
        listed.push(Json::from("#key-1"));
        serde_json::json!({ "id": did, "verificationMethod": methods, "assertionMethod": listed })
    }

    /// An offline resolver whose cache holds `document` (fetched just now).
    fn resolver_with(home: &Home, document: &Json) -> Resolver {
        let resolver = Resolver::new(home, true).unwrap();
        let did = document["id"].as_str().unwrap().to_owned();
        resolver.store(&Cached { did, fetched: Timestamp::now(), body: document.to_string(), witness: None });
        resolver
    }

    /// A credential and a `vc+jwt` of atom `n`, signed by `did`'s `#key-1`.
    fn signed_by(did: &str, n: usize) -> (Json, String) {
        let signer = DidDocument::from_json(&issuer_document(did, 0)).unwrap();
        let atom = TrustAtom::new(did, format!("https://example.com/{n}")).with_value("0.5".parse().unwrap());
        let key = Keypair::from_seed(&[11; 32]);
        (
            did::sign_atom_as(&atom, &key, &signer, Timestamp::UNIX_EPOCH).unwrap(),
            jose::sign_atom_as(&atom, &key, &signer, Timestamp::UNIX_EPOCH).unwrap(),
        )
    }

    /// A `trust verify` stream indexes each issuer document once, on its
    /// second signature, and answers every signature as the per-call check
    /// does (#361): a lone signature indexes nothing; credentials and JWTs
    /// by one issuer share one index; each issuer has its own; a forgery
    /// fails with the same error before and after its issuer is indexed.
    #[test]
    fn a_verify_stream_indexes_each_issuer_document_once() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let (alice, bob) = ("did:web:alice.example", "did:web:bob.example");
        let (alice_doc, bob_doc) = (issuer_document(alice, 3), issuer_document(bob, 3));
        resolver_with(&home, &alice_doc);
        let resolver = resolver_with(&home, &bob_doc);
        let count = || INDEXED_DOCUMENTS.with(std::cell::Cell::get);
        INDEXED_DOCUMENTS.with(|n| n.set(0));

        let (credential, jwt) = signed_by(alice, 0);
        let mut forged = credential.clone();
        forged["credentialSubject"]["value"] = Json::from("-1");
        let per_call = did::verify_atom_with(&forged, &DidDocument::from_json(&alice_doc).unwrap()).unwrap_err();
        let lone = resolver.verify(&forged);
        assert_eq!((lone.valid, lone.error.as_deref()), (false, Some(per_call.to_string().as_str())));
        assert_eq!(count(), 0, "a lone signature is checked against the document as it is");

        assert!(resolver.verify(&credential).valid);
        assert_eq!(count(), 1, "the second signature indexes the document");
        for n in 1..20 {
            let (credential, jwt) = signed_by(alice, n);
            assert!(resolver.verify(&credential).valid, "{n}");
            assert!(resolver.verify_vc_jwt(&jwt).valid, "{n}");
        }
        assert!(resolver.verify_vc_jwt(&jwt).valid);
        assert_eq!(count(), 1, "credentials and JWTs by one issuer share its index");
        let indexed = resolver.verify(&forged);
        assert_eq!(format!("{indexed:?}"), format!("{lone:?}"), "the indexed check fails as the lone one did");

        for n in 0..3 {
            let (credential, _) = signed_by(bob, n);
            assert!(resolver.verify(&credential).valid, "{n}");
        }
        assert_eq!(count(), 2, "each issuer has its own index");
        // Alice's signature against Bob's document is refused, as before.
        let mut stolen = credential.clone();
        stolen["issuer"] = Json::from(bob);
        let per_call = did::verify_atom_with(&stolen, &DidDocument::from_json(&bob_doc).unwrap()).unwrap_err();
        assert_eq!(resolver.verify(&stolen).error, Some(per_call.to_string()));
    }

    /// Verifies `SIGNATURES` credentials and as many JWTs by `did` through
    /// `resolver` (its document already resolved), and returns how long
    /// that took.
    fn timed_stream(resolver: &Resolver, did: &str) -> Duration {
        const SIGNATURES: usize = 200;
        resolver.resolve(did).unwrap();
        let (credential, jwt) = signed_by(did, 0);
        let started = std::time::Instant::now();
        for _ in 0..SIGNATURES {
            assert!(resolver.verify(&credential).valid);
            assert!(resolver.verify_vc_jwt(&jwt).valid);
        }
        started.elapsed()
    }

    /// A `trust verify` stream by an issuer whose document lists many keys
    /// ahead of its signing key costs about what it does with a one-key
    /// document: the document is indexed once, not once per signature,
    /// which cost signatures × entries (#361). The bound is against a
    /// same-run baseline, so a slow runner does not trip it.
    #[test]
    fn a_verify_stream_does_not_index_a_long_key_list_per_signature() {
        const ENTRIES: usize = 20_000;
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let (small, large) = ("did:web:small.example", "did:web:large.example");
        resolver_with(&home, &issuer_document(small, 0));
        let resolver = resolver_with(&home, &issuer_document(large, ENTRIES));
        let baseline = timed_stream(&resolver, small);
        let lengthened = timed_stream(&resolver, large);
        assert!(
            lengthened < baseline * 2 + Duration::from_millis(200),
            "verifying took {lengthened:?}, against {baseline:?} with a one-key document"
        );
    }

    /// A log given by hand (`trust did resolve --log`) proves the DID's
    /// history, not that its domain serves it (#344, S-5): it is cached as
    /// never fetched, so offline it is used, and online the first lookup
    /// fetches the log from the domain, failing when the domain serves no
    /// valid log. A log's own `ttl`, up to 2^31 s, is capped at a day.
    #[test]
    fn a_given_log_is_checked_against_its_domain_and_its_ttl_is_capped() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let keypair = Keypair::from_seed(&[17; 32]);
        let created = Timestamp::now().checked_sub(SignedDuration::from_hours(2)).unwrap();
        let (did, v1) = webvh::create_identity("example.com", &keypair, &[], false, created).unwrap();
        let mut ttl = serde_json::Map::new();
        ttl.insert("ttl".into(), serde_json::json!(1_u64 << 31));
        let state = webvh::identity_document(&did, &keypair.public(), 1);
        let an_hour_later = created.checked_add(SignedDuration::from_hours(1)).unwrap();
        let log = webvh::append(&did, &v1, state, ttl, an_hour_later, &keypair).unwrap();
        let via = |origin: String| {
            let mut resolver = Resolver::new(&home, false).unwrap();
            resolver.origin_override = Some(origin);
            resolver
        };
        Resolver::new(&home, true).unwrap().add_webvh_log(&did, log.clone(), None).unwrap();

        let offline = Resolver::new(&home, true).unwrap();
        assert!(matches!(*offline.resolve(&did).unwrap(), Resolved::Log(_)), "offline, the given log is used");
        assert!(via(serve(String::new())).resolve(&did).is_err(), "online, the domain must serve a valid log");
        let origin = serve(log);
        let resolver = via(origin.clone());
        resolver.resolve(&did).unwrap();
        assert!(resolver.fetched.borrow().contains(&did), "the first online lookup fetches");
        let resolver = via(origin.clone());
        resolver.resolve(&did).unwrap();
        assert!(!resolver.fetched.borrow().contains(&did), "a log fetched from its domain is used for a while");

        let mut entry = resolver.read_cache(&did).unwrap();
        entry.fetched = entry.fetched.checked_sub(SignedDuration::from_hours(25)).unwrap();
        resolver.store(&entry);
        let resolver = via(origin);
        resolver.resolve(&did).unwrap();
        assert!(resolver.fetched.borrow().contains(&did), "a ttl of 2^31 s is capped at a day");
    }

    /// #372: the DID cache's directory in the trust home is made only after
    /// the links on its path pass the `-o` check (#333, #350): through
    /// another user's link in `/tmp` nothing is cached (caching is best
    /// effort, so the run goes on).
    #[cfg(unix)]
    #[test]
    fn the_cache_dir_is_not_made_through_another_users_link() {
        let Some(tmp) = crate::io::TmpLink::new("cache-link-test") else { return };
        let home = Home::new(Some(tmp.link.join("home"))).unwrap();
        let resolver = Resolver::new(&home, true).unwrap();
        let entry = Cached {
            did: "did:web:example.com".to_owned(),
            fetched: Timestamp::now(),
            body: "{}".to_owned(),
            witness: None,
        };
        {
            let _other = crate::io::AsUser::other();
            resolver.store(&entry);
        }
        assert_eq!(tmp.made(), Vec::<String>::new(), "nothing was made through the link");
        resolver.store(&entry);
        assert!(resolver.cache_path(&entry.did).exists(), "the caller's own link is followed");
    }

    /// #372: a `did:webvh` log is cached ([`Resolver::store_webvh`], which
    /// makes the cache directory and takes the DID's lock in it before
    /// [`Resolver::store`]) only after the links on the cache's path pass
    /// the `-o` check: through another user's link in `/tmp` nothing is
    /// made, and the log is still used.
    #[cfg(unix)]
    #[test]
    fn a_webvh_log_is_not_cached_through_another_users_link() {
        let Some(tmp) = crate::io::TmpLink::new("webvh-cache-link-test") else { return };
        let home = Home::new(Some(tmp.link.join("home"))).unwrap();
        let resolver = Resolver::new(&home, true).unwrap();
        let first = Keypair::from_seed(&[17; 32]);
        let created: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        let (did, v1) = webvh::create_identity("example.com", &first, &[], false, created).unwrap();
        {
            let _other = crate::io::AsUser::other();
            resolver.add_webvh_log(&did, v1.clone(), None).unwrap();
        }
        assert_eq!(tmp.made(), Vec::<String>::new(), "nothing was made through the link");
        Resolver::new(&home, true).unwrap().add_webvh_log(&did, v1.clone(), None).unwrap();
        assert_eq!(resolver.read_cache(&did).unwrap().body, v1, "the caller's own link is followed");
    }

    /// The warnings this thread printed with [`warn`] since the last call.
    fn take_warnings() -> Vec<String> {
        WARNINGS.with(|seen| std::mem::take(&mut *seen.borrow_mut()))
    }

    /// #391, S-4: a forked log given with `--log` (never fetched) gives way
    /// to the log the DID's domain serves, though that does not extend it,
    /// with a warning naming the dropped log. The rollback guard still
    /// holds for a log the domain served: the fork, given again, is refused.
    #[test]
    fn a_domain_log_replaces_a_forked_given_log() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let (first, second) = (Keypair::from_seed(&[21; 32]), Keypair::from_seed(&[22; 32]));
        let created = Timestamp::now().checked_sub(SignedDuration::from_hours(3)).unwrap();
        let (did, v1) = webvh::create_identity("example.com", &first, &[], false, created).unwrap();
        let at = |hours: i64| created.checked_add(SignedDuration::from_hours(hours)).unwrap();
        let honest = webvh::rotate_identity(&did, &v1, &first, &second, None, at(1)).unwrap();
        let fork = webvh::rotate_identity(&did, &v1, &first, &second, None, at(2)).unwrap();
        let honest_id = webvh::verify_log(&did, &honest, None, None).unwrap().latest().version_id.clone();

        Resolver::new(&home, true).unwrap().add_webvh_log(&did, fork.clone(), None).unwrap();
        let mut online = Resolver::new(&home, false).unwrap();
        online.origin_override = Some(serve(honest.clone()));
        take_warnings();
        let Resolved::Log(log) = &*online.resolve(&did).unwrap() else { panic!("a did:webvh resolves to a log") };
        assert_eq!(log.latest().version_id, honest_id, "the domain's log is used");
        assert_eq!(online.read_cache(&did).unwrap().body, honest, "and cached");
        let warnings = take_warnings();
        assert!(
            warnings.len() == 1
                && warnings[0].contains("does not extend the one given with `--log`")
                && warnings[0].contains("dropping the given one"),
            "{warnings:?}"
        );

        // The fork, given again, does not replace the domain's log.
        let kept = Resolver::new(&home, true).unwrap().add_webvh_log(&did, fork, None).unwrap();
        let Resolved::Log(kept) = &*kept else { panic!("a did:webvh resolves to a log") };
        assert_eq!(kept.latest().version_id, honest_id);
        assert_eq!(online.read_cache(&did).unwrap().body, honest);
    }

    /// #391, S-4: giving the cached domain log again with `--log` keeps it
    /// marked as fetched, so the host's older, pre-rotation log is refused
    /// (the cold reader's repro: domain v2 cached, `--log` v2, host v1).
    /// And a longer given log (v3) is never rolled back by an older domain
    /// log either: only a log that is not a prefix of it replaces it.
    #[test]
    fn a_regiven_domain_log_is_not_rolled_back_by_an_older_domain_log() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let keys = [21, 22, 23].map(|seed| Keypair::from_seed(&[seed; 32]));
        let created = Timestamp::now().checked_sub(SignedDuration::from_hours(3)).unwrap();
        let (did, v1) = webvh::create_identity("example.com", &keys[0], &[], false, created).unwrap();
        let at = |hours: i64| created.checked_add(SignedDuration::from_hours(hours)).unwrap();
        let v2 = webvh::rotate_identity(&did, &v1, &keys[0], &keys[1], None, at(1)).unwrap();
        let v3 = webvh::rotate_identity(&did, &v2, &keys[1], &keys[2], None, at(2)).unwrap();
        let id = |log: &str| webvh::verify_log(&did, log, None, None).unwrap().latest().version_id.clone();
        let via = |body: &str| {
            let mut resolver = Resolver::new(&home, false).unwrap();
            resolver.origin_override = Some(serve(body.to_owned()));
            resolver
        };
        let latest = |resolver: &Resolver| {
            let Resolved::Log(log) = &*resolver.resolve(&did).unwrap() else { panic!("a did:webvh resolves to a log") };
            log.latest().version_id.clone()
        };

        // The domain serves v2, which is cached; `--log` gives v2 again.
        assert_eq!(latest(&via(&v2)), id(&v2));
        Resolver::new(&home, true).unwrap().add_webvh_log(&did, v2.clone(), None).unwrap();
        let cached = Resolver::new(&home, true).unwrap().read_cache(&did).unwrap();
        assert_ne!(cached.fetched, Timestamp::UNIX_EPOCH, "the domain's log stays marked as fetched");
        // The host then serves v1: v2 is kept, fresh or stale.
        take_warnings();
        assert_eq!(latest(&via(&v1)), id(&v2), "a fresh domain log is used");
        let mut stale = cached;
        stale.fetched = stale.fetched.checked_sub(SignedDuration::from_hours(25)).unwrap();
        Resolver::new(&home, true).unwrap().store(&stale);
        assert_eq!(latest(&via(&v1)), id(&v2), "a stale one is not rolled back");
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("an older copy of the cached log"), "{warnings:?}");

        // A longer log given with `--log` (v3) is never rolled back to v1.
        Resolver::new(&home, true).unwrap().add_webvh_log(&did, v3.clone(), None).unwrap();
        assert_eq!(latest(&via(&v1)), id(&v3), "the domain's older log does not replace the given one");
        assert_eq!(Resolver::new(&home, true).unwrap().read_cache(&did).unwrap().body, v3);
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("an older copy of the cached log"), "{warnings:?}");
    }

    /// #391, S-7: a cache entry dated in the future is stale online, for
    /// `did:web` and `did:webvh`: the DID is fetched again.
    #[test]
    fn a_cache_entry_dated_in_the_future_is_fetched_again() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let future = Timestamp::now().checked_add(SignedDuration::from_hours(24 * 365)).unwrap();
        let keypair = Keypair::from_seed(&[23; 32]);
        let (webvh_did, log) = webvh::create_identity("example.com", &keypair, &[], false, Timestamp::now()).unwrap();
        let document = issuer_document("did:web:example.com", 0);
        for (did, body) in [(webvh_did.as_str(), log), ("did:web:example.com", document.to_string())] {
            let mut resolver = Resolver::new(&home, false).unwrap();
            resolver.origin_override = Some(serve(body.clone()));
            resolver.store(&Cached { did: did.to_owned(), fetched: future, body, witness: None });
            resolver.resolve(did).unwrap();
            assert!(resolver.fetched.borrow().contains(did), "{did}: a future entry is stale");
        }
    }

    /// #391, S-8: a warning that prints a DID escapes its controls: a
    /// `did:webvh` path may carry U+202E, which would reorder the line.
    #[test]
    fn warnings_escape_the_controls_in_a_did() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let resolver = Resolver::new(&home, true).unwrap();
        // A file where the cache directory goes: caching fails, with a warning.
        create_dir_all(home.cache_dir()).unwrap();
        write(&resolver.cache_dir, "").unwrap();
        let did = "did:web:example.com:a\u{202e}b";
        take_warnings();
        resolver.store(&Cached { did: did.to_owned(), fetched: Timestamp::now(), body: "{}".into(), witness: None });
        let warnings = take_warnings();
        assert!(
            warnings.len() == 1
                && warnings[0].contains("could not cache did:web:example.com:a\\u{202e}b")
                && !warnings[0].contains('\u{202e}'),
            "{warnings:?}"
        );
    }

    /// #391, S-5: on Unix, a cache entry another user owns (planted in a
    /// shared `--home`, with their key and a far future date) is not used:
    /// it is skipped with a warning naming the DID, and the DID is fetched.
    /// Offline it is not in the cache at all.
    #[cfg(unix)]
    #[test]
    fn a_cache_entry_another_user_owns_is_skipped() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let did = "did:web:example.com";
        let resolver = resolver_with(&home, &issuer_document(did, 0));
        assert!(resolver.read_cache(did).is_some(), "the caller's own entry is used");
        let other = crate::io::AsUser::other();
        take_warnings();
        assert!(resolver.read_cache(did).is_none(), "another user's is not");
        let warnings = take_warnings();
        assert!(
            warnings.len() == 1
                && warnings[0].contains(&format!("not using the cached copy of {did}"))
                && warnings[0].contains("another user"),
            "{warnings:?}"
        );
        // Refused for the cache directory, which is checked before the entry.
        let dir_refusal = format!("refusing to use {}: another user", resolver.cache_dir.display());
        assert!(warnings[0].contains(&dir_refusal), "{warnings:?}");
        let err = format!("{:#}", Resolver::new(&home, true).unwrap().resolve(did).unwrap_err());
        assert!(err.contains("not in the cache"), "{err}");
        let mut online = Resolver::new(&home, false).unwrap();
        online.origin_override = Some(serve(issuer_document(did, 0).to_string()));
        online.resolve(did).unwrap();
        drop(other);
        assert!(online.fetched.borrow().contains(did), "fetched again");
    }

    /// #391, S-5: a cache entry that is not a regular file (here a
    /// directory, in the caller's own cache directory) is skipped with a
    /// warning naming the DID, not read.
    #[cfg(unix)]
    #[test]
    fn a_cache_entry_that_is_not_a_regular_file_is_skipped() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let did = "did:web:example.com";
        let resolver = Resolver::new(&home, true).unwrap();
        create_dir_all(resolver.cache_path(did)).unwrap();
        take_warnings();
        assert!(resolver.read_cache(did).is_none());
        let warnings = take_warnings();
        assert!(
            warnings.len() == 1
                && warnings[0].contains(&format!("not using the cached copy of {did}"))
                && warnings[0].contains("not a regular file"),
            "{warnings:?}"
        );
    }

    /// A `did:webvh` history for the #391 S-4 rule: v2 rotates key 0 out,
    /// v3 rotates key 1 out; `key0_fork` forks v1, signed with key 0, and
    /// `v3_fork` forks v2.
    struct History {
        did: String,
        v2: String,
        v3: String,
        key0_fork: String,
        v3_fork: String,
    }

    fn history() -> History {
        let keys = [21, 22, 23, 24].map(|seed| Keypair::from_seed(&[seed; 32]));
        let created = Timestamp::now().checked_sub(SignedDuration::from_hours(5)).unwrap();
        let at = |hours: i64| created.checked_add(SignedDuration::from_hours(hours)).unwrap();
        let (did, v1) = webvh::create_identity("example.com", &keys[0], &[], false, created).unwrap();
        let v2 = webvh::rotate_identity(&did, &v1, &keys[0], &keys[1], None, at(1)).unwrap();
        let v3 = webvh::rotate_identity(&did, &v2, &keys[1], &keys[2], None, at(2)).unwrap();
        let key0_fork = webvh::rotate_identity(&did, &v1, &keys[0], &keys[3], None, at(3)).unwrap();
        let v3_fork = webvh::rotate_identity(&did, &v2, &keys[1], &keys[3], None, at(4)).unwrap();
        History { did, v2, v3, key0_fork, v3_fork }
    }

    impl History {
        fn id(&self, log: &str) -> String {
            webvh::verify_log(&self.did, log, None, None).unwrap().latest().version_id.clone()
        }

        /// The latest version id resolved online from a host serving `log`.
        fn served(&self, home: &Home, log: &str) -> String {
            let mut resolver = Resolver::new(home, false).unwrap();
            resolver.origin_override = Some(serve(log.to_owned()));
            let Resolved::Log(log) = &*resolver.resolve(&self.did).unwrap() else { panic!("a did:webvh is a log") };
            log.latest().version_id.clone()
        }

        fn give(&self, home: &Home, log: &str) {
            Resolver::new(home, true).unwrap().add_webvh_log(&self.did, log.to_owned(), None).unwrap();
        }

        /// Makes the cache entry stale, keeping its `served` field.
        fn age(&self, home: &Home) -> CacheFile<Cached> {
            let resolver = Resolver::new(home, true).unwrap();
            let mut file = resolver.read_cache_file(&self.did).unwrap();
            file.entry.fetched = file.entry.fetched.checked_sub(SignedDuration::from_hours(25)).unwrap();
            resolver.write_cache(&file.entry, file.served.clone());
            file
        }
    }

    /// #391, S-4 by the rule: a forked v3 given with `--log` over the
    /// domain's v2 is taken but never marked as fetched, and the domain's
    /// v3 replaces it, though it does not extend it.
    #[test]
    fn the_domain_replaces_a_given_fork_that_extends_the_log_it_served() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        h.give(&home, &h.v3_fork);
        let file = Resolver::new(&home, true).unwrap().read_cache_file(&h.did).unwrap();
        assert_eq!((file.entry.fetched, file.served), (Timestamp::UNIX_EPOCH, Some(h.id(&h.v2))));
        take_warnings();
        assert_eq!(h.served(&home, &h.v3), h.id(&h.v3), "the domain's v3 replaces the given fork");
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("dropping the given one"), "{warnings:?}");
    }

    /// #391, S-4, the round-3 repro (7515518835) with a fork: the domain's
    /// v2, given again, stays the longest log the domain served, so a fork
    /// of v1 signed with rotated-out key 0 is refused, stale or not.
    #[test]
    fn a_regiven_domain_log_refuses_a_fork_signed_with_a_rotated_out_key() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        h.give(&home, &h.v2);
        assert_eq!(h.age(&home).served, Some(h.id(&h.v2)));
        take_warnings();
        assert_eq!(h.served(&home, &h.key0_fork), h.id(&h.v2), "the fork does not replace v2");
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("does not extend the cached one"), "{warnings:?}");
    }

    /// #391, S-4, the round-4 repro (7515697137): a longer log given with
    /// `--log` (v3) over the domain's v2 keeps v2 as served, so the host's
    /// fork of v1, signed with rotated-out key 0, does not replace v3.
    #[test]
    fn a_longer_given_log_refuses_a_fork_of_the_log_the_domain_served() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        h.give(&home, &h.v3);
        take_warnings();
        assert_eq!(h.served(&home, &h.key0_fork), h.id(&h.v3), "the fork does not replace v3");
        assert_eq!(Resolver::new(&home, true).unwrap().read_cache(&h.did).unwrap().body, h.v3);
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("does not extend the cached one"), "{warnings:?}");
    }

    /// #391, S-4: with no log served yet, the domain's older copy of a log
    /// given with `--log` (v2 under v3) does not replace it either.
    #[test]
    fn an_older_domain_log_never_replaces_a_given_one() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        h.give(&home, &h.v3);
        take_warnings();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v3), "v2 does not replace v3");
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("an older copy of the cached log"), "{warnings:?}");
    }

    impl History {
        /// The `served` field of the DID's cache file.
        fn served_field(&self, home: &Home) -> Option<String> {
            Resolver::new(home, true).unwrap().read_cache_file(&self.did).unwrap().served
        }
    }

    /// #403, the round-5 repro (7515961456), first probe: the domain's v2,
    /// kept out as an older copy of a v3 given with `--log`, is recorded as
    /// served, so the host's later fork of v1, signed with rotated-out key
    /// 0, does not replace v3 (which would drop the v2 the domain served).
    /// The refused fork is never recorded.
    #[test]
    fn a_domain_log_kept_out_as_an_older_copy_is_recorded_as_served() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        h.give(&home, &h.v3);
        assert_eq!(h.served_field(&home), None, "a given log is never served");
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v3), "v2 does not replace v3");
        let file = Resolver::new(&home, true).unwrap().read_cache_file(&h.did).unwrap();
        assert_eq!((file.entry.fetched, file.served), (Timestamp::UNIX_EPOCH, Some(h.id(&h.v2))), "v2 was served");
        take_warnings();
        assert_eq!(h.served(&home, &h.key0_fork), h.id(&h.v3), "the fork does not replace v3");
        assert_eq!(h.served_field(&home), Some(h.id(&h.v2)), "the refused fork is not recorded");
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("does not extend the cached one"), "{warnings:?}");
    }

    /// #403, the round-5 repro (7515961456), second probe: a domain log that
    /// replaces the cached one is recorded as served, the old `served`
    /// never kept: after the domain's v2 then v3, the host's fork of v2
    /// does not replace v3.
    #[test]
    fn a_domain_write_records_its_log_as_served() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        assert_eq!(h.served_field(&home), Some(h.id(&h.v2)));
        h.age(&home);
        assert_eq!(h.served(&home, &h.v3), h.id(&h.v3));
        assert_eq!(h.served_field(&home), Some(h.id(&h.v3)), "the domain's write updates `served`");
        h.age(&home);
        take_warnings();
        assert_eq!(h.served(&home, &h.v3_fork), h.id(&h.v3), "the fork of v2 does not replace v3");
        assert_eq!(h.served_field(&home), Some(h.id(&h.v3)));
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("does not extend the cached one"), "{warnings:?}");
    }

    /// #405: on Unix, a `cache/` that is a symbolic link is not trusted: it
    /// could name an older copy of the cache, with an older `cache/did`
    /// swapped in. Its entries are not read, with a warning naming it, and
    /// nothing is written through it.
    #[cfg(unix)]
    #[test]
    fn a_cache_dir_that_is_a_link_is_not_trusted() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        let older = tmp.path().join("older-cache");
        fs::rename(home.cache_dir(), &older).unwrap();
        std::os::unix::fs::symlink(&older, home.cache_dir()).unwrap();
        take_warnings();
        let err = format!("{:#}", Resolver::new(&home, true).unwrap().resolve(&h.did).unwrap_err());
        assert!(err.contains("not in the cache"), "{err}");
        let warnings = take_warnings();
        let refusal = format!("refusing to use {}: it is a symbolic link", home.cache_dir().display());
        assert!(warnings.len() == 1 && warnings[0].contains(&refusal), "{warnings:?}");
        assert_eq!(h.served(&home, &h.v3), h.id(&h.v3), "online, the domain's log is used");
        let behind = Resolver::new(&home, true).unwrap().cache_path(&h.did);
        let behind = older.join("did").join(behind.file_name().unwrap());
        let file: CacheFile<Cached> = serde_json::from_slice(&fs::read(behind).unwrap()).unwrap();
        assert_eq!(file.entry.body, h.v2, "nothing is written through the link");
    }

    /// #405: on Unix, the DID cache is not trusted when another user owns
    /// `cache/` or the trust home above it, not only `cache/did`: whoever
    /// owns either could swap in an older `cache/did`. Each is checked,
    /// `cache/did` first.
    #[cfg(unix)]
    #[test]
    fn a_cache_or_home_dir_another_user_owns_is_not_trusted() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().join("home"))).unwrap();
        create_dir(home.dir()).unwrap();
        let resolver = Resolver::new(&home, true).unwrap();
        let refused = |dir: &std::path::Path| {
            let _other = crate::io::AsUser::other();
            let err = resolver.check_cache_dirs().unwrap_err().to_string();
            assert!(err.contains(&format!("refusing to use {}: another user", dir.display())), "{err}");
            take_warnings();
            assert!(resolver.read_cache("did:web:example.com").is_none());
        };
        refused(home.dir());
        create_dir(home.cache_dir()).unwrap();
        refused(&home.cache_dir());
        create_dir(&resolver.cache_dir).unwrap();
        refused(&resolver.cache_dir);
        resolver.check_cache_dirs().unwrap();
    }

    /// #406: on Unix, a `did:webvh` lookup with a `cache/did` another user
    /// owns warns once, not once per read of the cache, and writes no entry
    /// there: online, and for a log given with `--log`.
    #[cfg(unix)]
    #[test]
    fn a_cache_dir_another_user_owns_warns_once_and_takes_no_entry() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let resolver = Resolver::new(&home, true).unwrap();
        create_dir_all(&resolver.cache_dir).unwrap();
        let path = resolver.cache_path(&h.did);
        let _other = crate::io::AsUser::other();
        let once = |warnings: Vec<String>| {
            assert!(
                warnings.len() == 1
                    && warnings[0].contains(&format!("not using the cached copy of {}", h.did))
                    && warnings[0].contains("another user"),
                "{warnings:?}"
            );
        };
        take_warnings();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2), "the domain's log is used");
        once(take_warnings());
        assert!(!path.exists(), "no entry is written");
        h.give(&home, &h.v3);
        once(take_warnings());
        assert!(!path.exists(), "no entry is written");
        assert!(LOCKED_AT_WRITE.with(|seen| seen.borrow().is_empty()), "nothing was cached");
    }

    /// #406: on Unix, a `did:web` lookup writes no entry into a `cache/did`
    /// another user owns either, and warns once.
    #[cfg(unix)]
    #[test]
    fn a_did_web_lookup_takes_no_entry_in_a_cache_dir_another_user_owns() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let did = "did:web:example.com";
        let mut resolver = Resolver::new(&home, false).unwrap();
        resolver.origin_override = Some(serve(issuer_document(did, 0).to_string()));
        create_dir_all(&resolver.cache_dir).unwrap();
        let _other = crate::io::AsUser::other();
        take_warnings();
        resolver.resolve(did).unwrap();
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("another user"), "{warnings:?}");
        assert!(!resolver.cache_path(did).exists(), "no entry is written");
    }

    /// #406, round 2: on Unix, with a trust home another user owns and no
    /// `cache/` yet, a `did:webvh` lookup warns once and makes nothing in
    /// the home: the cache is checked before its directory is made, online
    /// and for a log given with `--log`.
    #[cfg(unix)]
    #[test]
    fn a_home_another_user_owns_gets_no_cache_dir() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().join("home"))).unwrap();
        create_dir(home.dir()).unwrap();
        let _other = crate::io::AsUser::other();
        let once = |warnings: Vec<String>| {
            assert!(
                warnings.len() == 1
                    && warnings[0].contains(&format!("not using the cached copy of {}", h.did))
                    && warnings[0].contains("another user"),
                "{warnings:?}"
            );
        };
        take_warnings();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2), "the domain's log is used");
        once(take_warnings());
        assert!(!home.cache_dir().exists(), "no cache directory is made");
        h.give(&home, &h.v3);
        once(take_warnings());
        assert!(!home.cache_dir().exists(), "no cache directory is made");
    }

    /// #405, round 2: on Unix, with `cache/` a symbolic link and no `did/`
    /// behind it, a `did:webvh` lookup makes nothing through the link.
    #[cfg(unix)]
    #[test]
    fn nothing_is_made_through_a_linked_cache_dir() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().join("home"))).unwrap();
        create_dir(home.dir()).unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, home.cache_dir()).unwrap();
        take_warnings();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2), "the domain's log is used");
        h.give(&home, &h.v3);
        let warnings = take_warnings();
        let refusal = format!("refusing to use {}: it is a symbolic link", home.cache_dir().display());
        assert!(warnings.iter().all(|w| w.contains(&refusal)), "{warnings:?}");
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0, "nothing is made through the link");
    }

    /// #419 (arc4 S-5): a log the domain served, cached and dated ahead of
    /// the local clock (here v2, dated two hours from now, as when the
    /// clock was set back), is not used, but stays the floor a new log must
    /// extend: online it is what the DID is refetched against, and the
    /// host's fork of v1 is refused with a warning, fetched or given with
    /// `--log`. The cache and `served` are unchanged.
    #[test]
    fn a_cached_log_dated_ahead_of_the_clock_still_refuses_a_fork() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let keys = [31, 32, 33].map(|seed| Keypair::from_seed(&[seed; 32]));
        let now = Timestamp::now();
        let at = |hours: i64| now.checked_add(SignedDuration::from_hours(hours)).unwrap();
        let (did, v1) = webvh::create_identity("example.com", &keys[0], &[], false, at(-5)).unwrap();
        let v2 = webvh::rotate_identity(&did, &v1, &keys[0], &keys[1], None, at(2)).unwrap();
        let fork = webvh::rotate_identity(&did, &v1, &keys[0], &keys[2], None, at(-1)).unwrap();
        let id = |log: &str| webvh::verify_log(&did, log, None, None).unwrap().latest().version_id.clone();
        assert!(webvh::verify_log(&did, &v2, None, Some(now)).is_err(), "v2 is ahead of the clock");

        // v2, as its domain served it a day ago: stale, so refetched.
        let stale = Cached { did: did.clone(), fetched: at(-25), body: v2.clone(), witness: None };
        Resolver::new(&home, true).unwrap().write_cache(&stale, Some(id(&v2)));
        let unchanged = || {
            let file = Resolver::new(&home, true).unwrap().read_cache_file(&did).unwrap();
            assert_eq!((file.entry.body, file.served), (v2.clone(), Some(id(&v2))), "the cache is unchanged");
        };
        let refetch = Resolver::new(&home, false).unwrap().cached_webvh(&did).unwrap();
        assert!(matches!(refetch, Cache::Refetch(Some(_))), "v2 is the floor of the refetch");

        let mut online = Resolver::new(&home, false).unwrap();
        online.origin_override = Some(serve(fork.clone()));
        take_warnings();
        let Resolved::Log(log) = &*online.resolve(&did).unwrap() else { panic!("a did:webvh resolves to a log") };
        assert_eq!(log.latest().version_id, id(&v2), "the host's fork is refused");
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("does not extend the cached one"), "{warnings:?}");
        unchanged();

        let kept = Resolver::new(&home, true).unwrap().add_webvh_log(&did, fork, None).unwrap();
        let Resolved::Log(kept) = &*kept else { panic!("a did:webvh resolves to a log") };
        assert_eq!(kept.latest().version_id, id(&v2), "the fork given with `--log` is refused");
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("does not extend the cached one"), "{warnings:?}");
        unchanged();
    }

    /// #416: a `did:webvh` entry with no `served` field, as written before
    /// #408 (here a fork of v2 given with `--log`, read then as "the domain
    /// served nothing"), is a cache miss: offline the DID is not in the
    /// cache, and online the domain's log replaces it, with no warning, and
    /// is written with `served`.
    #[test]
    fn a_webvh_entry_with_no_served_field_is_a_cache_miss() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let resolver = Resolver::new(&home, true).unwrap();
        create_dir_all(&resolver.cache_dir).unwrap();
        let entry =
            Cached { did: h.did.clone(), fetched: Timestamp::UNIX_EPOCH, body: h.v3_fork.clone(), witness: None };
        write(resolver.cache_path(&h.did), serde_json::to_vec(&entry).unwrap()).unwrap();
        assert!(resolver.read_cache_file(&h.did).is_none(), "the entry is not read");
        let err = format!("{:#}", resolver.resolve(&h.did).unwrap_err());
        assert!(err.contains("not in the cache"), "{err}");

        take_warnings();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2), "the domain's log replaces the entry");
        assert_eq!(take_warnings(), Vec::<String>::new());
        assert_eq!(h.served_field(&home), Some(h.id(&h.v2)));
    }

    /// #416: a `did:webvh` log given with `--log` is written with
    /// `"served": null` (the domain served nothing yet), so it is used
    /// offline. A `did:web` entry keeps no `served` field.
    #[test]
    fn a_given_webvh_log_is_written_with_a_null_served_field_and_used_offline() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        h.give(&home, &h.v3);
        let resolver = Resolver::new(&home, true).unwrap();
        let raw = |did: &str| -> Json { serde_json::from_slice(&fs::read(resolver.cache_path(did)).unwrap()).unwrap() };
        let file = raw(&h.did);
        assert_eq!(file.get("served"), Some(&Json::Null), "{file}");
        let Resolved::Log(log) = &*resolver.resolve(&h.did).unwrap() else { panic!("a did:webvh resolves to a log") };
        assert_eq!(log.latest().version_id, h.id(&h.v3), "the given log is used offline");

        let did = "did:web:example.com";
        resolver_with(&home, &issuer_document(did, 0));
        assert_eq!(raw(did).get("served"), None);
    }

    /// #418: on Unix, a cache entry refused as it is read (here a symbolic
    /// link, refused by the same read that refuses an entry another user
    /// owns) is warned about once per DID per run, though a `did:webvh`
    /// lookup reads its entry twice (before its fetch and under the lock).
    #[cfg(unix)]
    #[test]
    fn a_refused_cache_entry_warns_once_per_lookup() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        h.give(&home, &h.v2);
        let path = Resolver::new(&home, true).unwrap().cache_path(&h.did);
        let planted = tmp.path().join("planted.json");
        fs::rename(&path, &planted).unwrap();
        std::os::unix::fs::symlink(&planted, &path).unwrap();
        take_warnings();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2), "the domain's log is used");
        let warnings = take_warnings();
        assert!(
            warnings.len() == 1 && warnings[0].contains(&format!("not using the cached copy of {}", h.did)),
            "{warnings:?}"
        );
    }

    /// #418: on Unix, with a trust home another user owns and no `cache/`
    /// yet, a `did:web` lookup warns once and makes nothing in the home:
    /// [`Resolver::write_cache`], as [`Resolver::store_webvh`] does, checks
    /// the cache before it makes the cache directory.
    #[cfg(unix)]
    #[test]
    fn a_did_web_lookup_makes_no_cache_dir_in_a_home_another_user_owns() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().join("home"))).unwrap();
        create_dir(home.dir()).unwrap();
        let did = "did:web:example.com";
        let mut resolver = Resolver::new(&home, false).unwrap();
        resolver.origin_override = Some(serve(issuer_document(did, 0).to_string()));
        let _other = crate::io::AsUser::other();
        take_warnings();
        resolver.resolve(did).unwrap();
        let warnings = take_warnings();
        assert!(
            warnings.len() == 1
                && warnings[0].contains(&format!("not using the cached copy of {did}"))
                && warnings[0].contains("another user"),
            "{warnings:?}"
        );
        assert!(!home.cache_dir().exists(), "no cache directory is made");
    }

    /// #429, #430: offline, a cached `did:webvh` log refused only for the
    /// clock (its last version dated two hours from now) is reported as
    /// such, not as "not in the cache", which would send the user to
    /// resolve it online. That is what `floor` buys offline: passed `|_|
    /// None`, [`Resolver::cached`] gives the old message.
    #[test]
    fn offline_a_cached_log_dated_ahead_of_the_clock_says_so() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let keys = [41, 42].map(|seed| Keypair::from_seed(&[seed; 32]));
        let now = Timestamp::now();
        let at = |hours: i64| now.checked_add(SignedDuration::from_hours(hours)).unwrap();
        let (did, v1) = webvh::create_identity("example.com", &keys[0], &[], false, at(-5)).unwrap();
        let v2 = webvh::rotate_identity(&did, &v1, &keys[0], &keys[1], None, at(2)).unwrap();
        let id = webvh::verify_log(&did, &v2, None, None).unwrap().latest().version_id.clone();
        let entry = Cached { did: did.clone(), fetched: at(-1), body: v2, witness: None };
        Resolver::new(&home, true).unwrap().write_cache(&entry, Some(id));

        let offline = Resolver::new(&home, true).unwrap();
        let err = format!("{:#}", offline.resolve(&did).unwrap_err());
        assert!(err.contains(&format!("the cached log of {did} is dated ahead of this machine's clock")), "{err}");
        assert!(err.contains("is in the future") && err.contains("check the clock"), "{err}");
        assert!(!err.contains("not in the cache"), "{err}");

        let fresh = |_: &Cached, _: &DidLog| true;
        let valid = |c: &Cached| verify_webvh(c).map_err(Into::into);
        let Err(err) = offline.cached(&did, fresh, valid, |_| None) else { panic!("the log is refused") };
        assert!(format!("{err:#}").contains("not in the cache"), "without `floor`: {err:#}");
    }

    /// #438 (arc6 S-1): a `did:webvh` cache entry refused as it is read
    /// (here for a second hard link, which another user can add from a
    /// directory of their own) is not read as absent: that would drop the
    /// floor, take the host's fork and write it over the entry. The lookup
    /// fails with the refusal, online, offline and with `--log`, and the
    /// entry, `served` included, is unchanged byte for byte. The control:
    /// with one link, the fork is refused with a warning.
    #[cfg(unix)]
    #[test]
    fn a_refused_webvh_cache_entry_fails_the_lookup_and_keeps_its_floor() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        h.age(&home);
        take_warnings();
        assert_eq!(h.served(&home, &h.key0_fork), h.id(&h.v2), "control: the fork is refused");
        let warnings = take_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains("does not extend the cached one"), "{warnings:?}");
        let path = Resolver::new(&home, true).unwrap().cache_path(&h.did);
        let before = fs::read(&path).unwrap();
        assert_eq!(h.served_field(&home), Some(h.id(&h.v2)));

        fs::hard_link(&path, tmp.path().join("second-link.json")).unwrap();
        let refused = |err: anyhow::Error| {
            let err = format!("{err:#}");
            assert!(err.contains("its cached log was refused") && err.contains("hard links"), "{err}");
            assert!(err.contains(&format!("trust did forget {}", h.did)), "{err}");
        };
        let mut online = Resolver::new(&home, false).unwrap();
        online.origin_override = Some(serve(h.key0_fork.clone()));
        refused(online.resolve(&h.did).unwrap_err());
        assert!(!online.fetched.borrow().contains(&h.did), "nothing is fetched");
        refused(Resolver::new(&home, true).unwrap().resolve(&h.did).unwrap_err());
        refused(Resolver::new(&home, true).unwrap().add_webvh_log(&h.did, h.key0_fork.clone(), None).unwrap_err());
        assert_eq!(take_warnings(), Vec::<String>::new());
        assert_eq!(fs::read(&path).unwrap(), before, "the entry and its `served` are unchanged");
    }

    /// #438: a `did:web` entry refused for a second hard link is still
    /// skipped with a warning and fetched again: a `did:web` document has
    /// no history to roll back.
    #[cfg(unix)]
    #[test]
    fn a_hard_linked_did_web_entry_is_fetched_again() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let did = "did:web:example.com";
        let resolver = resolver_with(&home, &issuer_document(did, 0));
        fs::hard_link(resolver.cache_path(did), tmp.path().join("second-link.json")).unwrap();
        let mut online = Resolver::new(&home, false).unwrap();
        online.origin_override = Some(serve(issuer_document(did, 0).to_string()));
        take_warnings();
        online.resolve(did).unwrap();
        let warnings = take_warnings();
        assert!(
            warnings.len() == 1
                && warnings[0].contains(&format!("not using the cached copy of {did}"))
                && warnings[0].contains("hard links"),
            "{warnings:?}"
        );
        assert!(online.fetched.borrow().contains(did), "fetched again");
    }

    /// #438: a `did:webvh` entry that does not parse, as JSON or as UTF-8,
    /// is only stale, not refused ([`unparsable`]): offline the DID is not
    /// in the cache, and online it is fetched again, with no error and no
    /// warning.
    #[test]
    fn an_unparsable_webvh_entry_is_a_cache_miss_not_a_refusal() {
        for garbage in [&b"not json"[..], &[0xff, 0xfe, b'{', b'}'][..]] {
            let (tmp, h) = (tempdir().unwrap(), history());
            let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
            let resolver = Resolver::new(&home, true).unwrap();
            create_dir_all(&resolver.cache_dir).unwrap();
            write(resolver.cache_path(&h.did), garbage).unwrap();
            take_warnings();
            assert!(resolver.cache_file(&h.did).unwrap().is_none(), "{garbage:?} is a miss");
            let err = format!("{:#}", resolver.resolve(&h.did).unwrap_err());
            assert!(err.contains("not in the cache"), "{garbage:?}: {err}");
            assert_eq!(h.served(&home, &h.v2), h.id(&h.v2), "{garbage:?}: fetched again");
            assert_eq!(take_warnings(), Vec::<String>::new(), "{garbage:?}");
        }
    }

    /// #438: a lookup that fails on a refused `did:webvh` entry, here in
    /// [`Resolver::with_resolved`]'s refetch, does not leave the DID in
    /// `bypass_cache`, which would make every later lookup in the run skip
    /// the memo and read the refused entry again.
    #[cfg(unix)]
    #[test]
    fn a_refused_webvh_entry_leaves_no_bypass() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        let path = Resolver::new(&home, true).unwrap().cache_path(&h.did);
        fs::hard_link(&path, tmp.path().join("second-link.json")).unwrap();
        let mut online = Resolver::new(&home, false).unwrap();
        online.origin_override = Some(serve(h.v2.clone()));
        let err = format!("{:#}", online.with_resolved(&h.did, |_| Ok(())).unwrap_err());
        assert!(err.contains("its cached log was refused"), "{err}");
        assert!(!online.bypass_cache.borrow().contains(&h.did), "the refetch's bypass is spent");
    }

    /// #468, S-1: the error for a refused `did:webvh` entry says to restore
    /// it as one file, which keeps the floor, and names `trust did forget`
    /// only with what it drops: a bare `forget` would let
    /// the host's fork in with no prior (as #344 removed it from the
    /// "older copy" warning).
    #[cfg(unix)]
    #[test]
    fn a_refused_webvh_entry_says_to_restore_it_and_what_forget_drops() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        let path = Resolver::new(&home, true).unwrap().cache_path(&h.did);
        fs::hard_link(&path, tmp.path().join("second-link.json")).unwrap();
        let err = format!("{:#}", Resolver::new(&home, true).unwrap().resolve(&h.did).unwrap_err());
        assert!(err.contains("restore the entry as one file you own") && err.contains("which keeps that log"), "{err}");
        let did = &h.did;
        assert!(
            err.contains(&format!(
                "`trust did forget {did}` also clears this, but it drops the rollback protection for {did}"
            )),
            "{err}"
        );
    }

    /// The DID of a cached `did:webvh` log, and the error a lookup of it
    /// with the cache only gives once `refuse` makes its entry refused.
    #[cfg(all(test, unix))]
    fn offline_refusal(refuse: impl FnOnce(&Path)) -> (String, String) {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        refuse(&Resolver::new(&home, true).unwrap().cache_path(&h.did));
        let err = format!("{:#}", Resolver::new(&home, true).unwrap().resolve(&h.did).unwrap_err());
        (h.did.clone(), err)
    }

    /// The advice for an entry another user may have written: forget it,
    /// and never put it back (#484, S-2).
    #[cfg(all(test, unix))]
    fn assert_says_forget_and_not_restore(did: &str, err: &str) {
        assert!(err.contains("its cached log was refused"), "{err}");
        assert!(err.contains("its content may be theirs and must not be put back"), "{err}");
        assert!(err.contains(&format!("Remove it with `trust did forget {did}`")), "{err}");
        assert!(err.contains(&format!("forgetting drops the rollback protection for {did}")), "{err}");
        assert!(!err.contains("copy it back") && !err.contains("which keeps that log"), "{err}");
    }

    /// #484, S-2: a refused `did:webvh` entry that others can write may
    /// hold another user's log, so the error does not say to restore it.
    #[cfg(unix)]
    #[test]
    fn a_group_writable_webvh_entry_says_to_forget_it_not_restore_it() {
        use std::os::unix::fs::PermissionsExt;
        let (did, err) = offline_refusal(|path| fs::set_permissions(path, fs::Permissions::from_mode(0o664)).unwrap());
        assert!(err.contains("group- or world-writable"), "{err}");
        assert_says_forget_and_not_restore(&did, &err);
        assert!(!err.contains("`chmod go-w` it, after"), "the refusal's remedy keeps the entry: {err}");
        assert!(!err.contains("--log"), "a given log guards nothing after forget: {err}");
        assert!(!err.contains("chmod"), "no remedy that keeps the entry, however io.rs words it: {err}");
    }

    /// #484, S-2: so does a refused `did:webvh` entry another user owns.
    /// A whole lookup would refuse the cache directories first, so this
    /// asks for the advice alone, acting as another user
    /// ([`crate::io::AsUser`]); as the owner, the advice is to restore it.
    #[cfg(unix)]
    #[test]
    fn a_webvh_entry_another_user_owns_says_to_forget_it_not_restore_it() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("entry.json");
        write(&path, "{}").unwrap();
        let meta = fs::symlink_metadata(&path).unwrap();
        let did = "did:webvh:QmScid:example.com";
        let own = refused_entry_advice(did, &path, &meta);
        assert!(own.contains("restore the entry as one file you own") && own.contains("which keeps that log"), "{own}");
        let _other = crate::io::AsUser::other();
        assert_says_forget_and_not_restore(did, &refused_entry_advice(did, &path, &meta));
    }

    /// #468, S-4: a refused `did:webvh` entry fails the lookup when it is a
    /// regular file, and also when `lstat` fails other than for a missing
    /// file: its kind is unknown, and a refusal must not become a miss.
    #[test]
    fn a_refused_entry_lstat_cannot_read_fails_closed() {
        assert!(refused_in_place(Err(std::io::ErrorKind::PermissionDenied.into())), "an lstat error fails closed");
        assert!(!refused_in_place(Err(std::io::ErrorKind::NotFound.into())), "a missing entry is a miss");
        let tmp = tempdir().unwrap();
        let file = tmp.path().join("entry.json");
        write(&file, "{}").unwrap();
        assert!(refused_in_place(fs::symlink_metadata(&file)), "a regular file fails the lookup");
        assert!(!refused_in_place(fs::symlink_metadata(tmp.path())), "a directory is skipped");
    }

    /// #468, S-5: a lookup that fails on a refused `did:webvh` entry is not
    /// tried again by [`Resolver::with_resolved`] for the next credential:
    /// the entry is read once per run, and the first outcome stands, here
    /// even after the second link is gone (the refetch would read the entry
    /// again, and resolve).
    #[cfg(unix)]
    #[test]
    fn a_refused_webvh_entry_is_looked_up_once_per_run() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        let path = Resolver::new(&home, true).unwrap().cache_path(&h.did);
        let second = tmp.path().join("second-link.json");
        fs::hard_link(&path, &second).unwrap();
        let mut online = Resolver::new(&home, false).unwrap();
        online.origin_override = Some(serve(h.v2.clone()));
        let first = format!("{:#}", online.with_resolved(&h.did, |_| Ok(())).unwrap_err());
        assert!(first.contains("its cached log was refused"), "{first}");
        fs::remove_file(&second).unwrap();
        let Err(again) = online.with_resolved(&h.did, |_| Ok(())) else { panic!("the entry was read again") };
        assert_eq!(format!("{again:#}"), first, "the first outcome stands");
        assert!(!online.fetched.borrow().contains(&h.did), "nothing is fetched");
    }

    /// #469, S-3: an error that repeats a served `did.json` (its `id`, or
    /// a duplicate key, each 4096 characters here) repeats a bounded part
    /// of it, and so does the copy kept for the run's later lookups.
    #[test]
    fn a_did_json_error_repeats_a_bounded_part_of_it() {
        let did = "did:web:example.com";
        let long = "x".repeat(4096);
        let bodies = [
            (serde_json::json!({ "id": format!("did:web:{long}") }).to_string(), "did.json is for `did:web:xxx"),
            (format!(r#"{{"id": "{did}", "{long}": 1, "{long}": 2}}"#), "did.json is not JSON: duplicate key `xxx"),
        ];
        for (body, said) in bodies {
            let tmp = tempdir().unwrap();
            let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
            let mut resolver = Resolver::new(&home, false).unwrap();
            resolver.origin_override = Some(serve(body));
            let err = format!("{:#}", resolver.resolve(did).unwrap_err());
            assert!(err.contains(said) && err.contains("x…"), "{err}");
            assert!(err.len() < 400, "{} bytes: {err}", err.len());
            assert_eq!(format!("{:#}", resolver.resolve(did).unwrap_err()), err, "the kept copy is the same");
        }
    }

    /// #469, S-2: the documents a run resolves are counted against its
    /// budget (here a document and a half). Since #481 a lookup that would
    /// pass it no longer fails: it drops the document kept longest, which
    /// is looked up again when next used, so the run keeps one document.
    #[test]
    fn a_run_resolves_documents_up_to_its_budget() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let (first, second) = ("did:web:example.com", "did:web:example.org");
        let resolver = resolver_with(&home, &issuer_document(first, 0));
        let body = issuer_document(second, 0).to_string();
        resolver.store(&Cached { did: second.to_owned(), fetched: Timestamp::now(), body, witness: None });
        let size = weight(&Resolved::Document(Box::new(DidDocument::from_json(&issuer_document(first, 0)).unwrap())));
        let budget = size + size / 2;
        TEST_MEMO_BUDGET.with(|b| b.set(Some(budget)));

        let kept = resolver.resolve(first).unwrap();
        let next = resolver.resolve(second).unwrap();
        assert!(Rc::ptr_eq(&next, &resolver.resolve(second).unwrap()), "the second document is shared");
        assert_eq!(resolver.memo_bytes.get(), size, "the first document was dropped for it");
        assert!(!Rc::ptr_eq(&kept, &resolver.resolve(first).unwrap()), "the first document is looked up again");
        assert_eq!(resolver.memo_bytes.get(), size, "and drops the second");
        TEST_MEMO_BUDGET.with(|b| b.set(None));
    }

    /// #469, S-2: a `did:webvh` log padded through its parameters (here
    /// 1000 `watchers` in v2, about 50 KB, with documents of about 1 KB) is
    /// counted against the budget, and so passes one of 16 KiB; a version
    /// that keeps the list (v3) does not count it again, as it is kept once.
    /// Since #481 such a log still resolves, and is the one document kept.
    #[test]
    fn a_webvh_log_padded_through_its_parameters_counts_against_the_budget() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let keypair = Keypair::from_seed(&[31; 32]);
        let created = Timestamp::now().checked_sub(SignedDuration::from_hours(3)).unwrap();
        let at = |hours: i64| created.checked_add(SignedDuration::from_hours(hours)).unwrap();
        let (did, v1) = webvh::create_identity("example.com", &keypair, &[], false, created).unwrap();
        let state = webvh::verify_log(&did, &v1, None, None).unwrap().latest().state.clone();
        let watchers: Vec<String> = (0..1000).map(|n| format!("https://watcher-{n:04}.example.com/")).collect();
        let mut padded = serde_json::Map::new();
        padded.insert("watchers".into(), serde_json::json!(watchers));
        let v2 = webvh::append(&did, &v1, state.clone(), padded, at(1), &keypair).unwrap();
        let v3 = webvh::append(&did, &v2, state, serde_json::Map::new(), at(2), &keypair).unwrap();
        let list = serde_json::to_string(&watchers).unwrap().len();
        let weigh = |log: &str| weight(&Resolved::Log(webvh::verify_log(&did, log, None, None).unwrap()));
        assert!(weigh(&v2) > list, "the watchers are counted: {} bytes", weigh(&v2));
        assert!(weigh(&v3) - weigh(&v2) < list, "a version that keeps them does not count them again");

        let resolver = Resolver::new(&home, true).unwrap();
        resolver.store(&Cached { did: did.clone(), fetched: Timestamp::now(), body: v3.clone(), witness: None });
        TEST_MEMO_BUDGET.with(|b| b.set(Some(16 * 1024)));
        let outcome = resolver.resolve(&did).map(|_| ()).map_err(|e| format!("{e:#}"));
        TEST_MEMO_BUDGET.with(|b| b.set(None));
        outcome.unwrap();
        assert_eq!(resolver.memo_bytes.get(), weigh(&v3), "the log is counted, and kept alone");
    }

    /// #481: past its budget a run drops the documents it kept longest,
    /// with their indexes, instead of failing a lookup: every issuer still
    /// verifies, what the run keeps stays within the budget, and a dropped
    /// issuer is looked up again (here, offline, from the cache).
    #[test]
    fn past_its_budget_a_run_drops_the_oldest_documents_and_still_verifies_every_issuer() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let dids = ["did:web:a.example", "did:web:b.example", "did:web:c.example"];
        let resolver = Resolver::new(&home, true).unwrap();
        for did in dids {
            let body = issuer_document(did, 0).to_string();
            resolver.store(&Cached { did: did.to_owned(), fetched: Timestamp::now(), body, witness: None });
        }
        let size = weight(&Resolved::Document(Box::new(DidDocument::from_json(&issuer_document(dids[0], 0)).unwrap())));
        TEST_MEMO_BUDGET.with(|b| b.set(Some(2 * size + size / 2)));
        let verifies = |did: &str, n: usize| resolver.verify(&signed_by(did, n).0).valid;
        assert!(verifies(dids[0], 0) && verifies(dids[0], 1), "a is verified and indexed");
        let first = resolver.resolve(dids[0]).unwrap();
        assert!(verifies(dids[1], 0) && verifies(dids[2], 0), "b and c verify past the budget");
        let kept = resolver.memo_bytes.get();
        let indexed = resolver.indexes.seen.borrow().len();
        let held = Rc::strong_count(&first);
        TEST_MEMO_BUDGET.with(|b| b.set(None));
        assert_eq!(kept, 2 * size, "a was dropped for c");
        assert!(!resolver.resolved.borrow().contains_key(dids[0]), "the memo dropped a");
        assert_eq!(indexed, 2, "and so did the indexes: only b and c are held");
        assert_eq!(held, 1, "nothing but this test holds a's document");
        assert!(verifies(dids[0], 2), "a verifies again");
        assert!(!Rc::ptr_eq(&first, &resolver.resolve(dids[0]).unwrap()), "looked up again");
    }

    /// #481: a document that alone passes the budget is kept alone. It
    /// drops every other document when it is kept, and is dropped in turn
    /// by the next lookup, oversize or not, so oversize documents never
    /// pile up: the memo holds at most the budget, or that one document.
    #[test]
    fn oversize_documents_are_each_kept_alone_and_never_pile_up() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let resolver = Resolver::new(&home, true).unwrap();
        let documents = [
            issuer_document("did:web:small-1.example", 0),
            issuer_document("did:web:large-1.example", 200),
            issuer_document("did:web:large-2.example", 300),
            issuer_document("did:web:small-2.example", 0),
        ];
        let mut sizes = Vec::new();
        for document in &documents {
            let did = document["id"].as_str().unwrap().to_owned();
            resolver.store(&Cached { did, fetched: Timestamp::now(), body: document.to_string(), witness: None });
            sizes.push(weight(&Resolved::Document(Box::new(DidDocument::from_json(document).unwrap()))));
        }
        let budget = 4 * sizes[0];
        assert!(sizes[1] > budget && sizes[2] > budget && sizes[2] != sizes[1], "two oversize documents: {sizes:?}");
        TEST_MEMO_BUDGET.with(|b| b.set(Some(budget)));
        let mut kept = Vec::new();
        for document in &documents {
            resolver.resolve(document["id"].as_str().unwrap()).unwrap();
            let held: Vec<String> = resolver.resolved.borrow().keys().cloned().collect();
            kept.push((resolver.memo_bytes.get(), held));
        }
        TEST_MEMO_BUDGET.with(|b| b.set(None));
        for (n, (bytes, held)) in kept.iter().enumerate() {
            assert_eq!(*bytes, sizes[n], "lookup {n} keeps its own document alone");
            assert_eq!(held, &[documents[n]["id"].as_str().unwrap()], "lookup {n} dropped every other");
        }
    }

    /// #481: a refetch ([`Resolver::with_resolved`], after a signature fails
    /// against the cached document) stops counting the document it replaces
    /// and drops its index, and the budget then drops what was kept longest
    /// (here `x`), not the refetched DID, which was kept again just now.
    #[test]
    fn a_refetch_releases_the_document_it_replaces() {
        let tmp = tempdir().unwrap();
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        let dids = ["did:web:d.example", "did:web:x.example", "did:web:y.example"];
        let mut stale = issuer_document(dids[0], 3);
        stale["verificationMethod"][3]["publicKeyMultibase"] =
            Keypair::from_seed(&[9; 32]).public().to_multibase().into();
        let mut resolver = Resolver::new(&home, false).unwrap();
        resolver.origin_override = Some(serve(issuer_document(dids[0], 0).to_string()));
        resolver.store(&Cached {
            did: dids[0].to_owned(),
            fetched: Timestamp::now(),
            body: stale.to_string(),
            witness: None,
        });
        for did in &dids[1..] {
            let body = issuer_document(did, 0).to_string();
            resolver.store(&Cached { did: (*did).to_owned(), fetched: Timestamp::now(), body, witness: None });
        }
        let size = weight(&Resolved::Document(Box::new(DidDocument::from_json(&issuer_document(dids[0], 0)).unwrap())));
        let old = weight(&Resolved::Document(Box::new(DidDocument::from_json(&stale).unwrap())));
        assert!(old > size, "the cached document weighs more: {old} > {size}");
        TEST_MEMO_BUDGET.with(|b| b.set(Some(2 * old + size)));
        let cached = resolver.resolve(dids[0]).unwrap();
        resolver.resolve(dids[1]).unwrap();
        let verified = resolver.verify(&signed_by(dids[0], 0).0).valid;
        let refetched = resolver.resolve(dids[0]).unwrap();
        let (bytes, indexed) = (resolver.memo_bytes.get(), resolver.indexes.seen.borrow().len());
        TEST_MEMO_BUDGET.with(|b| b.set(Some(2 * size + size / 2)));
        resolver.resolve(dids[2]).unwrap();
        TEST_MEMO_BUDGET.with(|b| b.set(None));
        assert!(verified, "the signature verifies against the refetched document");
        assert!(!Rc::ptr_eq(&cached, &refetched), "d was refetched");
        assert_eq!(bytes, size + size, "only d's new document and x are counted");
        assert_eq!(indexed, 1, "only d's new document is indexed");
        assert_eq!(Rc::strong_count(&cached), 1, "nothing but this test holds d's old document");
        assert!(!resolver.resolved.borrow().contains_key(dids[1]), "y dropped x, kept longest");
        assert!(Rc::ptr_eq(&refetched, &resolver.resolve(dids[0]).unwrap()), "and kept d's new document");
        assert_eq!(resolver.memo_bytes.get(), 2 * size, "d and y are counted");
    }

    /// #468, S-4: when `cache/did` itself cannot be read, a `did:webvh`
    /// lookup's read and `lstat` of its entry both fail: the lookup fails
    /// closed rather than read the entry as a miss, and names the directory
    /// as the cause, not the entry. Not meaningful as root, which reads the
    /// directory anyway.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_did_cache_fails_a_webvh_lookup_and_names_the_directory() {
        use std::os::unix::fs::PermissionsExt;
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        let resolver = Resolver::new(&home, true).unwrap();
        let (dir, entry) = (resolver.cache_dir.clone(), resolver.cache_path(&h.did));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o600)).unwrap();
        if fs::read(&entry).is_ok() {
            // Running as root: the mode does not stop it.
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
            return;
        }
        let outcome = Resolver::new(&home, true).unwrap().resolve(&h.did).map(|_| ()).map_err(|e| format!("{e:#}"));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let err = outcome.unwrap_err();
        assert!(err.contains("its cached log was refused"), "{err}");
        assert!(err.contains(&format!("the cause is the cache directory {}", dir.display())), "{err}");
        assert!(!err.contains("restore the entry"), "the entry is not the cause: {err}");
    }

    /// #468, S-1 (round 2): the error for a refused `did:webvh` entry names
    /// no `--log` step after `trust did forget`: the host's log replaces a
    /// given one (`a_domain_log_replaces_a_forked_given_log`), so it would
    /// guard nothing. It says the next lookup trusts what the host serves.
    #[cfg(unix)]
    #[test]
    fn a_refused_webvh_entry_names_no_log_step_after_forget() {
        let (tmp, h) = (tempdir().unwrap(), history());
        let home = Home::new(Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(h.served(&home, &h.v2), h.id(&h.v2));
        let path = Resolver::new(&home, true).unwrap().cache_path(&h.did);
        fs::hard_link(&path, tmp.path().join("second-link.json")).unwrap();
        let err = format!("{:#}", Resolver::new(&home, true).unwrap().resolve(&h.did).unwrap_err());
        assert!(err.contains(&format!("trust did forget {}", h.did)), "{err}");
        assert!(!err.contains("--log"), "{err}");
        assert!(err.contains("the next lookup trusts whatever log its host serves"), "{err}");
    }
}
