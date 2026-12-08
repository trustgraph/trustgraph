//! The JSON-shaped API that every wrapper exposes.
//!
//! The CLI, the WebAssembly package and the native Node module all call
//! these functions, so they behave identically everywhere. Inputs and
//! outputs are plain serde values (JSON objects in JavaScript); field names
//! are camelCase.
//!
//! Like the rest of the core, nothing here does I/O: no files, network,
//! clock or randomness. Callers pass in seeds and timestamps, and keep
//! records wherever they like. Every function is deterministic (except
//! `generate_keypair`, from the opt-in `random` feature), which is
//! what lets the WebAssembly build run inside reactive database queries
//! (such as Convex queries and mutations).

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::did::webvh::{self, VersionQuery};
use crate::did::{self as dids, DidDocument};
use crate::export::ijv::CsvOptions;
use crate::export::labels::AtprotoLabel;
use crate::feed::{self, Feed};
use crate::render::{self, GraphFormat, RenderOptions};
use crate::reputon::Response;
use crate::{
    ContentId, Did, Error, Keypair, LensEntry, LensOptions, Result, Supersession, TrustAtom, TrustGraph, credential,
    export, jose,
};

/// The deepest nesting of arrays and objects the JavaScript bindings accept
/// in one argument. Both bindings check it before converting a JS value, so
/// deep or cyclic input throws an error instead of overflowing the stack.
pub const MAX_INPUT_DEPTH: usize = 128;

/// The error both JavaScript bindings throw for input nested deeper than
/// [`MAX_INPUT_DEPTH`], prefixed with the argument's name.
pub const INPUT_TOO_DEEP: &str = "input nested too deeply";

/// The error both JavaScript bindings throw for an argument that contains
/// itself, prefixed with the argument's name.
pub const CYCLIC_INPUT: &str = "cyclic input";

/// The longest array the JavaScript bindings accept in one argument. Both
/// bindings check an array's `length` before they read its elements, so a
/// proxy that reports a huge length (up to 2^32-1) throws an error at once
/// instead of being read element by element.
pub const MAX_INPUT_LENGTH: u32 = 10_000_000;

/// The error both JavaScript bindings throw for an array longer than
/// [`MAX_INPUT_LENGTH`], prefixed with the argument's name.
pub const INPUT_TOO_LONG: &str = "input array longer than 10000000 items";

/// The longest string, in UTF-8 bytes, the JavaScript bindings accept: a
/// string argument, or a string anywhere in a JSON argument (an atom's
/// `content`, say). Both bindings check each string as they read it. The
/// string has already been copied out of JavaScript by then (in the
/// WebAssembly build, into its memory), so the cap bounds the work done on
/// it, not that copy.
pub const MAX_STRING_BYTES: usize = 16_777_216;

/// The error both JavaScript bindings throw for a string longer than
/// [`MAX_STRING_BYTES`]: prefixed with the argument's name, and followed by
/// ` at <JSON Pointer>` for a string inside a JSON argument.
pub const STRING_TOO_LONG: &str = "string longer than 16777216 bytes";

/// The `code` both JavaScript bindings give an argument they cannot read as
/// JSON (not JSON, nested too deeply, cyclic, unreadable): the code of
/// [`Error::InvalidInput`]. Every error from the core carries
/// [`Error::code`].
pub const INVALID_INPUT_CODE: &str = "InvalidInput";

/// The `code` both JavaScript bindings give an argument over
/// [`MAX_INPUT_LENGTH`] or [`MAX_STRING_BYTES`]: the code of
/// [`Error::InputTooLarge`].
pub const INPUT_TOO_LARGE_CODE: &str = "InputTooLarge";

/// The core's version.
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// An identity, as returned by [`keypair_from_seed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyInfo {
    /// The `did:key` DID.
    pub did: String,
    /// The public key (`z6Mk…`).
    pub public_key_multibase: String,
    /// The secret key (`z3u2…`). Keep it safe.
    pub secret_key_multibase: String,
}

/// Derives an identity from a 32-byte seed. Callers supply the randomness
/// (e.g. `crypto.getRandomValues(new Uint8Array(32))`).
///
/// # Errors
///
/// Returns [`Error::InvalidInput`] if the seed is not 32 bytes.
pub fn keypair_from_seed(seed: &[u8]) -> Result<KeyInfo> {
    let seed: &[u8; 32] =
        seed.try_into().map_err(|_| Error::InvalidInput(format!("seed must be 32 bytes, got {}", seed.len())))?;
    let keypair = Keypair::from_seed(seed);
    Ok(KeyInfo {
        did: keypair.did().to_string(),
        public_key_multibase: keypair.public().to_multibase(),
        secret_key_multibase: keypair.to_secret_multibase(),
    })
}

/// Generates a new identity from a secure random seed. Not deterministic:
/// don't call it inside a reactive query.
///
/// # Errors
///
/// Returns [`Error::Random`] if no secure random source is available.
#[cfg(feature = "random")]
pub fn generate_keypair() -> Result<KeyInfo> {
    keypair_from_seed(&crate::random::bytes::<32>()?)
}

/// Parses an atom, or extracts it from a credential (without checking the
/// proof), and validates it.
///
/// # Errors
///
/// Fails if the input is neither a valid atom nor a Trust Atom credential.
pub fn parse_atom(input: Json) -> Result<TrustAtom> {
    let atom = if input.get("@context").is_some() {
        credential::from_credential(&input)?
    } else {
        serde_json::from_value(input)?
    };
    atom.validate()?;
    Ok(atom)
}

/// The atom ID (`bafkrei…`) of an atom, or of the atom in a credential.
///
/// # Errors
///
/// See [`parse_atom`].
pub fn atom_id(input: Json) -> Result<String> {
    Ok(parse_atom(input)?.id()?.to_string())
}

/// The credential ID (`bafkrei…`) of a credential: the CID of its canonical
/// JSON, proof included. `replaces` links point to credential IDs.
///
/// # Errors
///
/// Returns [`Error::InvalidInput`] if `credential` is not a JSON object.
pub fn credential_id(credential: &Json) -> Result<String> {
    if !credential.is_object() {
        return Err(Error::InvalidInput("a credential must be a JSON object".into()));
    }
    Ok(credential::credential_id(credential)?.to_string())
}

/// Converts an ID in any accepted form (`bafkrei…`, legacy `Qm…`, or
/// `ipfs://…`) to the canonical `bafkrei…` form.
///
/// # Errors
///
/// Returns [`Error::InvalidId`] if `id` is not a content ID.
pub fn normalize_id(id: &str) -> Result<String> {
    Ok(ContentId::from_iri(id)?.to_string())
}

/// The canonical JSON (RFC 8785) of an atom: exactly the bytes that are hashed.
///
/// # Errors
///
/// See [`parse_atom`].
pub fn canonical_atom(input: Json) -> Result<String> {
    parse_atom(input)?.canonical_json()
}

/// Converts an atom into an unsigned Verifiable Credential.
///
/// # Errors
///
/// See [`parse_atom`].
pub fn to_credential(input: Json) -> Result<Json> {
    credential::to_credential(&parse_atom(input)?)
}

/// Signs an atom with a secret key, at time `created` (RFC 3339).
///
/// # Errors
///
/// Fails if the atom, key or time is invalid, or the atom's source is not the
/// key's DID.
pub fn sign_atom(atom: Json, secret_key_multibase: &str, created: &str) -> Result<Json> {
    if atom.get("proof").is_some() {
        return Err(Error::InvalidInput("already signed".into()));
    }
    let atom = parse_atom(atom)?;
    let keypair = Keypair::from_secret_multibase(secret_key_multibase)?;
    let created = parse_time(created)?;
    credential::sign_atom(&atom, &keypair, created)
}

/// The result of [`verify`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Verification {
    /// Whether the credential verified.
    pub valid: bool,
    /// The atom ID, if valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The credential ID, if valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_id: Option<String>,
    /// The issuer's DID, if valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    /// The atom, if valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atom: Option<TrustAtom>,
    /// Why verification failed, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Verifies a signed Trust Atom credential. Never fails: an invalid
/// credential is reported in the result.
#[must_use]
pub fn verify(credential: &Json) -> Verification {
    Verification::from_result(
        credential::verify_atom(credential)
            .and_then(|atom| Ok((atom.id()?, credential::credential_id(credential)?, atom))),
    )
}

