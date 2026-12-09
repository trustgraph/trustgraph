//! Feeds: one agent's signed atoms, published as static files.
//!
//! A feed is a directory with two files (see `docs/feeds.md`):
//!
//! - [`ATOMS_FILE`] (`atoms.ndjson`): signed Trust Atom credentials, one per
//!   line, all issued by the feed's owner.
//! - [`INDEX_FILE`] (`index.json`): a signed **feed credential** naming the
//!   owner, when the feed was published, the number of atoms and the content
//!   ID of `atoms.ndjson`.
//!
//! Any static host can serve a feed. Integrity comes from the signatures, not
//! from the transport: [`verify`] checks the index's proof, that the digest
//! matches the atoms byte for byte, and every atom's own proof.
//!
//! # The v1 feed credential
//!
//! The index is a W3C VC 2.0 credential in the same strict profile as Trust
//! Atom credentials (see [`credential`]), and is signed and verified by the
//! same code:
//!
//! - `@context` is exactly `["https://www.w3.org/ns/credentials/v2",
//!   "https://trustgraph.net/ns/v1"]`.
//! - `type` is `["VerifiableCredential", "TrustFeedCredential"]`.
//! - `issuer` is the owner's DID, and `validFrom` is when the feed was
//!   published (both required).
//! - `credentialSubject` is exactly `{id, atomCount, atomsDigest}`: `id` is
//!   the owner again (the feed is the owner's statement about itself),
//!   `atomCount` the number of atoms, and `atomsDigest` the CIDv1
//!   (`bafkrei…`) of the exact bytes of `atoms.ndjson`. A legacy `Qm…`
//!   digest is accepted on input.
//! - No other properties, and one `eddsa-jcs-2022` proof whose
//!   `verificationMethod` is one of the owner's keys: its `did:key`
//!   Multikey, or an `assertionMethod` of its `did:web` / `did:webvh`
//!   document.
//!
//! # Owners
//!
//! The owner can be any DID Trust Graph resolves. A `did:key` feed needs no
//! resolution ([`build`], [`verify`]). For a `did:web` or `did:webvh` owner,
//! the caller resolves the [`owner`] and passes it in ([`build_as`],
//! [`verify_with`]). Every signature (the index's and each atom's) is
//! checked against the owner's DID document as it was when it was made, so
//! a `did:webvh` key rotation does not invalidate a feed's older atoms, and
//! the owner (the DID) stays the same.
//!
//! Like the rest of the core, nothing here does I/O: callers fetch and write
//! the files, and pass in the time.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use jiff::{RoundMode, Timestamp, TimestampRound, Unit};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};

use crate::context::TRUST_ATOM_CREDENTIAL_CONTEXT;
use crate::credential::{CREDENTIALS_V2_CONTEXT, TRUSTGRAPH_CONTEXT, VERIFIABLE_CREDENTIAL};
use crate::did::{self, AssertionKeys, DidDocument, Method, Resolved};
use crate::{ContentId, Did, Error, Keypair, Record, Result, TrustAtom, credential};

/// The file holding a feed's signed atoms, one per line.
pub const ATOMS_FILE: &str = "atoms.ndjson";

/// The file holding a feed's signed index.
pub const INDEX_FILE: &str = "index.json";

/// Where a domain publishes its feed, relative to the site root:
/// `https://example.com/.well-known/trust/index.json`.
pub const WELL_KNOWN_DIR: &str = ".well-known/trust";

/// The credential `type` of a feed index.
pub const TRUST_FEED_CREDENTIAL: &str = "TrustFeedCredential";

/// The longest `atoms.ndjson` line accepted, in bytes (64 KiB): a signed
/// Trust Atom is well under 2 KiB. A longer line is refused before it is
/// parsed, so one line cannot be blown up into a huge JSON tree (#277).
pub const MAX_ATOM_LINE: usize = 64 * 1024;

/// The most atoms a feed may hold (`atomCount`).
pub const MAX_ATOM_COUNT: usize = 1_000_000;

/// The `type` pre-v1 feed indexes used. Recognised only to explain why such
/// an index is rejected.
const LEGACY_INDEX_TYPE: &str = "TrustFeedIndex";

/// Top-level properties of a feed credential (all required).
const INDEX_PROPERTIES: [&str; 6] = ["@context", "type", "issuer", "validFrom", "credentialSubject", "proof"];
/// Properties of a feed credential's `credentialSubject` (all required).
const SUBJECT_PROPERTIES: [&str; 3] = ["id", "atomCount", "atomsDigest"];

/// What a feed's index says, without its proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedIndex {
    /// The feed's owner, a DID of any method. It signs the index (`issuer`),
    /// and issued every atom.
    pub owner: String,
    /// When the feed was published (`validFrom`), in whole seconds.
    pub updated: Timestamp,
    /// The number of atoms (non-blank lines) in [`ATOMS_FILE`].
    pub atom_count: usize,
    /// The content ID of the exact bytes of [`ATOMS_FILE`] (see [`digest`]).
    pub atoms_digest: ContentId,
}

impl FeedIndex {
    /// The index as an unsigned feed credential.
    #[must_use]
    pub fn to_credential(&self) -> Json {
        json!({
            "@context": TRUST_ATOM_CREDENTIAL_CONTEXT,
            "type": [VERIFIABLE_CREDENTIAL, TRUST_FEED_CREDENTIAL],
            "issuer": self.owner,
            "validFrom": self.updated.to_string(),
            "credentialSubject": {
                "id": self.owner,
                "atomCount": self.atom_count,
                "atomsDigest": self.atoms_digest.to_string(),
            },
        })
    }