/// Builds a feed (`{index, atoms}`: the contents of `index.json` and
/// `atoms.ndjson`) from signed credentials, all issued by the key, stamped
/// `updated` (RFC 3339). See [`feed::build`].
///
/// # Errors
///
/// Fails if the key or time is invalid, or a credential does not verify or
/// was issued by someone else.
pub fn build_feed(credentials: &[Json], secret_key_multibase: &str, updated: &str) -> Result<Feed> {
    let keypair = Keypair::from_secret_multibase(secret_key_multibase)?;
    feed::build(credentials, &keypair, parse_time(updated)?)
}

/// The result of [`verify_feed`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedVerification {
    /// Whether the whole feed verified: index, digest and every atom.
    pub valid: bool,
    /// The owner's DID, if valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// When the feed was published (RFC 3339), if valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// The atoms' content IDs, in file order, if valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<String>>,
    /// The atoms, in file order, if valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atoms: Option<Vec<TrustAtom>>,
    /// Why verification failed, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Verifies a feed owned by a `did:key`: `index` is the parsed
/// `index.json`, `atoms` the exact text of `atoms.ndjson`. Never fails: an
/// invalid feed is reported in the result, and is all-or-nothing (one bad
/// atom invalidates the feed). For other owners, use [`verify_feed_with`].
#[must_use]
pub fn verify_feed(index: &Json, atoms: &str) -> FeedVerification {
    FeedVerification::from_result(feed::verify(index, atoms))
}

/// Verifies a feed against its owner's DID, resolved by the caller, as
/// [`verify_with`] does for one credential: `resolved` is the owner's DID
/// document (`did:web`, or [`resolve_did_key`]), or `{didLog, didWitness?}`
/// for a `did:webvh` owner. Each signature (the index's and every atom's) is
/// checked against the owner's keys as they were when it was made, so a
/// feed stays valid across key rotations. Never fails.
#[must_use]
pub fn verify_feed_with(index: &Json, atoms: &str, resolved: &Json) -> FeedVerification {
    let result = feed::owner(index)
        .and_then(|owner| resolved_did(resolved, &owner))
        .and_then(|owner| feed::verify_with(index, atoms, &owner));
    FeedVerification::from_result(result)
}

impl FeedVerification {
    fn from_result(result: Result<feed::VerifiedFeed>) -> Self {
        match result {
            Ok(verified) => Self {
                valid: true,
                owner: Some(verified.owner),
                updated: Some(verified.index.updated.to_string()),
                ids: Some(verified.records.iter().map(|r| r.id.to_string()).collect()),
                atoms: Some(verified.records.into_iter().map(|r| r.atom).collect()),
                error: None,
            },
            Err(err) => {
                Self { valid: false, owner: None, updated: None, ids: None, atoms: None, error: Some(err.to_string()) }
            }
        }
    }
}

fn parse_time(at: &str) -> Result<jiff::Timestamp> {
    at.parse().map_err(|_| Error::InvalidInput(format!("`{at}` is not an RFC 3339 time")))
}

/// Options for [`lens`] and [`rollup`]. Missing fields take their defaults;
/// an unknown field (a misspelt option) is an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct LensRequest {
    /// Maximum hops, `1..=10` (default 3).
    pub depth: usize,
    /// Weight of each hop after the first, `0..=1` (default 0.5).
    pub decay: f64,
    /// Only follow and score trust about this topic.
    pub topic: Option<String>,
    /// Ignore unsigned atoms.
    pub signed_only: bool,
    /// Return at most this many entries (after the value filters).
    pub limit: Option<usize>,
    /// Only return entries scoring at least this much, `-1..=1`.
    pub min_value: Option<f64>,
    /// Only return entries scoring at most this much, `-1..=1`.
    pub max_value: Option<f64>,
    /// Explain each entry: fill in `via`, the ratings and paths behind it.
    pub explain: bool,
}

impl Default for LensRequest {
    fn default() -> Self {
        let defaults = LensOptions::default();
        Self {
            depth: defaults.depth,
            decay: defaults.decay,
            topic: None,
            signed_only: false,
            limit: None,
            min_value: None,
            max_value: None,
            explain: false,
        }
    }
}

impl LensRequest {
    /// Validates the request and converts it to [`LensOptions`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `depth`, `decay`, `minValue` or
    /// `maxValue` is out of range, or `minValue` is above `maxValue`.
    pub fn options(&self) -> Result<LensOptions> {
        if !(1..=10).contains(&self.depth) {
            return Err(Error::InvalidInput(format!("depth must be 1..=10, got {}", self.depth)));
        }
        if !(0.0..=1.0).contains(&self.decay) {
            return Err(Error::InvalidInput(format!("decay must be 0..=1, got {}", self.decay)));
        }
        for (name, bound) in [("minValue", self.min_value), ("maxValue", self.max_value)] {
            if bound.is_some_and(|v| !(-1.0..=1.0).contains(&v)) {
                return Err(Error::InvalidInput(format!("{name} must be -1..=1, got {}", bound.unwrap_or_default())));
            }
        }
        if let (Some(min), Some(max)) = (self.min_value, self.max_value) {
            if min > max {
                return Err(Error::InvalidInput(format!("minValue ({min}) is above maxValue ({max})")));
            }
        }
        Ok(LensOptions {
            depth: self.depth,
            decay: self.decay,
            topic: self.topic.clone(),
            min_value: self.min_value,
            max_value: self.max_value,
            explain: self.explain,
        })
    }
}

/// Builds a graph from `items` (atoms and/or signed credentials).
/// Credentials are verified; with `signed_only`, plain atoms are skipped.
/// Credentials that their issuer has replaced (see [`Supersession`]) are
/// left out, with every copy that carries the same signature
/// ([`record::signature`](crate::record::signature)).
///
/// For speed in hot paths (such as reactive queries), verify credentials
/// once when they are written, store the atoms, and pass plain atoms here.
fn graph(items: Vec<Json>, signed_only: bool) -> Result<TrustGraph> {
    // Each atom, with the credential it came from if it was signed.
    let mut atoms = Vec::with_capacity(items.len());
    for (n, item) in items.into_iter().enumerate() {
        let item_error = |e: Error| Error::InvalidInput(format!("item {}: {e}", n + 1));
        // Unlike `Record::from_json`, skip computing IDs: scoring does not need them.
        if item.get("proof").is_some() {
            atoms.push((credential::verify_atom(&item).map_err(item_error)?, Some(item)));
        } else if item.get("@context").is_some() {
            return Err(item_error(Error::InvalidCredential("credential is not signed".into())));
        } else if !signed_only {
            let atom: TrustAtom = serde_json::from_value(item).map_err(|e| item_error(e.into()))?;
            atom.validate().map_err(item_error)?;
            atoms.push((atom, None));
        }
    }
    let supersession = Supersession::new(atoms.iter().filter(|(_, signed)| signed.is_some()).map(|(atom, _)| atom));
    // Each credential is its own item: the atom stays while any is live. A
    // copy of a replaced credential (its signature, another proof set) is
    // withdrawn with it (#341), so all are judged together.
    let signed: Vec<(&TrustAtom, &Json)> =
        atoms.iter().filter_map(|(atom, signed)| signed.as_ref().map(|s| (atom, s))).collect();
    let mut live = supersession.live(&signed)?.into_iter();
    let mut graph = TrustGraph::new();
    for (atom, signed) in &atoms {
        if signed.is_some() && !live.next().unwrap_or(true) {
            continue;
        }
        graph.insert(atom);
    }
    Ok(graph)
}

/// The Agent Lens: everything `root` can see in `items`, best first.
///
/// # Errors
///
/// Fails if the request is out of range or an item is invalid.
pub fn lens(items: Vec<Json>, root: &str, request: &LensRequest) -> Result<Vec<LensEntry>> {
    let options = request.options()?;
    let mut entries = graph(items, request.signed_only)?.lens(root, &options);
    if let Some(limit) = request.limit {
        entries.truncate(limit);
    }
    Ok(entries)
}

/// Rollup atoms (unsigned) for `root`'s lens, timestamped `at` (RFC 3339).
/// Sign them with [`sign_atom`] to publish them.
///
/// # Errors
///
/// Fails like [`lens`], or if `at` is not an RFC 3339 time.
pub fn rollup(items: Vec<Json>, root: &str, request: &LensRequest, at: &str) -> Result<Vec<TrustAtom>> {
    let at = parse_time(at)?;
    let entries = lens(items, root, request)?;
    TrustGraph::rollup(root, &entries, &request.options()?, at)
}

/// Where a `did:web` DID document (`did.json`) or `did:webvh` log
/// (`did.jsonl`) is published. Fetch it, then pass it to
/// [`resolve_did_webvh`] or [`verify_with`].
///
/// # Errors
///
/// Fails if `did` is not a valid `did:web` or `did:webvh`.
pub fn did_document_url(did: &str) -> Result<String> {
    dids::web::document_url(did)
}

/// The DID document of a `did:key` (no network needed).
///
/// # Errors
///
/// Fails if `did` is not an Ed25519 `did:key`.
pub fn resolve_did_key(did: &str) -> Result<Json> {
    Ok(DidDocument::for_did_key(&did.parse::<Did>()?).to_json())
}

/// Options for [`resolve_did_webvh`]. All optional; an unknown field is an
/// error.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct WebvhOptions {
    /// The contents of `did-witness.json`, for DIDs that use witnesses.
    pub did_witness: Option<String>,
    /// Resolve the version with this `versionId`.
    pub version_id: Option<String>,
    /// Resolve the version with this number.
    pub version_number: Option<u64>,
    /// Resolve the version in force at this time (RFC 3339).
    pub version_time: Option<String>,
    /// The current time (RFC 3339), to reject entries dated in the future.
    pub now: Option<String>,
}

fn timestamp(s: &str) -> Result<jiff::Timestamp> {
    s.parse().map_err(|_| Error::InvalidInput(format!("`{s}` is not an RFC 3339 time")))
}

/// Verifies a `did:webvh` log (the contents of `did.jsonl`) and resolves
/// the DID: `{didDocument, didDocumentMetadata}`.
///
/// # Errors
///
/// Fails if the log does not verify, or the requested version does not
/// exist.
pub fn resolve_did_webvh(did: &str, did_log: &str, options: &WebvhOptions) -> Result<webvh::Resolution> {
    let now = options.now.as_deref().map(timestamp).transpose()?;
    let log = webvh::verify_log(did, did_log, options.did_witness.as_deref(), now)?;
    let query = match (&options.version_id, options.version_number, &options.version_time) {
        (Some(id), _, _) => VersionQuery::Id(id.clone()),
        (None, Some(n), _) => VersionQuery::Number(n),
        (None, None, Some(t)) => VersionQuery::Time(timestamp(t)?),
        (None, None, None) => VersionQuery::Latest,
    };
    log.resolve(&query)
}

/// Verifies a signed Trust Atom credential against its issuer's DID,
/// resolved by the caller. `resolved` is either:
///
/// - the issuer's DID document (as fetched for `did:web`, or from
///   [`resolve_did_key`]), or
/// - `{didLog, didWitness?}`: the issuer's `did:webvh` log. The credential
///   is checked against the version in force when it was signed (its
///   proof's `created`, or its `validFrom` if later: see
///   [`signed_at`](dids::signed_at)), so it stays valid after the key is
///   rotated.
///
/// Never fails: an invalid credential is reported in the result.
#[must_use]
pub fn verify_with(credential: &Json, resolved: &Json) -> Verification {
    let result = credential::from_credential(credential)
        .and_then(|atom| resolved_document(resolved, &atom.source, dids::signed_at(credential)))
        .and_then(|doc| dids::verify_atom_with(credential, &doc))
        .and_then(|atom| Ok((atom.id()?, credential::credential_id(credential)?, atom)));
    Verification::from_result(result)
}

/// The issuer's document from `resolved` (a DID document, or
/// `{didLog, didWitness?}`), for a `did:webvh` the version in force at `at`.
fn resolved_document(resolved: &Json, issuer: &str, at: Option<jiff::Timestamp>) -> Result<DidDocument> {
    resolved_did(resolved, issuer)?.document_at(at).cloned()
}

/// `did`, as the caller resolved it: its DID document, or
/// `{didLog, didWitness?}` for a `did:webvh` (verified here).
fn resolved_did(resolved: &Json, did: &str) -> Result<dids::Resolved> {
    let Some(log) = resolved.get("didLog") else {
        return Ok(dids::Resolved::Document(Box::new(DidDocument::from_json(resolved)?)));
    };
    let log = log.as_str().ok_or_else(|| Error::InvalidInput("`didLog` must be a string".into()))?;
    let witness = match resolved.get("didWitness") {
        None | Some(Json::Null) => None,
        Some(w) => Some(w.as_str().ok_or_else(|| Error::InvalidInput("`didWitness` must be a string".into()))?),
    };
    Ok(dids::Resolved::Log(webvh::verify_log(did, log, witness, None)?))
}

impl Verification {
    /// The report for a verification that gave the atom ID, credential ID
    /// and atom, or failed.
    fn from_result(result: Result<(ContentId, ContentId, TrustAtom)>) -> Self {
        match result {
            Ok((id, credential_id, atom)) => Self {
                valid: true,
                id: Some(id.to_string()),
                credential_id: Some(credential_id.to_string()),
                issuer: Some(atom.source.clone()),
                atom: Some(atom),
                error: None,
            },
            Err(err) => Self {
                valid: false,
                id: None,
                credential_id: None,
                issuer: None,
                atom: None,
                error: Some(err.to_string()),
            },
        }
    }
}

/// Signs an atom as an `application/vc+jwt` compact JWS (VC-JOSE-COSE,
/// `alg: Ed25519`), the JOSE alternative to [`sign_atom`], as the key's
/// `did:key`. `created` (RFC 3339) stamps an atom that has no timestamp. A
/// credential is accepted as input; its proof, if any, is dropped and not
/// checked.
///
/// # Errors
///
/// Fails like [`sign_atom`].
pub fn sign_vc_jwt(atom: Json, secret_key_multibase: &str, created: &str) -> Result<String> {
    let atom = parse_atom(atom)?;
    let keypair = Keypair::from_secret_multibase(secret_key_multibase)?;
    jose::sign_atom(&atom, &keypair, timestamp(created)?)
}

/// Verifies an `application/vc+jwt` Trust Atom credential from a `did:key`
/// issuer as strictly as [`verify`] checks Data Integrity proofs, and
/// reports the same way. The credential ID is the CID of the JWT's bytes.
/// For other issuers, use [`verify_vc_jwt_with`]. Never fails.
#[must_use]
pub fn verify_vc_jwt(jwt: &str) -> Verification {
    Verification::from_result(jose::verify(jwt).and_then(|v| Ok((v.atom.id()?, jose::credential_id(jwt), v.atom))))
}

/// Verifies an `application/vc+jwt` against its issuer's DID, resolved by
/// the caller, exactly as [`verify_with`] does for Data Integrity
/// credentials: `resolved` is the issuer's DID document, or
/// `{didLog, didWitness?}` for a `did:webvh`, checked against the version
/// in force at the credential's `validFrom` (a JWT has no proof `created`).
/// Never fails.
#[must_use]
pub fn verify_vc_jwt_with(jwt: &str, resolved: &Json) -> Verification {
    let result = jose::issuer_to_resolve(jwt)
        .and_then(|issuer| resolved_document(resolved, &issuer, jose::signed_at(jwt)))
        .and_then(|doc| jose::verify_with(jwt, &doc))
        .and_then(|v| Ok((v.atom.id()?, jose::credential_id(jwt), v.atom)));
    Verification::from_result(result)
}

/// Current atoms in `items` (atoms and/or credentials, signed ones
/// verified) as unsigned CAIP-261 `PeerTrustCredential`s, one per source and
/// target. See [`export::caip261`].
///
/// # Errors
///
/// Fails if an item is invalid, or an atom has no value; errors name the
/// item (from 1).
pub fn to_peer_trust(items: Vec<Json>) -> Result<Vec<Json>> {
    export::caip261::to_credentials(&export::current(items)?.current)
}

/// The atoms in a CAIP-261 `PeerTrustCredential` (its proof is not
/// checked). See [`export::caip261`].
///
/// # Errors
///
/// Fails if the input is not a `PeerTrustCredential`, is a revocation, or
/// an entry does not make a valid atom.
pub fn from_peer_trust(credential: &Json) -> Result<Vec<TrustAtom>> {
    export::caip261::from_credential(credential)
}

/// Current atoms in `items` as an OpenRank / EigenTrust `i,j,v` local-trust
/// CSV. See [`export::ijv`].
///
/// # Errors
///
/// Fails if an item is invalid.
pub fn to_ijv_csv(items: Vec<Json>, options: &CsvOptions) -> Result<String> {
    export::ijv::to_csv(&export::current(items)?.current, options)
}