    /// Reads a feed credential, checking that it follows the v1 profile (see
    /// the [module docs](self)). Does **not** check the proof, but requires
    /// one to be present; [`verify`] checks it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidFeed`] if the document is not a v1 feed
    /// credential.
    pub fn from_credential(index: &Json) -> Result<Self> {
        let doc = index.as_object().ok_or_else(|| bad(&format!("{INDEX_FILE} must be a JSON object")))?;
        if doc.get("type").and_then(Json::as_str) == Some(LEGACY_INDEX_TYPE) {
            return Err(bad(&format!(
                "this is a pre-v1 feed index (`{LEGACY_INDEX_TYPE}`); its owner needs to publish it again with a \
                 current `trust publish`"
            )));
        }
        check_properties(doc, &INDEX_PROPERTIES, "the feed credential")?;
        if doc.get("@context") != Some(&json!(TRUST_ATOM_CREDENTIAL_CONTEXT)) {
            return Err(bad(&format!(
                "`@context` must be exactly [\"{CREDENTIALS_V2_CONTEXT}\", \"{TRUSTGRAPH_CONTEXT}\"]"
            )));
        }
        if doc.get("type") != Some(&json!([VERIFIABLE_CREDENTIAL, TRUST_FEED_CREDENTIAL])) {
            return Err(bad(&format!("`type` must be [\"{VERIFIABLE_CREDENTIAL}\", \"{TRUST_FEED_CREDENTIAL}\"]")));
        }
        let owner = doc.get("issuer").and_then(Json::as_str).ok_or_else(|| bad("`issuer` must be a DID string"))?;
        match Method::of(owner).map_err(|e| bad(&format!("`issuer`: {e}")))? {
            // The parse error quotes the issuer whole: cut it (#477).
            Method::Key => {
                _ = owner.parse::<Did>().map_err(|e| bad(&format!("`issuer`: {}", bound_echo(&e, owner))))?;
            }
            Method::Web | Method::WebVh => {}
            _ => {
                let owner = did::bounded(owner);
                return Err(bad(&format!("`issuer`: `{owner}` is not a did:key, did:web or did:webvh")));
            }
        }
        if !did::split_did_url(owner).1.is_empty() {
            let owner = did::bounded(owner);
            return Err(bad(&format!("`issuer`: `{owner}` is a DID URL, not a DID")));
        }
        let owner = owner.to_owned();
        let updated: Timestamp = doc
            .get("validFrom")
            .and_then(Json::as_str)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| bad("`validFrom` must be an RFC 3339 date-time with a time zone"))?;

        let subject = doc
            .get("credentialSubject")
            .and_then(Json::as_object)
            .ok_or_else(|| bad("`credentialSubject` must be a single object"))?;
        check_properties(subject, &SUBJECT_PROPERTIES, "`credentialSubject`")?;
        if subject.get("id").and_then(Json::as_str) != Some(owner.as_str()) {
            return Err(bad("`credentialSubject.id` must be the issuer: a feed is its owner's statement about itself"));
        }
        let atom_count = subject
            .get("atomCount")
            .and_then(Json::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| bad("`atomCount` must be a non-negative integer"))?;
        if atom_count > MAX_ATOM_COUNT {
            return Err(bad(&format!("`atomCount` is {atom_count}; a feed holds at most {MAX_ATOM_COUNT} atoms")));
        }
        let atoms_digest =
            subject.get("atomsDigest").and_then(Json::as_str).ok_or_else(|| bad("`atomsDigest` must be a string"))?;
        // The parse error quotes the digest whole: cut it (#477).
        let atoms_digest =
            atoms_digest.parse().map_err(|e| bad(&format!("`atomsDigest`: {}", bound_echo(&e, atoms_digest))))?;
        Ok(Self { owner, updated, atom_count, atoms_digest })
    }
}

/// `e`, an error from parsing `input`, as a message whose echo of `input` is
/// cut to the bound (#477). Only the echo is cut: an input within the bound
/// leaves the message whole, and a longer one keeps the reason after it.
fn bound_echo(e: &Error, input: &str) -> String {
    let msg = e.to_string();
    match did::bounded(input) {
        Cow::Borrowed(_) => msg,
        Cow::Owned(cut) if msg.contains(input) => msg.replace(input, &cut),
        // The message quotes only a part of the input: cut it whole.
        Cow::Owned(_) => did::bounded(&msg).into_owned(),
    }
}

/// A feed, ready to write out: [`INDEX_FILE`] and [`ATOMS_FILE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feed {
    /// The signed feed credential.
    pub index: Json,
    /// The contents of `atoms.ndjson`.
    pub atoms: String,
}

/// A feed that passed [`verify`] or [`verify_with`].
#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedFeed {
    /// The index, without its proof.
    pub index: FeedIndex,
    /// The owner's DID (any method).
    pub owner: String,
    /// Every atom, verified, in file order.
    pub records: Vec<Record>,
}

/// The digest of an `atoms.ndjson` file, as recorded in the index: the CIDv1
/// (`bafkrei…`) of its exact bytes.
#[must_use]
pub fn digest(atoms: &str) -> ContentId {
    ContentId::of_bytes(atoms.as_bytes())
}

/// Builds a feed from signed credentials, all issued by `keypair`'s
/// `did:key`, stamped `updated` (truncated to whole seconds). Duplicates
/// (same atom ID) are dropped; order is kept. For a `did:web` or `did:webvh`
/// owner, use [`build_as`].
///
/// # Errors
///
/// Fails if a credential does not verify, or was issued by anyone else.
pub fn build(credentials: &[Json], keypair: &Keypair, updated: Timestamp) -> Result<Feed> {
    build_as(credentials, keypair, &Resolved::did_key(&keypair.did()), updated)
}