/// Current atoms in `items` as unsigned AT Protocol labels, with negations
/// for superseded ones. See [`export::labels`].
///
/// # Errors
///
/// Fails if an item is invalid, or a labelled atom has no timestamp, a
/// source that is not a DID, or content with no ASCII letters.
pub fn to_atproto_labels(items: Vec<Json>) -> Result<Vec<AtprotoLabel>> {
    export::labels::to_atproto(&export::current(items)?)
}

/// Current atoms in `items` as unsigned Nostr NIP-32 label events
/// (`kind: 1985`). See [`export::labels`].
///
/// # Errors
///
/// Fails if an item is invalid, or a labelled atom has no timestamp or
/// content with no ASCII letters.
pub fn to_nostr_labels(items: Vec<Json>) -> Result<Vec<Json>> {
    export::labels::to_nostr(&export::current(items)?.current)
}

/// Current atoms in `items` as one schema.org JSON-LD document of
/// `Review`s. See [`export::schema_org`].
///
/// # Errors
///
/// Fails if an item is invalid, or an atom has no value.
pub fn to_schema_org(items: Vec<Json>) -> Result<Json> {
    export::schema_org::to_json_ld(&export::current(items)?.current)
}

/// Converts atoms, credentials (proofs are not checked, and are dropped) or
/// rollups into one `application/reputon+json` response (RFC 7071) in the
/// `trustgraph` application. See [`crate::reputon`] for the mapping.
///
/// # Errors
///
/// Fails if an item is not a valid atom or has no value; the error names
/// the item (from 1).
pub fn to_reputons(items: Vec<Json>) -> Result<Response> {
    let atoms = items
        .into_iter()
        .enumerate()
        .map(|(n, item)| parse_atom(item).map_err(|e| Error::InvalidInput(format!("item {}: {e}", n + 1))))
        .collect::<Result<Vec<_>>>()?;
    Response::from_atoms(&atoms)
}

/// Converts an `application/reputon+json` response (RFC 7071) to validated
/// atoms. See [`crate::reputon`] for the mapping.
///
/// # Errors
///
/// Fails if the input is not a valid reputation response, or a reputon
/// doesn't make a valid atom.
pub fn from_reputons(response: Json) -> Result<Vec<TrustAtom>> {
    Response::from_json(response)?.to_atoms()
}