/// Builds a feed owned by any DID: `owner` is the owner's resolved DID, and
/// `keypair` one of its `assertionMethod` keys at `updated`, which signs the
/// index. Every credential must be issued by the owner and verify against
/// the owner's DID as it was when it was signed (so, for `did:webvh`, atoms
/// signed before a key rotation can still be published). Otherwise as
/// [`build`].
///
/// # Errors
///
/// Fails if a credential does not verify or was issued by anyone else, or
/// `keypair` is not a signing key of the owner at `updated`.
pub fn build_as(credentials: &[Json], keypair: &Keypair, owner: &Resolved, updated: Timestamp) -> Result<Feed> {
    let mut seen = HashSet::new();
    let mut atoms = String::new();
    let mut indexed = Indexed::new();
    for (n, json) in credentials.iter().enumerate() {
        let item = |e: Error| Error::InvalidFeed(format!("atom {}: {e}", n + 1));
        let atom = verify_atom(json, owner, &mut indexed).map_err(item)?;
        if seen.insert(atom.id()?) {
            let line = serde_json::to_string(json)?;
            if line.len() > MAX_ATOM_LINE {
                return Err(bad(&format!("atom {}: it is longer than {MAX_ATOM_LINE} bytes", n + 1)));
            }
            atoms.push_str(&line);
            atoms.push('\n');
        }
    }
    if seen.len() > MAX_ATOM_COUNT {
        return Err(bad(&format!("{} atoms; a feed holds at most {MAX_ATOM_COUNT}", seen.len())));
    }
    let updated = updated
        .round(TimestampRound::new().smallest(Unit::Second).mode(RoundMode::Trunc))
        .map_err(|e| Error::InvalidFeed(e.to_string()))?;
    let index =
        FeedIndex { owner: owner.did().to_owned(), updated, atom_count: seen.len(), atoms_digest: digest(&atoms) };
    Ok(Feed { index: sign_index_as(&index, keypair, owner)?, atoms })
}

/// Signs a `did:key` owner's feed index with the owner's key (proof
/// `created` = `updated`).
///
/// # Errors
///
/// Returns [`Error::InvalidFeed`] if `keypair` is not the index's owner.
pub fn sign_index(index: &FeedIndex, keypair: &Keypair) -> Result<Json> {
    sign_index_as(index, keypair, &Resolved::did_key(&keypair.did()))
}

/// Signs a feed index as its owner, `owner` resolved, with `keypair`: one of
/// the owner's `assertionMethod` keys when the feed was published (proof
/// `created` = `updated`).
///
/// # Errors
///
/// Returns [`Error::InvalidFeed`] if `owner` is not the index's owner, or
/// [`Error::InvalidKey`] if `keypair` is not one of its keys at `updated`.
pub fn sign_index_as(index: &FeedIndex, keypair: &Keypair, owner: &Resolved) -> Result<Json> {
    if owner.did() != index.owner {
        let (index_owner, owner) = (did::bounded(&index.owner), did::bounded(owner.did()));
        return Err(Error::InvalidFeed(format!("the index belongs to `{index_owner}`, not `{owner}`")));
    }
    did::sign_as(&index.to_credential(), keypair, owner.document_at(Some(index.updated))?, index.updated)
}

/// The DID a feed's index names as its owner (`issuer`), unverified: the DID
/// to resolve before calling [`verify_with`].
///
/// # Errors
///
/// Returns [`Error::InvalidFeed`] if the index is not a v1 feed credential.
pub fn owner(index: &Json) -> Result<String> {
    Ok(FeedIndex::from_credential(index)?.owner)
}

/// Verifies a feed owned by a `did:key`: the index's profile, proof and
/// owner, the digest of `atoms` (the exact bytes of `atoms.ndjson`), the
/// count, and every atom's proof and issuer. For other owners, resolve the
/// [`owner`] and use [`verify_with`].
///
/// # Errors
///
/// Returns [`Error::Verification`] if any signature, the digest or the count
/// does not match, or an atom was issued by someone other than the owner;
/// [`Error::InvalidFeed`] if the index or a line is malformed, or the owner
/// is not a `did:key`.
pub fn verify(index: &Json, atoms: &str) -> Result<VerifiedFeed> {
    let owner = owner(index)?;
    let Ok(did) = owner.parse::<Did>() else {
        let owner = did::bounded(&owner);
        return Err(Error::InvalidFeed(format!(
            "the owner `{owner}` is not a did:key: resolve it, and verify the feed against its DID"
        )));
    };
    verify_with(index, atoms, &Resolved::did_key(&did))
}

/// Verifies a feed against its owner's resolved DID (any method): as
/// [`verify`], with every signature (the index's, and each atom's) checked
/// against the owner's DID document as it was when it was made.
///
/// # Errors
///
/// As [`verify`]; also [`Error::Verification`] if `owner` is not the DID
/// the index names.
pub fn verify_with(index: &Json, atoms: &str, owner: &Resolved) -> Result<VerifiedFeed> {
    let parsed = FeedIndex::from_credential(index)?;
    if parsed.owner != owner.did() {
        let (index_owner, owner) = (did::bounded(&parsed.owner), did::bounded(owner.did()));
        return Err(Error::Verification(format!(
            "{INDEX_FILE} is owned by `{index_owner}`, but the DID given is `{owner}`"
        )));
    }
    owner.document_for(index).and_then(|document| did::verify_with(index, document)).map_err(|e| match e {
        Error::Verification(msg) => {
            Error::Verification(format!("index owner `{}` did not sign it: {msg}", did::bounded(&parsed.owner)))
        }
        other => other,
    })?;
    if digest(atoms) != parsed.atoms_digest {
        return Err(Error::Verification(format!("{ATOMS_FILE} does not match the digest in {INDEX_FILE}")));
    }

    // Measure every line before any is parsed (#277).
    let lines = || atoms.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    if let Some((n, line)) = lines().find(|(_, l)| l.len() > MAX_ATOM_LINE) {
        return Err(bad(&format!(
            "{ATOMS_FILE} line {} is {} bytes, over the limit of {MAX_ATOM_LINE}",
            n + 1,
            line.len()
        )));
    }
    // Count the lines before any is parsed (#313): each one is parsed and
    // its signature checked, so a feed with more lines than its signed
    // `atomCount` is refused without that work.
    let count = lines().count();
    if count != parsed.atom_count {
        return Err(Error::Verification(format!(
            "{INDEX_FILE} says {} atoms, {ATOMS_FILE} has {count}",
            parsed.atom_count
        )));
    }

    // One record per line, or an error: the count above stays exact.
    let mut records = Vec::new();
    let mut indexed = Indexed::new();
    for (n, line) in lines() {
        let at = |e: Error| match e {
            Error::Verification(msg) => Error::Verification(format!("{ATOMS_FILE} line {}: {msg}", n + 1)),
            other => bad(&format!("{ATOMS_FILE} line {}: {other}", n + 1)),
        };
        let json = crate::json::from_str(line).map_err(|e| at(e.into()))?;
        let atom = verify_atom(&json, owner, &mut indexed).map_err(at)?;
        records.push(Record { id: atom.id().map_err(at)?, atom, credential: Some(json) });
    }
    let owner = parsed.owner.clone();
    Ok(VerifiedFeed { index: parsed, owner, records })
}

/// The owner's documents that a feed's lines were checked against, each
/// indexed once (#352). A `did:webvh` owner has one per version in use,
/// told apart by address: each is borrowed from the [`Resolved`], which
/// outlives the map, so no two are ever at the same address.
type Indexed<'a> = BTreeMap<*const DidDocument, AssertionKeys<'a>>;

/// Verifies one signed atom of `owner`'s feed, against the owner's DID as it
/// was when the atom was signed.
fn verify_atom<'a>(json: &Json, owner: &'a Resolved, indexed: &mut Indexed<'a>) -> Result<TrustAtom> {
    if json.get("proof").is_none() {
        return Err(Error::InvalidCredential("not signed".into()));
    }
    let atom = credential::from_credential(json)?;
    if atom.source != owner.did() {
        let (source, owner) = (did::bounded(&atom.source), did::bounded(owner.did()));
        return Err(Error::Verification(format!("issued by `{source}`, not the feed owner `{owner}`")));
    }
    let document = owner.document_for(json)?;
    let keys = indexed.entry(std::ptr::from_ref(document)).or_insert_with(|| document.assertion_keys());
    did::verify_atom_with_keys(json, keys)
}

fn bad(msg: &str) -> Error {
    Error::InvalidFeed(msg.into())
}

/// Requires exactly the `expected` properties.
fn check_properties(object: &Map<String, Json>, expected: &[&str], what: &str) -> Result<()> {
    if let Some(key) = object.keys().find(|k| !expected.contains(&k.as_str())) {
        // The key is the feed's own text, of any length.
        let key = did::bounded(key);
        return Err(bad(&format!("`{key}` is not allowed in {what} by the Trust Graph v1 profile")));
    }
    if let Some(key) = expected.iter().find(|k| !object.contains_key(**k)) {
        return Err(bad(&format!("{what} is missing `{key}`")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::did::webvh;

    fn alice() -> Keypair {
        Keypair::from_seed(&[1; 32])
    }

    fn signed(key: &Keypair, target: &str) -> Json {
        let atom = TrustAtom::new(key.did().to_string(), target).with_value("0.5".parse().unwrap());
        credential::sign_atom(&atom, key, Timestamp::UNIX_EPOCH).unwrap()
    }

    fn at() -> Timestamp {
        "2026-01-01T00:00:00Z".parse().unwrap()
    }

    fn feed() -> Feed {
        let a = signed(&alice(), "https://a.example");
        build(&[a.clone(), signed(&alice(), "https://b.example"), a], &alice(), at()).unwrap()
    }

    /// The index of `feed()`, re-signed by `key` after `edit`.
    fn resigned(key: &Keypair, edit: impl FnOnce(&mut Json)) -> Json {
        let mut doc = feed().index;
        doc.as_object_mut().unwrap().remove("proof");
        edit(&mut doc);
        credential::sign(&doc, key, at()).unwrap()
    }

    #[test]
    fn build_then_verify() {
        let feed = feed();
        assert_eq!(feed.atoms.lines().count(), 2, "duplicates dropped");
        assert_eq!(feed.index["@context"], json!(TRUST_ATOM_CREDENTIAL_CONTEXT));
        assert_eq!(feed.index["type"], json!(["VerifiableCredential", "TrustFeedCredential"]));
        assert_eq!(feed.index["issuer"], alice().did().as_str());
        assert_eq!(feed.index["validFrom"], "2026-01-01T00:00:00Z");
        assert_eq!(feed.index["credentialSubject"]["id"], alice().did().as_str());
        assert_eq!(feed.index["credentialSubject"]["atomCount"], 2);
        let digest_text = feed.index["credentialSubject"]["atomsDigest"].as_str().unwrap();
        assert_eq!(digest_text, digest(&feed.atoms).to_string());
        assert!(digest_text.starts_with("bafkrei"), "{digest_text}");
        assert_eq!(feed.index["proof"]["cryptosuite"], "eddsa-jcs-2022");
        assert_eq!(feed.index["proof"]["verificationMethod"], alice().did().verification_method());

        let verified = verify(&feed.index, &feed.atoms).unwrap();
        assert_eq!(verified.owner, alice().did().as_str());
        assert_eq!(verified.index.updated, at());
        assert_eq!(verified.records.len(), 2);
        assert!(verified.records.iter().all(Record::is_signed));
        assert_eq!(verified.records[1].atom.target, "https://b.example");
    }

    /// An atoms line with the same key twice is rejected, even when its
    /// signature checks out for the last value (which `serde_json` keeps).
    #[test]
    fn rejects_a_duplicate_key_in_an_atoms_line() {
        let atoms = feed().atoms.replacen(r#""value":"0.5""#, r#""value":"-1","value":"0.5""#, 1);
        assert_ne!(atoms, feed().atoms);
        let index =
            resigned(&alice(), |doc| doc["credentialSubject"]["atomsDigest"] = json!(digest(&atoms).to_string()));
        let err = verify(&index, &atoms).unwrap_err().to_string();
        assert!(err.contains("atoms.ndjson line 1") && err.contains("duplicate key `value`"), "{err}");
    }

    #[test]
    fn updated_is_whole_seconds() {
        let updated: Timestamp = "2026-01-01T00:00:00.75Z".parse().unwrap();
        let feed = build(&[], &alice(), updated).unwrap();
        assert_eq!(feed.index["validFrom"], "2026-01-01T00:00:00Z");
        assert_eq!(feed.index["proof"]["created"], "2026-01-01T00:00:00Z");
    }

    #[test]
    fn empty_feed_is_valid() {
        let feed = build(&[], &alice(), at()).unwrap();
        assert_eq!(feed.atoms, "");
        assert_eq!(verify(&feed.index, &feed.atoms).unwrap().records.len(), 0);
    }

    #[test]
    fn accepts_a_legacy_digest() {
        let feed = feed();
        let legacy = digest(&feed.atoms).to_legacy_string();
        let index = resigned(&alice(), |d| d["credentialSubject"]["atomsDigest"] = json!(legacy));
        assert_eq!(verify(&index, &feed.atoms).unwrap().index.atoms_digest, digest(&feed.atoms));
    }

    #[test]
    fn rejects_pre_v1_indexes() {
        let feed = feed();
        let old = credential::sign(
            &json!({
                "@context": [TRUSTGRAPH_CONTEXT],
                "type": "TrustFeedIndex",
                "owner": alice().did().as_str(),
                "updated": "2026-01-01T00:00:00Z",
                "atoms": { "count": 2, "digest": digest(&feed.atoms).to_legacy_string() },
            }),
            &alice(),
            at(),
        )
        .unwrap();
        let err = verify(&old, &feed.atoms).unwrap_err();
        assert!(matches!(err, Error::InvalidFeed(_)), "{err}");
        assert!(err.to_string().contains("pre-v1"), "{err}");
    }

    #[test]
    fn rejects_indexes_outside_the_v1_profile() {
        type Edit = Box<dyn Fn(&mut Json)>;
        let feed = feed();
        let cases: [(&str, Edit); 10] = [
            ("validFrom", Box::new(|d| _ = d.as_object_mut().unwrap().remove("validFrom"))),
            ("validFrom", Box::new(|d| d["validFrom"] = json!("2026-01-01"))),
            ("@context", Box::new(|d| d["@context"] = json!([TRUSTGRAPH_CONTEXT]))),
            ("type", Box::new(|d| d["type"] = json!(["VerifiableCredential", "TrustAtomCredential"]))),
            ("`id`", Box::new(|d| d["id"] = json!("urn:uuid:58172aac-d8ba-11ed-83dd-0b3aef56cc33"))),
            ("credentialSubject.id", Box::new(|d| d["credentialSubject"]["id"] = json!("https://alice.example"))),
            ("atomCount", Box::new(|d| d["credentialSubject"]["atomCount"] = json!("2"))),
            ("atomsDigest", Box::new(|d| d["credentialSubject"]["atomsDigest"] = json!("nope"))),
            ("`extra`", Box::new(|d| d["credentialSubject"]["extra"] = json!({}))),
            ("issuer", Box::new(|d| d["issuer"] = json!("https://alice.example"))),
        ];
        for (expected, edit) in cases {
            let index = resigned(&alice(), edit);
            let err = verify(&index, &feed.atoms).unwrap_err();
            assert!(matches!(err, Error::InvalidFeed(_)), "{expected}: {err}");
            assert!(err.to_string().contains(expected), "{expected}: {err}");
        }
    }

    #[test]
    fn build_rejects_other_issuers_and_unsigned_atoms() {
        let bob = Keypair::from_seed(&[2; 32]);
        let err = build(&[signed(&bob, "urn:x")], &alice(), at()).unwrap_err();
        assert!(err.to_string().contains("not the feed owner"), "{err}");
        let unsigned = credential::to_credential(&TrustAtom::new(alice().did().to_string(), "urn:x")).unwrap();
        assert!(build(&[unsigned], &alice(), at()).is_err());
        let mut forged = signed(&alice(), "urn:x");
        forged["credentialSubject"]["value"] = json!("1");
        assert!(build(&[forged], &alice(), at()).is_err());
    }

    #[test]
    fn rejects_a_tampered_atom_even_with_a_matching_digest() {
        let feed = feed();
        let atoms = feed.atoms.replacen("\"0.5\"", "\"1\"", 1);
        // Re-sign the index over the tampered bytes, so only the atom's own proof can catch it.
        let mut index = verify(&feed.index, &feed.atoms).unwrap().index;
        index.atoms_digest = digest(&atoms);
        let err = verify(&sign_index(&index, &alice()).unwrap(), &atoms).unwrap_err();
        assert!(matches!(err, Error::Verification(_)), "{err}");
        assert!(err.to_string().contains("line 1"), "{err}");
    }

    #[test]
    fn rejects_digest_mismatch() {
        let feed = feed();
        for atoms in [feed.atoms.replacen("\"0.5\"", "\"1\"", 1), format!("{}\n", feed.atoms), String::new()] {
            let err = verify(&feed.index, &atoms).unwrap_err();
            assert!(err.to_string().contains("digest"), "{err}");
        }
    }

    #[test]
    fn rejects_tampered_or_foreign_index() {
        let feed = feed();
        let mut tampered = feed.index.clone();
        tampered["credentialSubject"]["atomCount"] = json!(1);
        assert!(matches!(verify(&tampered, &feed.atoms), Err(Error::Verification(_))));

        // Mallory re-signs Alice's feed under her own name: the atoms aren't hers.
        let mallory = Keypair::from_seed(&[9; 32]);
        let mut index = verify(&feed.index, &feed.atoms).unwrap().index;
        index.owner = mallory.did().to_string();
        let err = verify(&sign_index(&index, &mallory).unwrap(), &feed.atoms).unwrap_err();
        assert!(err.to_string().contains("not the feed owner"), "{err}");

        // Signed by Mallory, but claiming to be Alice's.
        let claimed = resigned(&mallory, |d| d["validFrom"] = json!("2030-01-01T00:00:00Z"));
        assert!(verify(&claimed, &feed.atoms).unwrap_err().to_string().contains("did not sign"));
        assert!(sign_index(&verify(&feed.index, &feed.atoms).unwrap().index, &mallory).is_err());

        let mut unsigned = feed.index.clone();
        unsigned.as_object_mut().unwrap().remove("proof");
        assert!(verify(&unsigned, &feed.atoms).is_err());
    }

    #[test]
    fn rejects_wrong_count() {
        let mut index = verify(&feed().index, &feed().atoms).unwrap().index;
        index.atom_count = 3;
        let wrong_count = sign_index(&index, &alice()).unwrap();
        assert!(verify(&wrong_count, &feed().atoms).unwrap_err().to_string().contains("says 3 atoms"));
    }

    #[test]
    fn rejects_bad_lines() {
        let owner = alice();
        let index_for = |atoms: &str, count: usize| {
            let index = FeedIndex {
                owner: owner.did().to_string(),
                updated: at(),
                atom_count: count,
                atoms_digest: digest(atoms),
            };
            sign_index(&index, &owner).unwrap()
        };
        for atoms in ["{oops\n", "{\"source\":\"urn:a\",\"target\":\"urn:b\"}\n"] {
            let err = verify(&index_for(atoms, 1), atoms).unwrap_err();
            assert!(matches!(err, Error::InvalidFeed(_)), "{err}");
        }
        let bob = format!("{}\n", signed(&Keypair::from_seed(&[2; 32]), "urn:x"));
        assert!(verify(&index_for(&bob, 1), &bob).unwrap_err().to_string().contains("not the feed owner"));
    }

    /// An `atoms.ndjson` line over [`MAX_ATOM_LINE`], or an `atomCount`
    /// over [`MAX_ATOM_COUNT`], is refused before any line is parsed, even
    /// when the owner signed it (#277).
    #[test]
    fn rejects_a_huge_line_and_count_before_parsing() {
        let owner = alice();
        let index_for = |atoms: &str, count: usize| {
            let index = FeedIndex {
                owner: owner.did().to_string(),
                updated: at(),
                atom_count: count,
                atoms_digest: digest(atoms),
            };
            sign_index(&index, &owner).unwrap()
        };
        let huge = format!("[{}0]\n", "0,".repeat(MAX_ATOM_LINE / 2));
        let err = verify(&index_for(&huge, 1), &huge).unwrap_err().to_string();
        assert!(err.contains(&format!("line 1 is {} bytes", huge.len() - 1)), "{err}");

        let many = index_for("", MAX_ATOM_COUNT + 1);
        let err = verify(&many, "").unwrap_err().to_string();
        assert!(err.contains("at most 1000000 atoms"), "{err}");
        // Every line is measured before any is parsed; the limits are inclusive.
        let both = format!("{{oops\n{huge}");
        assert!(verify(&index_for(&both, 2), &both).unwrap_err().to_string().contains("line 2 is"));
        let edge = format!("{}\n", "x".repeat(MAX_ATOM_LINE));
        assert!(!verify(&index_for(&edge, 1), &edge).unwrap_err().to_string().contains("over the limit"));
        assert!(!verify(&index_for("", MAX_ATOM_COUNT), "").unwrap_err().to_string().contains("at most"));
    }

    /// The lines are counted against `atomCount` before any is parsed or
    /// its signature checked (#313): none of these lines is JSON, so only
    /// the count can refuse them. Both entry points, `verify` and
    /// `verify_with`, refuse with the count error.
    #[test]
    fn rejects_a_wrong_count_before_parsing() {
        let owner = alice();
        let index_for = |atoms: &str, count: usize| {
            let index = FeedIndex {
                owner: owner.did().to_string(),
                updated: at(),
                atom_count: count,
                atoms_digest: digest(atoms),
            };
            sign_index(&index, &owner).unwrap()
        };
        let resolved = Resolved::did_key(&owner.did());
        let atoms = "{oops\n\n{oops\n{oops\n";
        for (count, says) in [(1, "says 1 atoms, atoms.ndjson has 3"), (5, "says 5 atoms, atoms.ndjson has 3")] {
            let index = index_for(atoms, count);
            for err in [verify(&index, atoms).unwrap_err(), verify_with(&index, atoms, &resolved).unwrap_err()] {
                assert!(matches!(err, Error::Verification(_)), "{err}");
                assert!(err.to_string().contains(says), "{err}");
            }
        }
        // A signed feed with an extra line that is not JSON: the count refuses it.
        let feed = feed();
        let extra = format!("{}{{oops\n", feed.atoms);
        let err = verify(&index_for(&extra, 2), &extra).unwrap_err().to_string();
        assert!(err.contains("says 2 atoms, atoms.ndjson has 3"), "{err}");
        // With the right count, the same bad line is the error.
        let err = verify(&index_for(&extra, 3), &extra).unwrap_err().to_string();
        assert!(err.contains("atoms.ndjson line 3"), "{err}");
    }

    /// Publishing refuses a credential whose line would be over
    /// [`MAX_ATOM_LINE`], naming it, so no feed is built that no reader
    /// would accept (#277).
    #[test]
    fn build_refuses_an_atom_line_over_the_limit() {
        let long = signed(&alice(), &format!("https://a.example/{}", "x".repeat(MAX_ATOM_LINE)));
        let short = signed(&alice(), "https://a.example");
        let err = build(&[short, long], &alice(), at()).unwrap_err().to_string();
        assert!(err.contains(&format!("atom 2: it is longer than {MAX_ATOM_LINE} bytes")), "{err}");
    }

    #[test]
    fn did_webvh_owned_feeds_survive_key_rotation() {
        let (first, second) = (alice(), Keypair::from_seed(&[5; 32]));
        let t = |s: &str| s.parse::<Timestamp>().unwrap();
        let (did, log) =
            webvh::create_identity("alice.example", &first, &[], false, t("2026-01-01T00:00:00Z")).unwrap();
        let v1 = Resolved::Log(webvh::verify_log(&did, &log, None, None).unwrap());
        let atom = |target: &str| TrustAtom::new(did.clone(), target).with_value("0.5".parse().unwrap());
        let sign = |target: &str, key: &Keypair, owner: &Resolved, when: &str| {
            did::sign_atom_as(&atom(target), key, owner.document_at(None).unwrap(), t(when)).unwrap()
        };
        let old = sign("https://a.example", &first, &v1, "2026-01-02T00:00:00Z");

        let log = webvh::rotate_identity(&did, &log, &first, &second, None, t("2026-02-01T00:00:00Z")).unwrap();
        let owner = Resolved::Log(webvh::verify_log(&did, &log, None, None).unwrap());
        let new = sign("https://b.example", &second, &owner, "2026-02-02T00:00:00Z");

        // The retired key can no longer sign the index; the current one can, over old and new atoms.
        assert!(build_as(std::slice::from_ref(&old), &first, &owner, t("2026-03-01T00:00:00Z")).is_err());
        let feed = build_as(&[old, new], &second, &owner, t("2026-03-01T00:00:00Z")).unwrap();
        assert_eq!(feed.index["issuer"], did.as_str());
        assert!(feed.index["proof"]["verificationMethod"].as_str().unwrap().starts_with(&did));
        assert_eq!(super::owner(&feed.index).unwrap(), did);
        let verified = verify_with(&feed.index, &feed.atoms, &owner).unwrap();
        assert_eq!((verified.owner.as_str(), verified.records.len()), (did.as_str(), 2));

        // Not a did:key: `verify` asks for the resolved DID; the wrong DID is refused.
        assert!(verify(&feed.index, &feed.atoms).unwrap_err().to_string().contains("resolve it"));
        let other = Resolved::did_key(&alice().did());
        assert!(matches!(verify_with(&feed.index, &feed.atoms, &other), Err(Error::Verification(_))));
        // Before the rotation was published, the index's key was not the owner's yet.
        let err = verify_with(&feed.index, &feed.atoms, &v1).unwrap_err();
        assert!(err.to_string().contains("did not sign"), "{err}");
        // An atom signed with the retired key after the rotation is refused.
        let late = sign("https://c.example", &first, &v1, "2026-02-15T00:00:00Z");
        assert!(build_as(&[late], &second, &owner, t("2026-03-01T00:00:00Z")).is_err());
    }

    #[test]
    fn did_web_issuers_parse_and_unknown_methods_do_not() {
        let mut index = feed().index;
        index["issuer"] = json!("did:web:alice.example");
        index["credentialSubject"]["id"] = json!("did:web:alice.example");
        assert_eq!(owner(&index).unwrap(), "did:web:alice.example");
        for issuer in ["did:plc:abc", "did:web:alice.example#key-1", "did:key:nope"] {
            index["issuer"] = json!(issuer);
            index["credentialSubject"]["id"] = json!(issuer);
            assert!(matches!(owner(&index), Err(Error::InvalidFeed(_))), "{issuer}");
        }
    }

    /// `long` is echoed in `err` only as its first `MAX_ECHO_CHARS`
    /// characters and `…`, so the error stays short (#477).
    fn assert_bounded(err: &str, long: &str) {
        use crate::did::MAX_ECHO_CHARS;
        let cut: String = long.chars().take(MAX_ECHO_CHARS).collect();
        assert!(err.contains(&format!("{cut}…")), "{err}");
        assert!(!err.contains(long), "echoed whole: {} chars", err.len());
        assert!(err.chars().count() < 5 * MAX_ECHO_CHARS, "{} chars", err.chars().count());
    }

    fn long_did(method: &str) -> String {
        format!("did:{method}:{}", "o".repeat(10_000))
    }

    /// `feed()`'s index, its owner set to `issuer` (its proof left stale).
    fn owned_by(issuer: &str) -> Json {
        let mut index = feed().index;
        index["issuer"] = json!(issuer);
        index["credentialSubject"]["id"] = json!(issuer);
        index
    }

    /// A resolved DID whose id is `id`, with Alice's key.
    fn resolved_as(id: &str) -> Resolved {
        let mut doc = DidDocument::for_did_key(&alice().did());
        doc.id = id.to_owned();
        Resolved::Document(Box::new(doc))
    }

    /// The index's `issuer` is read before any signature: a refused one is
    /// echoed cut to the bound (#477).
    #[test]
    fn index_parse_errors_bound_a_long_issuer() {
        let long = long_did("plc");
        let err = owner(&owned_by(&long)).unwrap_err().to_string();
        assert!(err.contains("is not a did:key, did:web or did:webvh"), "{err}");
        assert_bounded(&err, &long);

        let long = format!("did:web:alice.example#{}", "k".repeat(10_000));
        let err = owner(&owned_by(&long)).unwrap_err().to_string();
        assert!(err.contains("is a DID URL, not a DID"), "{err}");
        assert_bounded(&err, &long);

        // A did:key whose parse error quotes it whole.
        let long = format!("did:key:z6Mk#{}", "k".repeat(10_000));
        let err = owner(&owned_by(&long)).unwrap_err().to_string();
        assert!(err.contains("`issuer`: invalid key: `did:key:z6Mk#kkk"), "{err}");
        assert!(!err.contains(&long), "echoed whole: {} chars", err.len());
        assert!(err.chars().count() < 3 * crate::did::MAX_ECHO_CHARS, "{} chars", err.chars().count());

        // An `atomsDigest` whose parse error quotes it whole.
        let long = format!("bafkrei{}", "a".repeat(10_000));
        let mut index = feed().index;
        index["credentialSubject"]["atomsDigest"] = json!(long);
        let err = owner(&index).unwrap_err().to_string();
        assert!(err.contains("`atomsDigest`: "), "{err}");
        assert!(!err.contains(&long), "echoed whole: {} chars", err.len());
        assert!(err.chars().count() < 3 * crate::did::MAX_ECHO_CHARS, "{} chars", err.chars().count());

        // A did:web owner, given to the did:key path.
        let long = long_did("web");
        let err = verify(&owned_by(&long), &feed().atoms).unwrap_err().to_string();
        assert!(err.contains("is not a did:key: resolve it"), "{err}");
        assert_bounded(&err, &long);
    }

    /// An ordinary bad `issuer` or `atomsDigest` is echoed whole with its
    /// reason: only an echo past the bound is cut, never the reason (#477).
    #[test]
    fn index_parse_errors_keep_an_ordinary_input_and_its_reason_whole() {
        let issuer = format!("{}#key-1", alice().did());
        let err = owner(&owned_by(&issuer)).unwrap_err().to_string();
        assert!(err.ends_with(&format!("`issuer`: invalid key: `{issuer}` has an unexpected fragment")), "{err}");

        // A dag-cbor CIDv1 (`bafyrei…`), not the raw codec a feed digest uses.
        let digest = "bafyreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy";
        let mut index = feed().index;
        index["credentialSubject"]["atomsDigest"] = json!(digest);
        let err = owner(&index).unwrap_err().to_string();
        let reason = "is not a CIDv1 (bafkrei…) or SHA2-256 multihash (Qm…)";
        assert!(err.ends_with(&format!("`atomsDigest`: invalid content ID: `{digest}` {reason}")), "{err}");
    }

    /// A long bad `issuer` or `atomsDigest` is cut in the echo only: the
    /// reason after it is kept (#477).
    #[test]
    fn index_parse_errors_keep_the_reason_after_a_cut_echo() {
        let long = format!("did:key:z6Mk#{}", "k".repeat(10_000));
        let err = owner(&owned_by(&long)).unwrap_err().to_string();
        assert!(err.ends_with("…` has an unexpected fragment"), "{err}");
        assert_bounded(&err, &long);

        let long = format!("bafkrei{}", "a".repeat(10_000));
        let mut index = feed().index;
        index["credentialSubject"]["atomsDigest"] = json!(long);
        let err = owner(&index).unwrap_err().to_string();
        assert!(err.ends_with("…` is not a CIDv1 (bafkrei…) or SHA2-256 multihash (Qm…)"), "{err}");
        assert_bounded(&err, &long);
    }

    /// A property the v1 profile does not allow is named, cut to the bound:
    /// its name is the feed's own text (#477).
    #[test]
    fn an_unknown_property_is_named_cut_to_the_bound() {
        let long = "p".repeat(10_000);
        for subject in [false, true] {
            let mut index = feed().index;
            let object = if subject { &mut index["credentialSubject"] } else { &mut index };
            object[long.as_str()] = json!(1);
            let err = owner(&index).unwrap_err().to_string();
            assert!(err.contains("is not allowed in"), "{err}");
            assert_bounded(&err, &long);
        }
    }

    /// An index owned by someone other than the DID given names both, each
    /// cut to the bound (#477).
    #[test]
    fn an_owner_mismatch_error_is_bounded() {
        let long = long_did("web");
        let err =
            verify_with(&owned_by(&long), &feed().atoms, &Resolved::did_key(&alice().did())).unwrap_err().to_string();
        assert!(err.contains(&format!("but the DID given is `{}`", alice().did().as_str())), "{err}");
        assert_bounded(&err, &long);

        let err = verify_with(&feed().index, &feed().atoms, &resolved_as(&long)).unwrap_err().to_string();
        assert!(err.contains(&format!("is owned by `{}`", alice().did().as_str())), "{err}");
        assert_bounded(&err, &long);
    }

    /// An index whose proof does not check out names its owner, cut to the
    /// bound (#477).
    #[test]
    fn an_unsigned_by_owner_error_is_bounded() {
        let long = long_did("web");
        let err = verify_with(&owned_by(&long), &feed().atoms, &resolved_as(&long)).unwrap_err();
        assert!(matches!(err, Error::Verification(_)), "{err}");
        let err = err.to_string();
        assert!(err.contains("did not sign it"), "{err}");
        assert_bounded(&err, &long);
    }

    /// Signing an index as a DID other than its owner names both, each cut
    /// to the bound (#477).
    #[test]
    fn sign_index_as_bounds_both_owners() {
        let long = long_did("web");
        let mut index = verify(&feed().index, &feed().atoms).unwrap().index;
        let err = sign_index_as(&index, &alice(), &resolved_as(&long)).unwrap_err().to_string();
        assert!(err.contains(&format!("the index belongs to `{}`", alice().did().as_str())), "{err}");
        assert_bounded(&err, &long);

        index.owner.clone_from(&long);
        let err = sign_index(&index, &alice()).unwrap_err().to_string();
        assert!(err.ends_with(&format!("not `{}`", alice().did().as_str())), "{err}");
        assert_bounded(&err, &long);
    }

    /// An atom issued by someone other than the feed's owner names both,
    /// each cut to the bound (#477).
    #[test]
    fn a_foreign_atom_error_is_bounded() {
        let long = long_did("web");
        let mut atom = signed(&alice(), "https://a.example");
        atom["issuer"] = json!(long);
        let err = build(&[atom], &alice(), at()).unwrap_err().to_string();
        assert!(err.contains(&format!("not the feed owner `{}`", alice().did().as_str())), "{err}");
        assert_bounded(&err, &long);

        let err = build_as(&[signed(&alice(), "https://a.example")], &alice(), &resolved_as(&long), at())
            .unwrap_err()
            .to_string();
        assert!(err.contains(&format!("issued by `{}`", alice().did().as_str())), "{err}");
        assert_bounded(&err, &long);
    }

    /// A duplicate key in an atoms line is named cut to the bound, by
    /// `crate::json` itself (#477).
    #[test]
    fn a_long_duplicate_key_in_an_atoms_line_is_cut() {
        let long = "k".repeat(10_000);
        let atoms = feed().atoms.replacen('{', &format!(r#"{{"{long}":1,"{long}":2,"#), 1);
        let index =
            resigned(&alice(), |doc| doc["credentialSubject"]["atomsDigest"] = json!(digest(&atoms).to_string()));
        let err = verify(&index, &atoms).unwrap_err().to_string();
        assert!(err.contains("atoms.ndjson line 1") && err.contains("duplicate key `kkk"), "{err}");
        assert_bounded(&err, &long);
    }

    /// A long `did:key` issuer whose parse error quotes only its multibase
    /// (`z…`, without `did:key:`): the error is cut to the bound as a whole,
    /// not echoed in full (#477).
    #[test]
    fn index_parse_errors_bound_a_did_key_whose_error_quotes_part_of_it() {
        let multibase = format!("z{}", "o".repeat(10_000));
        let long = format!("did:key:{multibase}");
        let whole = long.parse::<Did>().unwrap_err().to_string();
        assert!(whole.contains(&format!("`{multibase}`")) && !whole.contains(&long), "{whole}");
        let err = owner(&owned_by(&long)).unwrap_err().to_string();
        assert!(err.contains("`issuer`: "), "{err}");
        assert!(!err.contains(&multibase), "echoed whole: {} chars", err.len());
        assert_bounded(&err, &whole);
    }
}