/// Draws `root`'s lens as a graph: `format` is `"dot"` (Graphviz) or
/// `"mermaid"`. Entries are always explained (see [`render`]); `labels`
/// maps identifiers to display names.
///
/// # Errors
///
/// Fails like [`lens`], or if `format` is unknown.
pub fn render_lens(
    items: Vec<Json>,
    root: &str,
    format: &str,
    request: &LensRequest,
    labels: std::collections::BTreeMap<String, String>,
) -> Result<String> {
    let format: GraphFormat = format.parse()?;
    let request = LensRequest { explain: true, ..request.clone() };
    let entries = lens(items, root, &request)?;
    let options = RenderOptions { topic: request.topic.clone(), labels };
    Ok(render::graph(format, root, &entries, &options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn alice() -> KeyInfo {
        keypair_from_seed(&[1; 32]).unwrap()
    }

    #[test]
    fn input_too_long_names_the_limit() {
        assert!(INPUT_TOO_LONG.ends_with(&format!(" {MAX_INPUT_LENGTH} items")));
    }

    #[test]
    fn string_too_long_names_the_limit() {
        assert!(STRING_TOO_LONG.ends_with(&format!(" {MAX_STRING_BYTES} bytes")));
    }

    #[test]
    fn binding_codes_are_the_core_codes() {
        assert_eq!(Error::InvalidInput(String::new()).code(), INVALID_INPUT_CODE);
        assert_eq!(Error::InputTooLarge(String::new()).code(), INPUT_TOO_LARGE_CODE);
    }

    #[test]
    fn error_codes_are_variant_names() {
        let json = serde_json::from_str::<Json>("{").unwrap_err();
        let codes = [
            (Error::InvalidValue { input: String::new(), reason: "" }, "InvalidValue"),
            (Error::InvalidAtom(String::new()), "InvalidAtom"),
            (Error::InvalidId(String::new()), "InvalidId"),
            (Error::InvalidKey(String::new()), "InvalidKey"),
            (Error::InvalidCredential(String::new()), "InvalidCredential"),
            (Error::InvalidDid(String::new()), "InvalidDid"),
            (Error::InvalidFeed(String::new()), "InvalidFeed"),
            (Error::Verification(String::new()), "Verification"),
            (Error::InvalidReputon(String::new()), "InvalidReputon"),
            (Error::InvalidInput(String::new()), "InvalidInput"),
            (Error::InputTooLarge(String::new()), "InputTooLarge"),
            (Error::Json(json), "Json"),
        ];
        for (error, code) in codes {
            assert_eq!(error.code(), code);
        }
    }

    #[cfg(feature = "random")]
    #[test]
    fn random_error_code_is_its_variant_name() {
        assert_eq!(Error::Random(String::new()).code(), "Random");
    }

    fn signed(target: &str, value: &str) -> Json {
        let atom = json!({ "source": alice().did, "target": target, "content": "sushi", "value": value });
        sign_atom(atom, &alice().secret_key_multibase, "2024-01-01T00:00:00Z").unwrap()
    }

    #[test]
    fn non_object_atoms_are_rejected_by_name() {
        let positional = json!(["did:key:z6MkA", "https://example.com"]);
        for input in [positional.clone(), json!([]), json!("did:key:z6MkA"), json!(0.5)] {
            let err = parse_atom(input.clone()).unwrap_err().to_string();
            assert!(err.contains("expected a JSON object"), "{input}: {err}");
        }
        let err = lens(vec![positional], "did:key:z6MkA", &LensRequest::default()).unwrap_err().to_string();
        assert!(err.starts_with("invalid input: item 1:") && err.contains("expected a JSON object"), "{err}");
    }

    #[test]
    fn keypair_from_seed_is_deterministic_and_checks_length() {
        assert_eq!(alice(), keypair_from_seed(&[1; 32]).unwrap());
        assert!(alice().did.starts_with("did:key:z6Mk"));
        assert_eq!(format!("did:key:{}", alice().public_key_multibase), alice().did);
        assert!(keypair_from_seed(&[1; 31]).is_err());
        let json = serde_json::to_value(alice()).unwrap();
        assert!(json.get("secretKeyMultibase").is_some(), "camelCase for JavaScript");
    }

    #[cfg(feature = "random")]
    #[test]
    fn generate_keypair_gives_fresh_identities() {
        let a = generate_keypair().unwrap();
        assert!(a.did.starts_with("did:key:z6Mk"));
        assert_ne!(a, generate_keypair().unwrap());
    }

    #[test]
    fn sign_then_verify() {
        let credential = signed("https://sushi.example", "0.9");
        let result = verify(&credential);
        assert!(result.valid);
        assert_eq!(result.issuer.as_deref(), Some(alice().did.as_str()));
        assert_eq!(result.id, Some(atom_id(credential.clone()).unwrap()));

        let mut forged = credential;
        forged["credentialSubject"]["value"] = json!("-1");
        let result = verify(&forged);
        assert!(!result.valid);
        assert!(result.error.unwrap().contains("signature"));
        assert_eq!(
            serde_json::to_value(verify(&json!({}))).unwrap().as_object().unwrap().keys().collect::<Vec<_>>(),
            ["valid", "error"]
        );
    }

    #[test]
    fn sign_rejects_bad_input() {
        let atom = json!({ "source": alice().did, "target": "urn:x" });
        let key = alice().secret_key_multibase;
        assert!(sign_atom(atom.clone(), &key, "yesterday").is_err());
        assert!(sign_atom(atom.clone(), "zNotAKey", "2024-01-01T00:00:00Z").is_err());
        let signed = sign_atom(atom, &key, "2024-01-01T00:00:00Z").unwrap();
        assert!(sign_atom(signed, &key, "2024-01-01T00:00:00Z").is_err());
        assert!(
            sign_atom(json!({ "source": "did:key:z6MkOther", "target": "urn:x" }), &key, "2024-01-01T00:00:00Z")
                .is_err()
        );
        assert!(sign_atom(json!({ "source": alice().did, "target": "x" }), &key, "2024-01-01T00:00:00Z").is_err());
    }

    #[test]
    fn ids_and_canonical_json_agree_across_forms() {
        let atom = json!({ "target": "urn:b", "source": "urn:a", "value": 1 });
        assert_eq!(canonical_atom(atom.clone()).unwrap(), r#"{"source":"urn:a","target":"urn:b","value":"1"}"#);
        let credential = to_credential(atom.clone()).unwrap();
        let id = atom_id(atom).unwrap();
        assert!(id.starts_with("bafkrei"), "{id}");
        assert_eq!(atom_id(credential.clone()).unwrap(), id);
        assert_ne!(credential_id(&credential).unwrap(), id, "the credential is a different document");
        assert!(credential_id(&json!("not an object")).is_err());
    }

    #[test]
    fn ids_normalize_from_every_form() {
        let id = ContentId::of_bytes(b"x");
        for form in [id.to_string(), id.to_legacy_string(), id.to_iri()] {
            assert_eq!(normalize_id(&form).unwrap(), id.to_string());
        }
        assert!(normalize_id("https://example.com").is_err());
    }

    #[test]
    fn verify_reports_both_ids() {
        let credential = signed("https://sushi.example", "0.9");
        let result = verify(&credential);
        assert_eq!(result.id, Some(atom_id(credential.clone()).unwrap()));
        assert_eq!(result.credential_id, Some(credential_id(&credential).unwrap()));
        let json = serde_json::to_value(&result).unwrap();
        assert!(json.get("credentialId").is_some(), "camelCase for JavaScript");
    }

    #[test]
    fn did_key_documents_resolve_offline() {
        let doc = resolve_did_key(&alice().did).unwrap();
        assert_eq!(doc, alice().did.parse::<Did>().unwrap().document(), "one did:key document");
        assert_eq!(doc["id"], alice().did);
        assert_eq!(doc["verificationMethod"][0]["type"], "Multikey");
        assert_eq!(doc["verificationMethod"][0]["publicKeyMultibase"], alice().public_key_multibase);
        assert_eq!(doc["assertionMethod"][0], format!("{}#{}", alice().did, alice().public_key_multibase));
        let with_fragment = format!("{}#{}", alice().did, alice().public_key_multibase);
        assert_eq!(resolve_did_key(&with_fragment).unwrap(), doc);
        assert!(resolve_did_key("did:web:example.com").is_err());
    }

    #[test]
    fn replaced_credentials_drop_out_of_the_lens() {
        let typo = signed("https://sushi.exmaple", "0.9");
        let mut fixed_atom = parse_atom(signed("https://sushi.example", "0.9")).unwrap();
        fixed_atom.replaces = Some(credential_id(&typo).unwrap().parse().unwrap());
        fixed_atom.timestamp = None;
        let fixed = sign_atom(
            serde_json::to_value(&fixed_atom).unwrap(),
            &alice().secret_key_multibase,
            "2024-02-01T00:00:00Z",
        )
        .unwrap();
        let targets = |items: Vec<Json>| -> Vec<String> {
            lens(items, &alice().did, &LensRequest::default()).unwrap().into_iter().map(|e| e.target).collect()
        };
        assert_eq!(targets(vec![typo.clone()]), ["https://sushi.exmaple"]);
        assert_eq!(targets(vec![typo.clone(), fixed.clone()]), ["https://sushi.example"]);
        assert_eq!(targets(vec![fixed, typo]), ["https://sushi.example"], "order does not matter");
    }

    /// #341: a copy of a replaced credential with a junk member added to its
    /// proof set still verifies, under another credential ID. It carries the
    /// same signature, so it is withdrawn with the credential it copies,
    /// whether or not the caller also sends that credential.
    #[test]
    fn a_proof_set_copy_of_a_replaced_credential_stays_withdrawn() {
        let typo = signed("https://sushi.exmaple", "0.9");
        let mut fixed_atom = parse_atom(signed("https://sushi.example", "0.9")).unwrap();
        fixed_atom.replaces = Some(credential_id(&typo).unwrap().parse().unwrap());
        fixed_atom.timestamp = None;
        let fixed = sign_atom(
            serde_json::to_value(&fixed_atom).unwrap(),
            &alice().secret_key_multibase,
            "2024-02-01T00:00:00Z",
        )
        .unwrap();
        let copy = |proof: Json| {
            let mut copy = typo.clone();
            copy["proof"] = proof;
            assert!(verify(&copy).valid, "the copy verifies");
            assert_ne!(credential_id(&copy).unwrap(), credential_id(&typo).unwrap(), "under another ID");
            copy
        };
        let junk = json!({ "type": "Junk" });
        let copies = [
            copy(json!([typo["proof"], junk])),
            copy(json!([junk, typo["proof"]])),
            copy(json!([typo["proof"]])),
            copy(json!([typo["proof"], { "type": "DataIntegrityProof", "cryptosuite": "other" }])),
        ];
        let targets = |items: Vec<Json>, signed_only: bool| -> Vec<String> {
            let request = LensRequest { signed_only, ..LensRequest::default() };
            lens(items, &alice().did, &request).unwrap().into_iter().map(|e| e.target).collect()
        };
        for copy in copies {
            for signed_only in [false, true] {
                for items in [
                    vec![typo.clone(), fixed.clone(), copy.clone()],
                    vec![copy.clone(), fixed.clone(), typo.clone()],
                    vec![copy.clone(), fixed.clone()],
                ] {
                    assert_eq!(targets(items, signed_only), ["https://sushi.example"], "{copy}");
                }
            }
        }
    }

    #[test]
    fn lens_over_mixed_items() {
        let bob = keypair_from_seed(&[2; 32]).unwrap();
        let bob_rates = sign_atom(
            json!({ "source": bob.did, "target": "https://sushi.example", "content": "sushi", "value": "0.8" }),
            &bob.secret_key_multibase,
            "2024-01-01T00:00:00Z",
        )
        .unwrap();
        let items = vec![
            signed(&bob.did, "1"),
            bob_rates,
            json!({ "source": bob.did, "target": "https://unsigned.example", "content": "sushi", "value": "1" }),
        ];
        let all = lens(items.clone(), &alice().did, &LensRequest::default()).unwrap();
        assert_eq!(all.len(), 3);
        let signed_only = LensRequest { signed_only: true, ..LensRequest::default() };
        let entries = lens(items.clone(), &alice().did, &signed_only).unwrap();
        assert_eq!(
            entries.iter().map(|e| e.target.as_str()).collect::<Vec<_>>(),
            [bob.did.as_str(), "https://sushi.example"]
        );
        let limited = LensRequest { limit: Some(1), ..LensRequest::default() };
        assert_eq!(lens(items.clone(), &alice().did, &limited).unwrap().len(), 1);

        let rollups = rollup(items, &alice().did, &signed_only, "2024-02-01T00:00:00Z").unwrap();
        assert_eq!(rollups.len(), 2);
        assert!(rollups.iter().all(|a| a.source == alice().did && a.extra["rollup"] == "agent-lens"));
    }

    #[test]
    fn lens_rejects_bad_requests_and_items() {
        let bad_depth = LensRequest { depth: 0, ..LensRequest::default() };
        assert!(lens(vec![], "a", &bad_depth).is_err());
        let bad_decay = LensRequest { decay: 1.5, ..LensRequest::default() };
        assert!(lens(vec![], "a", &bad_decay).is_err());
        let err = lens(vec![json!({"source": "a"})], "a", &LensRequest::default()).unwrap_err();
        assert!(err.to_string().contains("item 1"), "{err}");
        let request: LensRequest = serde_json::from_str(r#"{"topic":"sushi","signedOnly":true}"#).unwrap();
        assert_eq!(request.depth, 3);
        assert!(request.signed_only);
        // A misspelt option is an error, not a silently ignored field (#76).
        let err = serde_json::from_str::<LensRequest>(r#"{"signedonly":true}"#).unwrap_err();
        assert!(err.to_string().contains("unknown field `signedonly`"), "{err}");
        let err = serde_json::from_value::<WebvhOptions>(json!({ "version": 1 })).unwrap_err();
        assert!(err.to_string().contains("unknown field `version`"), "{err}");
    }

    #[test]
    fn vc_jwt_sign_and_verify() {
        let atom =
            json!({ "source": alice().did, "target": "https://sushi.example", "content": "sushi", "value": "0.9" });
        let jwt = sign_vc_jwt(atom.clone(), &alice().secret_key_multibase, "2024-01-01T00:00:00Z").unwrap();
        let result = verify_vc_jwt(&jwt);
        assert!(result.valid, "{result:?}");
        assert_eq!(result.issuer.as_deref(), Some(alice().did.as_str()));
        assert_eq!(result.id, verify(&signed("https://sushi.example", "0.9")).id, "same atom, same atom ID");
        assert_ne!(result.credential_id, result.id);
        // A Data Integrity credential converts: its proof is dropped.
        let resigned =
            sign_vc_jwt(signed("https://sushi.example", "0.9"), &alice().secret_key_multibase, "2030-01-01T00:00:00Z");
        assert_eq!(resigned.unwrap(), jwt);
        assert!(sign_vc_jwt(atom, "zNotAKey", "2024-01-01T00:00:00Z").is_err());
        // With the issuer's resolved document: the same result; another DID's document fails.
        assert_eq!(verify_vc_jwt_with(&jwt, &resolve_did_key(&alice().did).unwrap()), result);
        let bob = resolve_did_key(&keypair_from_seed(&[2; 32]).unwrap().did).unwrap();
        assert!(verify_vc_jwt_with(&jwt, &bob).error.unwrap().contains("issuer"));
        let bad = verify_vc_jwt("eyJ.x.y");
        assert!(!bad.valid);
        assert!(bad.error.unwrap().contains("vc+jwt"));
    }

    #[test]
    fn exports_use_current_atoms() {
        let old = signed("https://sushi.example", "0.9");
        let new = sign_atom(
            json!({ "source": alice().did, "target": "https://sushi.example", "content": "sushi", "value": "-0.5" }),
            &alice().secret_key_multibase,
            "2024-02-01T00:00:00Z",
        )
        .unwrap();
        let items = vec![old, new];
        let peer = to_peer_trust(items.clone()).unwrap();
        assert_eq!(peer.len(), 1);
        assert_eq!(peer[0]["credentialSubject"]["trustworthiness"], json!([{ "scope": "sushi", "level": -0.5 }]));
        assert_eq!(from_peer_trust(&peer[0]).unwrap()[0].value.unwrap().to_string(), "-0.5");
        assert_eq!(to_ijv_csv(items.clone(), &CsvOptions::default()).unwrap(), "i,j,v\n");
        let labels = to_atproto_labels(items.clone()).unwrap();
        let vals: Vec<_> = labels.iter().map(|l| (l.val.as_str(), l.neg)).collect();
        assert_eq!(vals, [("distrusted-sushi", false), ("trusted-sushi", true)]);
        assert_eq!(to_nostr_labels(items.clone()).unwrap().len(), 1);
        assert_eq!(to_schema_org(items).unwrap()["@graph"][0]["reviewRating"]["ratingValue"], json!(-0.5));
    }

    #[test]
    fn reputons_round_trip_and_carry_rollups() {
        let items =
            vec![signed("https://a.example", "0.5"), json!({ "source": "urn:a", "target": "urn:b", "value": -1 })];
        let response = to_reputons(items.clone()).unwrap();
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["application"], "trustgraph");
        assert_eq!(json["reputons"][0]["rating"], 0.75);
        assert_eq!(json["reputons"][1]["rating"], 0.0);
        let atoms = from_reputons(json).unwrap();
        assert_eq!(atoms, items.into_iter().map(|i| parse_atom(i).unwrap()).collect::<Vec<_>>());

        let err = to_reputons(vec![
            json!({ "source": "urn:a", "target": "urn:b", "value": 1 }),
            json!({ "source": "urn:a" }),
        ]);
        assert!(err.unwrap_err().to_string().contains("item 2"));
        assert!(from_reputons(json!({ "application": "trustgraph" })).is_err());

        let bob = keypair_from_seed(&[2; 32]).unwrap();
        let rollups = rollup(
            vec![
                signed(&bob.did, "1"),
                json!({ "source": bob.did, "target": "https://sushi.example", "value": "0.8" }),
            ],
            &alice().did,
            &LensRequest::default(),
            "2024-02-01T00:00:00Z",
        )
        .unwrap();
        let items = rollups.iter().map(|a| serde_json::to_value(a).unwrap()).collect();
        let response = to_reputons(items).unwrap();
        let sushi = response.reputons.iter().find(|r| r.rated == "https://sushi.example").unwrap();
        assert_eq!((sushi.rater.as_str(), sushi.rating), (alice().did.as_str(), 0.9));
        assert_eq!((sushi.confidence, sushi.sample_size), (Some(0.5), Some(1)));
        assert_eq!(response.to_atoms().unwrap(), rollups);
    }

    #[test]
    fn build_and_verify_feed() {
        let items = vec![signed("https://a.example", "0.5"), signed("https://b.example", "-0.5")];
        let key = alice().secret_key_multibase;
        let feed = build_feed(&items, &key, "2026-01-01T00:00:00Z").unwrap();
        let json = serde_json::to_value(&feed).unwrap();
        assert_eq!(json.as_object().unwrap().keys().collect::<Vec<_>>(), ["index", "atoms"]);

        let result = verify_feed(&feed.index, &feed.atoms);
        assert!(result.valid, "{result:?}");
        assert_eq!(result.owner.as_deref(), Some(alice().did.as_str()));
        assert_eq!(result.updated.as_deref(), Some("2026-01-01T00:00:00Z"));
        assert_eq!(result.ids.unwrap()[0], atom_id(items[0].clone()).unwrap());
        assert_eq!(result.atoms.unwrap()[1].target, "https://b.example");

        let doc = resolve_did_key(&alice().did).unwrap();
        assert_eq!(verify_feed_with(&feed.index, &feed.atoms, &doc), verify_feed(&feed.index, &feed.atoms));

        let tampered = verify_feed(&feed.index, &feed.atoms.replace("-0.5", "0.5"));
        assert!(!tampered.valid);
        assert!(tampered.error.unwrap().contains("digest"));
        assert!(build_feed(&items, &key, "soon").is_err());
        let bob = keypair_from_seed(&[2; 32]).unwrap();
        assert!(build_feed(&items, &bob.secret_key_multibase, "2026-01-01T00:00:00Z").is_err());
    }

    #[test]
    fn everything_is_deterministic() {
        let items = vec![signed("https://a.example", "0.5"), signed("https://b.example", "-0.5")];
        let first =
            serde_json::to_string(&lens(items.clone(), &alice().did, &LensRequest::default()).unwrap()).unwrap();
        for _ in 0..5 {
            let again =
                serde_json::to_string(&lens(items.clone(), &alice().did, &LensRequest::default()).unwrap()).unwrap();
            assert_eq!(again, first);
        }
        assert_eq!(signed("urn:x", "1"), signed("urn:x", "1"), "Ed25519 signatures are deterministic");
    }

    #[test]
    fn did_helpers() {
        assert_eq!(did_document_url("did:web:example.com:alice").unwrap(), "https://example.com/alice/did.json");
        assert!(did_document_url("did:key:z6Mk").is_err());
        let doc = resolve_did_key(&alice().did).unwrap();
        assert_eq!(doc["id"], alice().did.as_str());
        assert!(resolve_did_key("did:web:example.com").is_err());

        let credential = signed("https://sushi.example", "0.9");
        assert!(verify_with(&credential, &doc).valid);
        let bob = resolve_did_key(&keypair_from_seed(&[2; 32]).unwrap().did).unwrap();
        let result = verify_with(&credential, &bob);
        assert!(!result.valid);
        assert!(result.error.unwrap().contains("issuer"));
        assert!(!verify_with(&credential, &json!({ "didLog": 5 })).valid);
    }

    #[test]
    fn webvh_identities_verify_across_rotations() {
        let k1 = Keypair::from_seed(&[1; 32]);
        let k2 = Keypair::from_seed(&[2; 32]);
        let t = |s: &str| s.parse::<jiff::Timestamp>().unwrap();
        let (did, log) = webvh::create_identity("example.com", &k1, &[], false, t("2026-01-01T00:00:00Z")).unwrap();
        let first = webvh::verify_log(&did, &log, None, None).unwrap().document_at(None).unwrap().clone();
        let atom = TrustAtom::new(did.clone(), "https://sushi.example").with_value("0.5".parse().unwrap());
        let old = dids::sign_atom_as(&atom, &k1, &first, t("2026-01-02T00:00:00Z")).unwrap();

        let log = webvh::rotate_identity(&did, &log, &k1, &k2, None, t("2026-02-01T00:00:00Z")).unwrap();
        let second = webvh::verify_log(&did, &log, None, None).unwrap().document_at(None).unwrap().clone();
        let new = dids::sign_atom_as(&atom, &k2, &second, t("2026-02-02T00:00:00Z")).unwrap();
        let resolved = json!({ "didLog": log });
        assert!(verify_with(&old, &resolved).valid, "signed before the rotation");
        assert!(verify_with(&new, &resolved).valid);
        assert_eq!(verify_with(&new, &resolved).issuer.as_deref(), Some(did.as_str()));

        // The old key, used after the rotation, no longer counts.
        let late = dids::sign_atom_as(&atom, &k1, &first, t("2026-03-01T00:00:00Z")).unwrap();
        assert!(!verify_with(&late, &resolved).valid);
        // `verify` alone can't resolve did:webvh.
        assert!(!verify(&new).valid);

        // vc+jwt uses the same key lookup, checked at the credential's validFrom.
        let at = |s: &str| atom.clone().with_timestamp(t(s));
        let old_jwt = jose::sign_atom_as(&at("2026-01-02T00:00:00Z"), &k1, &first, t("2026-01-02T00:00:00Z")).unwrap();
        let new_jwt = jose::sign_atom_as(&at("2026-02-02T00:00:00Z"), &k2, &second, t("2026-02-02T00:00:00Z")).unwrap();
        let late_jwt = jose::sign_atom_as(&at("2026-03-01T00:00:00Z"), &k1, &first, t("2026-03-01T00:00:00Z")).unwrap();
        assert!(verify_vc_jwt_with(&old_jwt, &resolved).valid, "signed before the rotation");
        assert_eq!(verify_vc_jwt_with(&new_jwt, &resolved).issuer.as_deref(), Some(did.as_str()));
        assert!(!verify_vc_jwt_with(&late_jwt, &resolved).valid);
        assert!(!verify_vc_jwt(&new_jwt).valid, "not a did:key");
        assert!(!verify_vc_jwt_with(&new_jwt, &json!({ "didLog": 5 })).valid);

        // Feeds owned by the did:webvh verify against its log too, across the rotation.
        let owner = dids::Resolved::Log(webvh::verify_log(&did, &log, None, None).unwrap());
        let feed = feed::build_as(&[old, new], &k2, &owner, t("2026-02-03T00:00:00Z")).unwrap();
        let result = verify_feed_with(&feed.index, &feed.atoms, &resolved);
        assert!(result.valid, "{result:?}");
        assert_eq!(result.owner.as_deref(), Some(did.as_str()));
        assert_eq!(result.ids.unwrap().len(), 2);
        assert!(verify_feed(&feed.index, &feed.atoms).error.unwrap().contains("not a did:key"));
        let wrong = verify_feed_with(&feed.index, &feed.atoms, &resolve_did_key(&alice().did).unwrap());
        assert!(!wrong.valid);
        assert!(!verify_feed_with(&feed.index, &feed.atoms, &json!({ "didLog": 5 })).valid);
        let tampered = verify_feed_with(&feed.index, &feed.atoms.replace("0.5", "0.6"), &resolved);
        assert!(tampered.error.unwrap().contains("digest"));

        let options = WebvhOptions { version_number: Some(1), ..WebvhOptions::default() };
        let resolution = resolve_did_webvh(&did, &log, &options).unwrap();
        assert_eq!(resolution.did_document_metadata.version_number, 1);
        let options: WebvhOptions = serde_json::from_value(json!({ "versionTime": "2026-02-15T00:00:00Z" })).unwrap();
        assert_eq!(resolve_did_webvh(&did, &log, &options).unwrap().did_document_metadata.version_number, 2);
        let too_early = WebvhOptions { now: Some("2026-01-15T00:00:00Z".into()), ..WebvhOptions::default() };
        assert!(resolve_did_webvh(&did, &log, &too_early).is_err());
        let bad_time = WebvhOptions { version_time: Some("soon".into()), ..WebvhOptions::default() };
        assert!(resolve_did_webvh(&did, &log, &bad_time).is_err());
    }

    #[test]
    fn lens_filters_explains_and_renders() {
        let bob = keypair_from_seed(&[2; 32]).unwrap();
        let items = vec![
            json!({ "source": alice().did, "target": bob.did, "value": "1" }),
            json!({ "source": bob.did, "target": "https://good.example", "value": "0.8" }),
            json!({ "source": bob.did, "target": "https://bad.example", "value": "-0.6" }),
        ];
        let request: LensRequest = serde_json::from_value(json!({ "minValue": 0, "maxValue": 0.9 })).unwrap();
        let entries = lens(items.clone(), &alice().did, &request).unwrap();
        assert_eq!(entries.iter().map(|e| e.target.as_str()).collect::<Vec<_>>(), ["https://good.example"]);
        assert!(entries[0].via.is_none());

        let request: LensRequest = serde_json::from_value(json!({ "explain": true, "maxValue": -0.5 })).unwrap();
        let entries = serde_json::to_value(lens(items.clone(), &alice().did, &request).unwrap()).unwrap();
        assert_eq!(entries[0]["target"], "https://bad.example");
        assert_eq!(entries[0]["via"][0]["rater"], bob.did.as_str());
        assert_eq!(entries[0]["via"][0]["path"][0]["weight"], 1.0);
        assert_eq!(entries[0]["via"][0]["path"][1]["weight"], 0.5);

        for (min, max) in [(Some(-2.0), None), (None, Some(1.5)), (Some(0.5), Some(0.0))] {
            let bad = LensRequest { min_value: min, max_value: max, ..LensRequest::default() };
            assert!(lens(vec![], "a", &bad).is_err(), "{min:?} {max:?}");
        }

        let labels = BTreeMap::from([(bob.did.clone(), "bob".to_owned())]);
        let dot = render_lens(items.clone(), &alice().did, "dot", &LensRequest::default(), labels.clone()).unwrap();
        assert!(dot.contains("[label=\"bob\\nscore 1\"]"), "{dot}");
        assert!(dot.contains("-> \"https://bad.example\""), "{dot}");
        let mermaid = render_lens(items.clone(), &alice().did, "mermaid", &LensRequest::default(), labels).unwrap();
        assert!(mermaid.contains("flowchart LR"));
        assert!(render_lens(items, &alice().did, "png", &LensRequest::default(), BTreeMap::new()).is_err());
    }

    /// A `did:web` DID document for `did:web:example.com` whose `key-1` holds
    /// `key`, listed under `assertionMethod` if `asserts`.
    fn web_doc(key: &KeyInfo, asserts: bool) -> Json {
        let id = "did:web:example.com";
        let method = json!({
            "id": format!("{id}#key-1"),
            "type": "Multikey",
            "controller": id,
            "publicKeyMultibase": key.public_key_multibase,
        });
        let relationship = if asserts { "assertionMethod" } else { "authentication" };
        json!({ "id": id, "verificationMethod": [method], relationship: ["#key-1"] })
    }

    #[test]
    fn render_lens_rejects_bad_options_and_items() {
        let items = vec![json!({ "source": alice().did, "target": "urn:x", "value": "1" })];
        let render =
            |items: Vec<Json>, request: &LensRequest| render_lens(items, &alice().did, "dot", request, BTreeMap::new());
        assert!(render(items.clone(), &LensRequest::default()).is_ok());
        let bad_requests = [
            LensRequest { depth: 0, ..LensRequest::default() },
            LensRequest { depth: 11, ..LensRequest::default() },
            LensRequest { decay: 1.5, ..LensRequest::default() },
            LensRequest { min_value: Some(-2.0), ..LensRequest::default() },
            LensRequest { min_value: Some(0.5), max_value: Some(0.0), ..LensRequest::default() },
        ];
        for request in &bad_requests {
            assert!(render(items.clone(), request).is_err(), "{request:?}");
        }
        let mut bad_items = items.clone();
        bad_items.push(json!({ "source": alice().did }));
        let err = render(bad_items, &LensRequest::default()).unwrap_err();
        assert!(err.to_string().contains("item 2"), "{err}");
        let mut forged = signed("urn:x", "0.9");
        forged["credentialSubject"]["value"] = json!("-1");
        assert!(render(vec![forged], &LensRequest::default()).is_err(), "signed items are verified");
        let err = render_lens(items, &alice().did, "svg", &LensRequest::default(), BTreeMap::new()).unwrap_err();
        assert!(err.to_string().contains("svg"), "{err}");
    }

    #[test]
    fn verify_with_rejects_a_wrong_resolved_document() {
        let t = |s: &str| s.parse::<jiff::Timestamp>().unwrap();
        let alice_key = Keypair::from_seed(&[1; 32]);
        let bob = keypair_from_seed(&[2; 32]).unwrap();
        let doc = web_doc(&alice(), true);
        let parsed = DidDocument::from_json(&doc).unwrap();
        let atom = TrustAtom::new("did:web:example.com", "https://sushi.example").with_value("0.5".parse().unwrap());
        let credential = dids::sign_atom_as(&atom, &alice_key, &parsed, t("2026-01-02T00:00:00Z")).unwrap();
        let jwt = jose::sign_atom_as(
            &atom.clone().with_timestamp(t("2026-01-02T00:00:00Z")),
            &alice_key,
            &parsed,
            t("2026-01-02T00:00:00Z"),
        )
        .unwrap();
        assert!(verify_with(&credential, &doc).valid);
        assert!(verify_vc_jwt_with(&jwt, &doc).valid);

        // The right DID, but its key is someone else's.
        let swapped = verify_with(&credential, &web_doc(&bob, true));
        assert!(swapped.error.as_deref().unwrap().contains("signature"), "{swapped:?}");
        assert!(!verify_vc_jwt_with(&jwt, &web_doc(&bob, true)).valid);
        // The right key, but not one the DID may assert with.
        let not_asserting = verify_with(&credential, &web_doc(&alice(), false));
        assert!(not_asserting.error.as_deref().unwrap().contains("assertionMethod"), "{not_asserting:?}");
        assert!(!verify_vc_jwt_with(&jwt, &web_doc(&alice(), false)).valid);
        // Not a DID document at all.
        assert!(!verify_with(&credential, &json!({ "id": "not a did" })).valid);
        assert!(!verify_vc_jwt_with(&jwt, &json!([])).valid);
    }

    #[test]
    fn verify_feed_with_rejects_mismatched_and_forged_owners() {
        let items = vec![signed("https://a.example", "0.5")];
        let feed = build_feed(&items, &alice().secret_key_multibase, "2026-01-01T00:00:00Z").unwrap();
        let bob = keypair_from_seed(&[2; 32]).unwrap();

        // Another DID's document.
        let other = verify_feed_with(&feed.index, &feed.atoms, &resolve_did_key(&bob.did).unwrap());
        assert!(!other.valid);
        assert!(other.error.unwrap().contains("owned by"));
        // The owner's DID, but someone else's key.
        let mut forged = resolve_did_key(&alice().did).unwrap();
        forged["verificationMethod"][0]["publicKeyMultibase"] = json!(bob.public_key_multibase);
        let forged = verify_feed_with(&feed.index, &feed.atoms, &forged);
        assert!(forged.error.unwrap().contains("did not sign"), "the index is checked against the document");
        // Not a DID document, or another DID's log.
        assert!(!verify_feed_with(&feed.index, &feed.atoms, &json!({ "id": 5 })).valid);
        assert!(!verify_feed_with(&feed.index, &feed.atoms, &json!({ "didLog": "" })).valid);

        // A did:web owner: the document's key must be an assertion key.
        let t = |s: &str| s.parse::<jiff::Timestamp>().unwrap();
        let key = Keypair::from_seed(&[1; 32]);
        let doc = web_doc(&alice(), true);
        let owner = dids::Resolved::Document(Box::new(DidDocument::from_json(&doc).unwrap()));
        let atom = TrustAtom::new("did:web:example.com", "https://sushi.example").with_value("0.5".parse().unwrap());
        let credential =
            dids::sign_atom_as(&atom, &key, &DidDocument::from_json(&doc).unwrap(), t("2026-01-02T00:00:00Z")).unwrap();
        let web = feed::build_as(&[credential], &key, &owner, t("2026-01-03T00:00:00Z")).unwrap();
        assert!(verify_feed_with(&web.index, &web.atoms, &doc).valid);
        assert!(!verify_feed_with(&web.index, &web.atoms, &web_doc(&alice(), false)).valid);
        assert!(!verify_feed_with(&web.index, &web.atoms, &web_doc(&bob, true)).valid);
    }

    #[test]
    fn verify_feed_rejects_an_atom_issued_by_someone_else() {
        let bob = keypair_from_seed(&[2; 32]).unwrap();
        let theirs = json!({ "source": bob.did, "target": "https://b.example", "content": "sushi", "value": "0.5" });
        let theirs = sign_atom(theirs, &bob.secret_key_multibase, "2024-01-01T00:00:00Z").unwrap();
        assert!(verify(&theirs).valid, "Bob's atom is validly signed, by Bob");

        // Alice's feed, with Bob's atom appended and the index honestly re-signed by Alice over those bytes,
        // so only the per-atom owner check can catch it.
        let feed =
            build_feed(&[signed("https://a.example", "0.5")], &alice().secret_key_multibase, "2026-01-01T00:00:00Z")
                .unwrap();
        let atoms = format!("{}{}\n", feed.atoms, serde_json::to_string(&theirs).unwrap());
        let mut index = feed::verify(&feed.index, &feed.atoms).unwrap().index;
        index.atom_count = 2;
        index.atoms_digest = feed::digest(&atoms);
        let index = feed::sign_index(&index, &Keypair::from_seed(&[1; 32])).unwrap();

        let resolved = resolve_did_key(&alice().did).unwrap();
        for result in [verify_feed(&index, &atoms), verify_feed_with(&index, &atoms, &resolved)] {
            assert!(!result.valid, "{result:?}");
            let err = result.error.unwrap();
            assert!(err.contains("line 2") && err.contains("not the feed owner"), "{err}");
            assert!(err.contains(&bob.did) && err.contains(&alice().did), "{err}");
        }
    }

    #[test]
    fn verify_feed_with_rejects_rotated_out_keys() {
        let k1 = Keypair::from_seed(&[1; 32]);
        let k2 = Keypair::from_seed(&[2; 32]);
        let t = |s: &str| s.parse::<jiff::Timestamp>().unwrap();
        let (did, log) = webvh::create_identity("example.com", &k1, &[], false, t("2026-01-01T00:00:00Z")).unwrap();
        let first = webvh::verify_log(&did, &log, None, None).unwrap().document_at(None).unwrap().clone();
        let atom = TrustAtom::new(did.clone(), "https://sushi.example").with_value("0.5".parse().unwrap());
        let old = dids::sign_atom_as(&atom, &k1, &first, t("2026-01-02T00:00:00Z")).unwrap();
        let log = webvh::rotate_identity(&did, &log, &k1, &k2, None, t("2026-02-01T00:00:00Z")).unwrap();
        let resolved = json!({ "didLog": log });
        // The rotated-out key, used after the rotation, as if it still counted.
        let stale = dids::Resolved::Document(Box::new(first.clone()));
        let late = dids::sign_atom_as(&atom, &k1, &first, t("2026-03-01T00:00:00Z")).unwrap();

        // The index signed with the old key after the rotation.
        let feed = feed::build_as(std::slice::from_ref(&old), &k1, &stale, t("2026-03-02T00:00:00Z")).unwrap();
        assert!(verify_feed_with(&feed.index, &feed.atoms, &first.to_json()).valid, "valid against the old document");
        let result = verify_feed_with(&feed.index, &feed.atoms, &resolved);
        assert!(result.error.unwrap().contains("did not sign"), "the index");

        // A valid index (signed before the rotation), but an atom signed with the old key after it.
        let feed = feed::build_as(&[old, late], &k1, &stale, t("2026-01-15T00:00:00Z")).unwrap();
        assert!(verify_feed_with(&feed.index, &feed.atoms, &first.to_json()).valid, "valid against the old document");
        let result = verify_feed_with(&feed.index, &feed.atoms, &resolved);
        assert!(result.error.unwrap().contains("line 2"), "the second atom");
    }

    #[test]
    fn did_document_url_rejects_non_web_dids() {
        assert_eq!(
            did_document_url("did:web:example.com%3A8443").unwrap(),
            "https://example.com:8443/.well-known/did.json"
        );
        assert_eq!(did_document_url("did:web:example.com#key-1").unwrap(), "https://example.com/.well-known/did.json");
        for bad in [
            "",
            "example.com",
            "https://example.com/did.json",
            "did:web:",
            "did:web:example.com%3A99999",
            "did:example:123",
        ] {
            assert!(did_document_url(bad).is_err(), "{bad}");
        }
    }
}
