//! Decentralized identifiers: DID documents, and the DID methods Trust Graph
//! supports.
//!
//! | Method | Use it for | Resolution |
//! |---|---|---|
//! | `did:key` | The default: one key, offline, no setup | Pure: the DID *is* the key ([`DidDocument::for_did_key`]) |
//! | `did:webvh` | Key rotation, and organizations signing with their own domain | A hash-chained log (`did.jsonl`) verified here, purely ([`webvh`]) |
//! | `did:web` | Organizations that already publish a `did.json` | A document fetched from the domain ([`web`]) |
//!
//! Like the rest of the core, nothing here does I/O. For `did:web` and
//! `did:webvh`, the caller fetches the bytes (the URL comes from
//! [`web::document_url`]) and passes them in; this module verifies them.
//! Verification of a signed credential against a resolved document is
//! [`verify_atom_with`]; signing as a DID other than `did:key` is
//! [`sign_atom_as`]. [`sign_as`] and [`verify_with`] do the same for any
//! signed document (such as a feed index), and [`Resolved`] holds what the
//! caller resolved: one document, or a verified `did:webvh` history.
//!
//! Documents follow [DID 1.1](https://www.w3.org/TR/did-1.1/) and
//! [Controlled Identifiers 1.0](https://www.w3.org/TR/cid-1.0/): keys are
//! `Multikey` verification methods with a `publicKeyMultibase`, and the keys
//! that may sign credentials are listed under `assertionMethod`.

mod proof;
pub mod web;
pub mod webvh;

use std::borrow::Cow;
use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

pub(crate) use proof::verify_atom_with_keys;
pub use proof::{proof_created, sign_as, sign_atom_as, verify_atom_with, verify_with};

use crate::{Did, Error, PublicKey, Result};

/// The DID v1 JSON-LD context.
pub const DID_CONTEXT: &str = "https://www.w3.org/ns/did/v1";
/// The Multikey JSON-LD context (Controlled Identifiers 1.0).
pub const MULTIKEY_CONTEXT: &str = "https://w3id.org/security/multikey/v1";
/// The verification method type for keys in DID documents.
pub const MULTIKEY: &str = "Multikey";

/// The most characters of an input an error message repeats (#431).
pub(crate) const MAX_ECHO_CHARS: usize = 100;

/// `s` for an error message: whole if it has at most [`MAX_ECHO_CHARS`]
/// characters, else its first [`MAX_ECHO_CHARS`] and `…`. So an input of
/// any length gives an error of bounded length (#431, #446).
pub(crate) fn bounded(s: &str) -> Cow<'_, str> {
    match s.char_indices().nth(MAX_ECHO_CHARS) {
        None => Cow::Borrowed(s),
        Some((end, _)) => Cow::Owned(format!("{}…", &s[..end])),
    }
}

/// The DID methods this crate knows about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Method {
    /// `did:key`: self-certifying, resolved without any network access.
    Key,
    /// `did:web`: a DID document hosted on a web domain.
    Web,
    /// `did:webvh`: `did:web` with a verifiable history (DIF did:webvh v1.0).
    WebVh,
    /// Any other method (such as `did:plc`): accepted as an identifier, but
    /// not resolved here.
    Other,
}

impl Method {
    /// The method of `did` (a DID or DID URL).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDid`] if `did` is not of the form
    /// `did:<method>:<id>`, or holds a control character (which no DID or
    /// DID URL may; one from a remote host could rewrite the terminal it is
    /// printed on, #277).
    pub fn of(did: &str) -> Result<Self> {
        if did.chars().any(char::is_control) {
            return Err(Error::InvalidDid(format!("{:?} is not a DID: it holds a control character", bounded(did))));
        }
        let (did, _) = split_did_url(did);
        let mut parts = did.splitn(3, ':');
        let (Some("did"), Some(name), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(Error::InvalidDid(format!("`{}` is not a DID", bounded(did))));
        };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) || id.is_empty() {
            return Err(Error::InvalidDid(format!("`{}` is not a DID", bounded(did))));
        }
        Ok(match name {
            "key" => Self::Key,
            "web" => Self::Web,
            "webvh" => Self::WebVh,
            _ => Self::Other,
        })
    }
}

/// Splits a DID URL into the DID and the rest (path, query and fragment,
/// starting with `/`, `?` or `#`; empty if there are none).
#[must_use]
pub fn split_did_url(url: &str) -> (&str, &str) {
    url.find(['/', '?', '#']).map_or((url, ""), |at| url.split_at(at))
}

/// A verification method: a public key in a DID document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationMethod {
    /// The method's ID: a DID URL, or a fragment (`#key-1`) relative to the
    /// document's `id`.
    pub id: String,
    /// The key type. Trust Graph uses `Multikey`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The DID that controls the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller: Option<String>,
    /// The public key, multibase-encoded (`z6Mk…` for Ed25519).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key_multibase: Option<String>,
    /// Any other properties, preserved as they are.
    #[serde(flatten)]
    pub extra: Map<String, Json>,
}

impl VerificationMethod {
    /// A `Multikey` verification method for an Ed25519 key.
    #[must_use]
    pub fn multikey(id: impl Into<String>, controller: impl Into<String>, key: &PublicKey) -> Self {
        Self {
            id: id.into(),
            kind: MULTIKEY.into(),
            controller: Some(controller.into()),
            public_key_multibase: Some(key.to_multibase()),
            extra: Map::new(),
        }
    }

    /// The method's Ed25519 public key.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidKey`] unless this is a `Multikey` (or the
    /// older `Ed25519VerificationKey2020`) with an Ed25519 `publicKeyMultibase`.
    pub fn public_key(&self) -> Result<PublicKey> {
        if self.kind != MULTIKEY && self.kind != "Ed25519VerificationKey2020" {
            return Err(Error::InvalidKey(format!(
                "verification method `{}` has unsupported type `{}`",
                bounded(&self.id),
                bounded(&self.kind)
            )));
        }
        let multibase = self.public_key_multibase.as_deref().ok_or_else(|| {
            Error::InvalidKey(format!("verification method `{}` has no publicKeyMultibase", bounded(&self.id)))
        })?;
        ed25519_multikey(multibase)
    }
}

/// The longest string [`ed25519_multikey`] decodes. An Ed25519 Multikey,
/// `z` and the base58btc of 34 bytes, is 48 characters; the rest is margin.
const MAX_MULTIKEY_LEN: usize = 64;

/// [`PublicKey::from_multibase`] on a key read from a DID document or log,
/// after refusing one too long to be an Ed25519 Multikey: base58 decoding
/// is quadratic in its input (#421).
pub(crate) fn ed25519_multikey(multibase: &str) -> Result<PublicKey> {
    if multibase.len() > MAX_MULTIKEY_LEN {
        return Err(Error::InvalidKey(format!(
            "a multibase key of {} bytes is longer than an Ed25519 Multikey",
            multibase.len()
        )));
    }
    PublicKey::from_multibase(multibase)
}

/// A `did:key` read from a DID log (a did:webvh witness id), parsed after
/// refusing one too long to hold an Ed25519 Multikey: parsing it decodes
/// the key, and base58 decoding is quadratic in its input (#421).
pub(crate) fn ed25519_did_key(id: &str) -> Result<Did> {
    const DID_KEY: &str = "did:key:";
    if id.len() > DID_KEY.len() + MAX_MULTIKEY_LEN {
        return Err(Error::InvalidKey(format!("a did:key of {} bytes is longer than an Ed25519 did:key", id.len())));
    }
    id.parse()
}

/// An entry in a verification relationship such as `assertionMethod`: a
/// reference to a verification method, or one embedded in place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Relationship {
    /// A reference (DID URL or `#fragment`) to a method in `verificationMethod`.
    Reference(String),
    /// A verification method defined in place.
    Embedded(VerificationMethod),
}

/// A DID document: the keys and services of a DID subject.
///
/// Only the parts Trust Graph uses are typed; everything else is kept in
/// [`DidDocument::extra`] and survives a round trip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DidDocument {
    /// The JSON-LD context(s).
    #[serde(rename = "@context", default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Json>,
    /// The DID this document describes.
    pub id: String,
    /// Other identifiers for the same subject. Only count those that link
    /// back (Controlled Identifiers 1.0, §2.1.3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_known_as: Vec<String>,
    /// Keys.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verification_method: Vec<VerificationMethod>,
    /// Keys that may authenticate as the subject.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authentication: Vec<Relationship>,
    /// Keys that may sign credentials (such as Trust Atoms) as the subject.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assertion_method: Vec<Relationship>,
    /// Services.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service: Vec<Json>,
    /// Every other property (`controller`, `capabilityInvocation`, …).
    #[serde(flatten)]
    pub extra: Map<String, Json>,
}

impl DidDocument {
    /// Parses a DID document.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidDid`] if `json` is not a DID document.
    pub fn from_json(json: &Json) -> Result<Self> {
        let doc: Self = serde_json::from_value(json.clone())
            .map_err(|e| Error::InvalidDid(format!("not a DID document: {}", bounded(&e.to_string()))))?;
        Method::of(&doc.id)?;
        if !split_did_url(&doc.id).1.is_empty() {
            return Err(Error::InvalidDid(format!("document id `{}` is a DID URL, not a DID", bounded(&doc.id))));
        }
        Ok(doc)
    }

    /// The document as JSON.
    ///
    /// # Panics
    ///
    /// Never: a `DidDocument` always serializes.
    #[must_use]
    pub fn to_json(&self) -> Json {
        serde_json::to_value(self).expect("DID documents serialize")
    }

    /// The DID document of a `did:key`, built from the key itself (did:key
    /// v0.9, with a `Multikey` verification method).
    #[must_use]
    pub fn for_did_key(did: &Did) -> Self {
        let id = did.verification_method();
        let reference = || vec![Relationship::Reference(id.clone())];
        let mut extra = Map::new();
        extra.insert("capabilityInvocation".into(), Json::from(vec![id.clone()]));
        extra.insert("capabilityDelegation".into(), Json::from(vec![id.clone()]));
        Self {
            context: Some(Json::from(vec![DID_CONTEXT, MULTIKEY_CONTEXT])),
            id: did.to_string(),
            also_known_as: Vec::new(),
            verification_method: vec![VerificationMethod::multikey(id.clone(), did.as_str(), &did.public_key())],
            authentication: reference(),
            assertion_method: reference(),
            service: Vec::new(),
            extra,
        }
    }

    /// Makes a relative reference (`#key-1`) absolute, against this
    /// document's `id`.
    #[must_use]
    pub fn absolute(&self, reference: &str) -> String {
        if reference.starts_with('#') { format!("{}{reference}", self.id) } else { reference.to_owned() }
    }

    /// The key [`KeyPositions`] files `reference` under: the fragment of a
    /// reference into this document (`#key-1` and `<id>#key-1` alike), or
    /// the reference itself. Two references get the same key exactly when
    /// [`DidDocument::absolute`] makes them equal, and the key is a slice of
    /// the reference, so indexing never copies the document `id` (#441).
    fn index_key<'r>(&self, reference: &'r str) -> &'r str {
        match reference.strip_prefix(self.id.as_str()) {
            Some(fragment) if fragment.starts_with('#') => fragment,
            _ => reference,
        }
    }

    /// [`DidDocument::absolute`] of `reference`, [`bounded`] for an error
    /// message, built from at most [`MAX_ECHO_CHARS`] characters of the
    /// document `id`: never a copy of the whole `id` (#464).
    fn echo<'r>(&self, reference: &'r str) -> Cow<'r, str> {
        if !reference.starts_with('#') {
            return bounded(reference);
        }
        let mut chars = self.id.chars().chain(reference.chars());
        let mut echo: String = chars.by_ref().take(MAX_ECHO_CHARS).collect();
        if chars.next().is_some() {
            echo.push('…');
        }
        Cow::Owned(echo)
    }

    /// The verification method with this ID (absolute or relative).
    #[must_use]
    pub fn verification_method(&self, id: &str) -> Option<&VerificationMethod> {
        let id = self.absolute(id);
        self.verification_method.iter().find(|m| self.absolute(&m.id) == id)
    }

    /// The key that verification method `id` (a DID URL) may use to sign
    /// credentials: it must belong to this document and be listed under
    /// `assertionMethod`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Verification`] if `id` is not an assertion method of
    /// this document, or [`Error::InvalidKey`] if its key is unusable.
    pub fn assertion_key(&self, id: &str) -> Result<PublicKey> {
        self.assertion_keys().get(id)
    }

    /// The (absolute) ID of the assertion method that holds `key`, if any:
    /// the `verificationMethod` to put in a proof signed with that key.
    #[must_use]
    pub fn assertion_method_for(&self, key: &PublicKey) -> Option<String> {
        let keys = self.assertion_keys();
        let ids = self.assertion_method.iter().map(|r| match r {
            Relationship::Reference(r) => self.absolute(r),
            Relationship::Embedded(m) => self.absolute(&m.id),
        });
        ids.into_iter().find(|id| keys.get(id).is_ok_and(|k| k == *key))
    }

    /// This document's assertion methods, indexed by
    /// [`DidDocument::index_key`] (one key per ID [`DidDocument::absolute`]
    /// tells apart), so that checking many signatures against it costs one
    /// lookup each rather than a scan of `assertionMethod` and
    /// `verificationMethod` (#352, #441).
    pub(crate) fn assertion_keys(&self) -> AssertionKeys<'_> {
        AssertionKeys::new(self)
    }
}

/// The assertion methods of one [`DidDocument`], indexed by
/// [`DidDocument::index_key`] (a slice of each reference, never a copy of
/// the document `id`, #441): what [`DidDocument::assertion_key`] answers
/// from, built once per document (or once per verification, for many
/// signatures) instead of once per signature (#352).
///
/// It borrows the document, so the document cannot change while the index
/// exists and the two never disagree. Its positions are borrowed too when
/// it comes from an [`IndexedDocument`], which keeps them (#361).
#[derive(Debug)]
pub(crate) struct AssertionKeys<'a> {
    document: &'a DidDocument,
    positions: Cow<'a, KeyPositions>,
}

/// Where each ID first appears in a document's key lists (two references
/// are one ID when [`DidDocument::absolute`] makes them equal): the entry a
/// scan in document order would find.
///
/// Each ID is filed under [`DidDocument::index_key`], never under its
/// absolute form: the index then holds no more bytes than the references
/// themselves, however long the document `id` is (#441).
#[derive(Debug, Clone)]
struct KeyPositions {
    /// Each ID in `assertionMethod`, and the position of the first entry
    /// with it.
    listed: BTreeMap<String, usize>,
    /// Each ID in `verificationMethod`, and the position of the first
    /// method with it.
    defined: BTreeMap<String, usize>,
    /// Whether the document `id` is a DID with no path, query or fragment:
    /// then, and only then, a fragment `#k` made absolute against it names
    /// a key of this document. Found once per index, so a lookup of `#k`
    /// reads none of the `id` (#464).
    bare_id: bool,
}

impl KeyPositions {
    fn new(document: &DidDocument) -> Self {
        let mut listed = BTreeMap::new();
        for (n, relationship) in document.assertion_method.iter().enumerate() {
            let id = match relationship {
                Relationship::Reference(r) => r,
                Relationship::Embedded(method) => &method.id,
            };
            Self::file(&mut listed, document.index_key(id), n);
        }
        let mut defined = BTreeMap::new();
        for (n, method) in document.verification_method.iter().enumerate() {
            Self::file(&mut defined, document.index_key(&method.id), n);
        }
        Self { listed, defined, bare_id: split_did_url(&document.id).1.is_empty() }
    }

    /// Files `key` at position `n` unless an earlier entry has it, copying
    /// the key only when it is new.
    fn file(map: &mut BTreeMap<String, usize>, key: &str, n: usize) {
        if !map.contains_key(key) {
            map.insert(key.to_owned(), n);
        }
    }
}

impl<'a> AssertionKeys<'a> {
    fn new(document: &'a DidDocument) -> Self {
        Self { document, positions: Cow::Owned(KeyPositions::new(document)) }
    }

    /// The document indexed.
    pub(crate) fn document(&self) -> &'a DidDocument {
        self.document
    }

    /// As [`DidDocument::assertion_key`]: the key that verification method
    /// `id` may sign credentials with.
    ///
    /// # Errors
    ///
    /// As [`DidDocument::assertion_key`].
    pub(crate) fn get(&self, id: &str) -> Result<PublicKey> {
        let doc = self.document;
        // Decided by slice, as if `id` were made absolute but without
        // making it so: `DidDocument::absolute` copied the whole (foreign)
        // document `id` per signature, before the signature was checked
        // (#464). `{doc.id}#k` splits at that `#` exactly when the document
        // `id` has no path, query or fragment of its own, and its index key
        // is `#k`.
        let (member, key) = if id.starts_with('#') {
            (self.positions.bare_id, id)
        } else {
            (split_did_url(id).0 == doc.id, doc.index_key(id))
        };
        if !member {
            return Err(Error::Verification(format!("`{}` is not a key of `{}`", doc.echo(id), bounded(&doc.id))));
        }
        // The positions were taken from this very document, which cannot
        // have changed since: each one is in range.
        let listed = self.positions.listed.get(key).and_then(|&n| doc.assertion_method.get(n));
        match listed {
            Some(Relationship::Reference(_)) => self
                .positions
                .defined
                .get(key)
                .and_then(|&n| doc.verification_method.get(n))
                .ok_or_else(|| {
                    Error::InvalidDid(format!("`{}` is listed but not defined in the DID document", doc.echo(id)))
                })?
                .public_key(),
            Some(Relationship::Embedded(method)) => method.public_key(),
            None => Err(Error::Verification(format!(
                "`{}` is not an assertionMethod of `{}`",
                doc.echo(id),
                bounded(&doc.id)
            ))),
        }
    }
}

/// A DID document with its assertion methods indexed by ID, kept for
/// checking many signatures against it: each costs one lookup, however
/// many keys the document lists (#361).
///
/// [`DidDocument::assertion_key`], [`verify_atom_with`] and
/// [`jose::verify_with`](crate::jose::verify_with) index the document anew
/// on every call. A caller that checks a stream of signatures by one issuer
/// keeps one of these per document instead (the `trust` CLI keeps one per
/// resolved issuer), and checks with [`IndexedDocument::verify_atom`] or
/// [`jose::verify_indexed`](crate::jose::verify_indexed): the same checks,
/// with the same results and errors.
///
/// It owns its copy of the document, which cannot be changed, so the index
/// and the document never disagree.
#[derive(Debug, Clone)]
pub struct IndexedDocument {
    document: DidDocument,
    positions: KeyPositions,
}

impl IndexedDocument {
    /// Indexes `document`. Costs time in proportion to its key lists, once.
    #[must_use]
    pub fn new(document: DidDocument) -> Self {
        let positions = KeyPositions::new(&document);
        Self { document, positions }
    }

    /// The document indexed.
    #[must_use]
    pub fn document(&self) -> &DidDocument {
        &self.document
    }

    /// As [`DidDocument::assertion_key`], from the index.
    ///
    /// # Errors
    ///
    /// As [`DidDocument::assertion_key`].
    pub fn assertion_key(&self, id: &str) -> Result<PublicKey> {
        self.keys().get(id)
    }

    /// As [`verify_atom_with`] against this document: verifies a signed
    /// Trust Atom credential, and returns the atom.
    ///
    /// # Errors
    ///
    /// As [`verify_atom_with`].
    pub fn verify_atom(&self, secured: &Json) -> Result<crate::TrustAtom> {
        verify_atom_with_keys(secured, &self.keys())
    }

    /// The index, as the verification code reads it.
    pub(crate) fn keys(&self) -> AssertionKeys<'_> {
        AssertionKeys { document: &self.document, positions: Cow::Borrowed(&self.positions) }
    }
}

/// A DID, resolved by the caller: what signatures by that DID are checked
/// against.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolved {
    /// `did:key` or `did:web`: one document.
    Document(Box<DidDocument>),
    /// `did:webvh`: the whole verified history.
    Log(webvh::DidLog),
}

impl Resolved {
    /// A `did:key`, resolved without any I/O.
    #[must_use]
    pub fn did_key(did: &Did) -> Self {
        Self::Document(Box::new(DidDocument::for_did_key(did)))
    }

    /// The DID.
    #[must_use]
    pub fn did(&self) -> &str {
        match self {
            Self::Document(doc) => &doc.id,
            Self::Log(log) => &log.did,
        }
    }

    /// The document in force at `at` (`None`: the latest). Only a
    /// `did:webvh` has a history; a single document is in force at any time.
    ///
    /// # Errors
    ///
    /// Fails for a `did:webvh` that did not exist, or was deactivated, at
    /// that time.
    ///
    /// The document is borrowed, never copied or parsed again (#343). Each
    /// signature checked against it still looks its key up in the
    /// document: one call to [`DidDocument::assertion_key`] (or
    /// [`verify_atom_with`]) costs time in proportion to the document's key
    /// lists. Feed verification checks a whole feed's atoms against one
    /// index of each document, so there each atom costs one lookup however
    /// many keys the document lists (#352).
    pub fn document_at(&self, at: Option<Timestamp>) -> Result<&DidDocument> {
        match self {
            Self::Document(doc) => Ok(doc),
            Self::Log(log) => log.document_at(at),
        }
    }

    /// The document to check `secured`'s proof against: the one in force
    /// when it was signed (its proof's `created`), so signatures made before
    /// a `did:webvh` key rotation stay valid.
    ///
    /// # Errors
    ///
    /// As [`Resolved::document_at`].
    pub fn document_for(&self, secured: &Json) -> Result<&DidDocument> {
        self.document_at(proof_created(secured))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Keypair;
    use serde_json::json;

    #[test]
    fn methods() {
        assert_eq!(Method::of("did:key:z6Mk").unwrap(), Method::Key);
        assert_eq!(Method::of("did:web:example.com#key-1").unwrap(), Method::Web);
        assert_eq!(Method::of("did:webvh:Qm:example.com").unwrap(), Method::WebVh);
        assert_eq!(Method::of("did:plc:abc").unwrap(), Method::Other);
        for bad in ["", "did", "did:web", "did:web:", "did:Web:x", "https://example.com", "did::x"] {
            assert!(Method::of(bad).is_err(), "{bad}");
        }
        assert_eq!(split_did_url("did:web:a.example:x#k"), ("did:web:a.example:x", "#k"));
        assert_eq!(split_did_url("did:web:a.example/p?q"), ("did:web:a.example", "/p?q"));
        assert_eq!(split_did_url("did:web:a.example"), ("did:web:a.example", ""));
    }

    #[test]
    fn did_key_document() {
        let did = Keypair::from_seed(&[1; 32]).did();
        let doc = DidDocument::for_did_key(&did);
        let vm = did.verification_method();
        assert_eq!(doc.assertion_key(&vm).unwrap(), did.public_key());
        assert_eq!(doc.assertion_method_for(&did.public_key()), Some(vm.clone()));
        let json = doc.to_json();
        assert_eq!(json["verificationMethod"][0]["type"], "Multikey");
        assert_eq!(json["assertionMethod"], json!([vm]));
        assert_eq!(json["capabilityInvocation"], json!([vm]));
        assert_eq!(DidDocument::from_json(&json).unwrap(), doc);
    }

    #[test]
    fn assertion_keys_must_be_listed_and_belong_to_the_document() {
        let key = Keypair::from_seed(&[2; 32]).public();
        let mut doc = DidDocument::from_json(&json!({
            "id": "did:web:example.com",
            "verificationMethod": [
                { "id": "#auth", "type": "Multikey", "publicKeyMultibase": key.to_multibase() },
                { "id": "did:web:example.com#sign", "type": "Multikey", "publicKeyMultibase": key.to_multibase() }
            ],
            "authentication": ["#auth"],
            "assertionMethod": ["#sign", { "id": "#embedded", "type": "Multikey", "publicKeyMultibase": key.to_multibase() }],
            "custom": true
        }))
        .unwrap();
        assert_eq!(doc.extra["custom"], true);
        assert!(doc.assertion_key("did:web:example.com#sign").is_ok());
        assert!(doc.assertion_key("#embedded").is_ok());
        assert!(doc.assertion_key("did:web:example.com#auth").is_err(), "authentication only");
        assert!(doc.assertion_key("did:web:other.example#sign").is_err(), "another DID");
        assert_eq!(doc.assertion_method_for(&key).as_deref(), Some("did:web:example.com#sign"));
        assert_eq!(doc.assertion_method_for(&Keypair::from_seed(&[3; 32]).public()), None);

        doc.assertion_method.push(Relationship::Reference("#missing".into()));
        assert!(doc.assertion_key("#missing").is_err());
        doc.verification_method[1].kind = "JsonWebKey".into();
        assert!(doc.assertion_key("#sign").is_err(), "unsupported key type");
    }

    #[test]
    fn rejects_non_documents() {
        assert!(DidDocument::from_json(&json!({})).is_err());
        assert!(DidDocument::from_json(&json!({ "id": "https://example.com" })).is_err());
        assert!(DidDocument::from_json(&json!({ "id": "did:web:example.com#x" })).is_err());
        assert!(DidDocument::from_json(&json!({ "id": "did:web:example.com", "assertionMethod": 5 })).is_err());
    }

    /// A DID from a remote host (a feed's `issuer`, a `did.json` `id`) with
    /// a control character is refused, and the error shows it escaped (#277).
    #[test]
    fn a_did_with_a_control_character_is_refused() {
        for bad in ["did:web:\u{1b}]0;owned\u{7}example.com", "did:key:z6Mk\r", "did:web:a.example#\u{9b}31m"] {
            let err = Method::of(bad).unwrap_err().to_string();
            assert!(err.contains("control character"), "{err}");
            assert!(!err.chars().any(char::is_control), "{err:?}");
        }
        assert!(DidDocument::from_json(&json!({ "id": "did:web:example.com\u{1b}[2K" })).is_err());
    }

    /// `assertion_key` as it was before the index (#352): a scan of
    /// `assertionMethod`, then of `verificationMethod`, in document order.
    fn scanned_assertion_key(doc: &DidDocument, id: &str) -> Result<PublicKey> {
        let id = doc.absolute(id);
        if split_did_url(&id).0 != doc.id {
            return Err(Error::Verification(format!("`{id}` is not a key of `{}`", doc.id)));
        }
        for relationship in &doc.assertion_method {
            match relationship {
                Relationship::Reference(r) if doc.absolute(r) == id => {
                    return doc
                        .verification_method(&id)
                        .ok_or_else(|| {
                            Error::InvalidDid(format!("`{id}` is listed but not defined in the DID document"))
                        })?
                        .public_key();
                }
                Relationship::Embedded(method) if doc.absolute(&method.id) == id => return method.public_key(),
                _ => {}
            }
        }
        Err(Error::Verification(format!("`{id}` is not an assertionMethod of `{}`", doc.id)))
    }

    /// The index answers exactly as the scan did, error kind and message
    /// included, wherever IDs repeat, are relative or absolute, are listed
    /// but not defined, or are embedded and referenced under one ID (#352).
    #[test]
    fn indexed_assertion_keys_answer_as_the_scan_did() {
        let mb = |seed: u8| Keypair::from_seed(&[seed; 32]).public().to_multibase();
        let doc = DidDocument::from_json(&json!({
            "id": "did:web:example.com",
            "verificationMethod": [
                { "id": "#ref", "type": "Multikey", "publicKeyMultibase": mb(1) },
                { "id": "did:web:example.com#ref", "type": "Multikey", "publicKeyMultibase": mb(2) },
                { "id": "#both", "type": "Multikey", "publicKeyMultibase": mb(3) },
                { "id": "#jwk", "type": "JsonWebKey" },
                { "id": "#nokey", "type": "Multikey" },
                { "id": "#auth", "type": "Multikey", "publicKeyMultibase": mb(4) },
                { "id": "did:web:other.example#ref", "type": "Multikey", "publicKeyMultibase": mb(5) }
            ],
            "authentication": ["#auth"],
            "assertionMethod": [
                "did:web:example.com#ref",
                "#ref",
                { "id": "#emb", "type": "Multikey", "publicKeyMultibase": mb(6) },
                { "id": "did:web:example.com#emb", "type": "Multikey", "publicKeyMultibase": mb(7) },
                "#both",
                { "id": "#both", "type": "Multikey", "publicKeyMultibase": mb(8) },
                { "id": "#emb-first", "type": "Multikey", "publicKeyMultibase": mb(9) },
                "#emb-first",
                "#missing",
                "#jwk",
                "#nokey",
                { "id": "#bad-embedded", "type": "Multikey", "publicKeyMultibase": "zNotAKey" },
                "did:web:other.example#ref"
            ]
        }))
        .unwrap();
        let ids = [
            "#ref",
            "did:web:example.com#ref",
            "#emb",
            "did:web:example.com#emb",
            "#both",
            "#emb-first",
            "#missing",
            "#jwk",
            "#nokey",
            "#bad-embedded",
            "#auth",
            "#absent",
            "did:web:other.example#ref",
            "did:web:example.com",
            "did:web:example.com/path#ref",
            "did:web:example.comx#ref",
            "ref",
            "",
            "#",
        ];
        let keys = doc.assertion_keys();
        let kept = IndexedDocument::new(doc.clone());
        for id in ids {
            // An index kept between calls answers as the scan did too (#361).
            assert_eq!(
                format!("{:?}", kept.assertion_key(id)),
                format!("{:?}", scanned_assertion_key(&doc, id)),
                "{id}"
            );
            let (indexed, scanned) = (keys.get(id), scanned_assertion_key(&doc, id));
            match (&indexed, &scanned) {
                (Ok(a), Ok(b)) => assert_eq!(a, b, "{id}"),
                (Err(a), Err(b)) => {
                    assert_eq!(std::mem::discriminant(a), std::mem::discriminant(b), "{id}: {a} / {b}");
                    assert_eq!(a.to_string(), b.to_string(), "{id}");
                }
                _ => panic!("{id}: indexed {indexed:?}, scanned {scanned:?}"),
            }
            assert_eq!(doc.assertion_key(id).ok(), scanned.ok(), "{id}");
        }
        // First entry wins, as in the scan: the reference to `#both` (key 3),
        // the first `#emb` (key 6), the embedded `#emb-first` (key 9).
        assert_eq!(keys.get("#both").unwrap().to_multibase(), mb(3));
        assert_eq!(keys.get("#emb").unwrap().to_multibase(), mb(6));
        assert_eq!(keys.get("#emb-first").unwrap().to_multibase(), mb(9));
        assert_eq!(keys.get("#ref").unwrap().to_multibase(), mb(1));
        assert!(matches!(keys.get("#missing"), Err(Error::InvalidDid(_))));
        assert!(matches!(keys.get("#absent"), Err(Error::Verification(_))));
        assert!(matches!(keys.get("did:web:other.example#ref"), Err(Error::Verification(_))));
        assert!(matches!(keys.get("#jwk"), Err(Error::InvalidKey(_))));
        assert_eq!(
            doc.assertion_method_for(&Keypair::from_seed(&[1; 32]).public()).as_deref(),
            Some("did:web:example.com#ref")
        );
        assert_eq!(doc.assertion_method_for(&Keypair::from_seed(&[2; 32]).public()), None, "shadowed by #ref");
        assert_eq!(
            doc.assertion_method_for(&Keypair::from_seed(&[9; 32]).public()).as_deref(),
            Some("did:web:example.com#emb-first")
        );
    }

    /// The key index holds no copy of the document `id` per reference: its
    /// keys add up to no more bytes than the references they index, however
    /// long the `id` (#441). Keyed by absolute ID, a 4 KB `id` with 2,000
    /// references made 16 MB of keys.
    #[test]
    fn the_key_index_does_not_copy_the_document_id_per_reference() {
        let id = format!("did:web:{}", "a".repeat(4096));
        let key = Keypair::from_seed(&[1; 32]).public();
        let mut doc = DidDocument::for_did_key(&Keypair::from_seed(&[1; 32]).did());
        doc.id.clone_from(&id);
        doc.verification_method =
            (0..1000).map(|n| VerificationMethod::multikey(format!("#k{n}"), &id, &key)).collect();
        doc.verification_method
            .extend((1000..2000).map(|n| VerificationMethod::multikey(format!("{id}#k{n}"), &id, &key)));
        doc.assertion_method = doc.verification_method.iter().map(|m| Relationship::Reference(m.id.clone())).collect();
        // Every reference appears twice: once defined, once listed.
        let references: usize = doc.verification_method.iter().map(|m| m.id.len()).sum::<usize>() * 2;
        let positions = KeyPositions::new(&doc);
        let keys: usize = positions.listed.keys().chain(positions.defined.keys()).map(String::len).sum();
        assert_eq!(positions.listed.len(), 2000);
        assert_eq!(positions.defined.len(), 2000);
        assert!(keys <= references, "{keys} bytes of keys for {references} bytes of references");
        for n in [0, 999, 1000, 1999] {
            assert_eq!(doc.assertion_key(&format!("#k{n}")).unwrap(), key, "#k{n}");
            assert_eq!(doc.assertion_key(&format!("{id}#k{n}")).unwrap(), key, "{id}#k{n}");
        }
    }

    /// Keyed without the `id`, the index still tells apart every reference
    /// the absolute IDs told apart, and matches every pair they matched: it
    /// answers as the scan did for IDs that share the document `id` as a
    /// prefix but are not fragments of it (#441).
    #[test]
    fn the_key_index_answers_as_the_scan_did_for_prefixes_of_the_id() {
        let mb = |seed: u8| Keypair::from_seed(&[seed; 32]).public().to_multibase();
        let doc = DidDocument::from_json(&json!({
            "id": "did:web:example.com",
            "verificationMethod": [
                { "id": "did:web:example.com/path#k", "type": "Multikey", "publicKeyMultibase": mb(1) },
                { "id": "did:web:example.com?q#k", "type": "Multikey", "publicKeyMultibase": mb(2) },
                { "id": "did:web:example.comx#k", "type": "Multikey", "publicKeyMultibase": mb(3) },
                { "id": "did:web:example.com#", "type": "Multikey", "publicKeyMultibase": mb(4) },
                { "id": "#k", "type": "Multikey", "publicKeyMultibase": mb(5) },
                { "id": "did:web:example.com##k", "type": "Multikey", "publicKeyMultibase": mb(6) },
                { "id": "did:web:example.com", "type": "Multikey", "publicKeyMultibase": mb(7) }
            ],
            "assertionMethod": [
                "did:web:example.com/path#k",
                "did:web:example.com?q#k",
                "did:web:example.comx#k",
                "#",
                "did:web:example.com#k",
                "##k",
                "did:web:example.com",
                { "id": "did:web:example.com/emb#k", "type": "Multikey", "publicKeyMultibase": mb(8) },
                { "id": "did:web:example.com#emb", "type": "Multikey", "publicKeyMultibase": mb(9) }
            ]
        }))
        .unwrap();
        let ids = [
            "did:web:example.com/path#k",
            "/path#k",
            "did:web:example.com?q#k",
            "?q#k",
            "did:web:example.comx#k",
            "x#k",
            "#",
            "did:web:example.com#",
            "#k",
            "did:web:example.com#k",
            "##k",
            "did:web:example.com##k",
            "did:web:example.com",
            "",
            "did:web:example.com/emb#k",
            "#emb",
            "did:web:example.com#emb",
            "did:web:example.co#k",
        ];
        let kept = IndexedDocument::new(doc.clone());
        for id in ids {
            let scanned = format!("{:?}", scanned_assertion_key(&doc, id));
            assert_eq!(format!("{:?}", doc.assertion_key(id)), scanned, "{id}");
            assert_eq!(format!("{:?}", kept.assertion_key(id)), scanned, "{id}");
        }
        assert_eq!(doc.assertion_key("did:web:example.com/path#k").unwrap().to_multibase(), mb(1));
        assert_eq!(doc.assertion_key("did:web:example.com#k").unwrap().to_multibase(), mb(5));
        assert_eq!(doc.assertion_key("#").unwrap().to_multibase(), mb(4));
        assert_eq!(doc.assertion_key("##k").unwrap().to_multibase(), mb(6));
    }

    /// An attacker-sized DID, document `id` or key reference gives an error
    /// of bounded length, and a short one keeps its exact message (#446).
    #[test]
    fn errors_on_long_dids_and_references_are_bounded() {
        let long = "a".repeat(100_000);
        let short_doc = || {
            DidDocument::from_json(&json!({ "id": "did:web:example.com", "assertionMethod": [format!("#{long}")] }))
                .unwrap()
        };
        let mut long_doc = short_doc();
        long_doc.id = format!("did:web:example.com:{long}");
        let mut method = VerificationMethod::multikey(
            format!("#{long}"),
            "did:web:example.com",
            &Keypair::from_seed(&[1; 32]).public(),
        );
        method.public_key_multibase = None;
        let errors = [
            Method::of(&long).unwrap_err(),
            Method::of(&format!("did::{long}")).unwrap_err(),
            Method::of(&format!("did:web:{long}\u{7}")).unwrap_err(),
            DidDocument::from_json(&json!({ "id": format!("did:web:example.com#{long}") })).unwrap_err(),
            short_doc().assertion_key(&format!("did:web:other.example:{long}#k")).unwrap_err(),
            short_doc().assertion_key(&format!("#{long}")).unwrap_err(),
            short_doc().assertion_key(&format!("#k{long}")).unwrap_err(),
            long_doc.assertion_key("did:web:example.com#k").unwrap_err(),
            long_doc.assertion_key("#k").unwrap_err(),
            method.public_key().unwrap_err(),
            {
                method.kind.clone_from(&long);
                method.public_key().unwrap_err()
            },
        ];
        for error in errors {
            let error = error.to_string();
            assert!(
                error.chars().count() < 3 * MAX_ECHO_CHARS,
                "{} characters: {}",
                error.chars().count(),
                bounded(&error)
            );
            assert!(error.contains('…'), "{}", bounded(&error));
        }
        assert_eq!(Method::of("nope").unwrap_err().to_string(), "invalid DID: `nope` is not a DID");
        assert_eq!(
            short_doc().assertion_key("#k").unwrap_err().to_string(),
            "verification failed: `did:web:example.com#k` is not an assertionMethod of `did:web:example.com`"
        );
    }

    /// A reference that is not a fragment (`/path#k`, `?q#k`, `x#k`, the
    /// empty string) is its own index key, even when the document `id` with
    /// it prepended names a key the document defines: the scan never made it
    /// absolute, so it never matched that key (#441).
    #[test]
    fn the_key_index_keeps_non_fragment_references_apart_from_the_id() {
        let mb = Keypair::from_seed(&[1; 32]).public().to_multibase();
        for suffix in ["/path#k", "?q#k", "x#k", ""] {
            let id = format!("did:web:example.com{suffix}");
            let doc = DidDocument::from_json(&json!({
                "id": "did:web:example.com",
                "verificationMethod": [{ "id": id, "type": "Multikey", "publicKeyMultibase": mb }],
                "assertionMethod": [suffix]
            }))
            .unwrap();
            let scanned = format!("{:?}", scanned_assertion_key(&doc, &id));
            assert!(scanned.starts_with("Err("), "{suffix:?}: {scanned}");
            assert_eq!(format!("{:?}", doc.assertion_key(&id)), scanned, "{suffix:?}");
            assert_eq!(format!("{:?}", IndexedDocument::new(doc.clone()).assertion_key(&id)), scanned, "{suffix:?}");
        }
    }

    /// A document that does not parse gives an error of bounded length,
    /// though the parser's own message repeats the offending value (#446).
    #[test]
    fn a_wrapped_document_error_is_bounded() {
        let long = "a".repeat(100_000);
        let error = DidDocument::from_json(&json!({ "id": "did:web:example.com", "verificationMethod": long }))
            .unwrap_err()
            .to_string();
        assert!(
            error.chars().count() < 3 * MAX_ECHO_CHARS,
            "{} characters: {}",
            error.chars().count(),
            bounded(&error)
        );
        assert_eq!(
            DidDocument::from_json(&json!({})).unwrap_err().to_string(),
            "invalid DID: not a DID document: missing field `id`"
        );
    }

    /// Decided by slice, without making `id` absolute, a lookup answers as
    /// the scan did (which made every reference absolute), error kind and
    /// message included: for document `id`s that are prefixes of each
    /// other, `id`s with a path, query or fragment of their own (which no
    /// parsed document has, but the fields are public), and an empty `id`
    /// (#464).
    #[test]
    fn assertion_keys_by_slice_answer_as_the_scan_did() {
        let mb = |seed: u8| Keypair::from_seed(&[seed; 32]).public().to_multibase();
        let dids = [
            "did:web:example.com",
            "did:web:example.co",
            "did:web:example.com:a",
            "did:web:example.com/p",
            "did:web:example.com?q",
            "did:web:example.com#f",
            "",
            "#",
        ];
        let suffixes = ["#k", "#", "##k", "/p#k", "?q#k", "x#k", ":a#k", ""];
        let mut seed = 0_u8;
        let mut method = |id: String| {
            seed += 1;
            json!({ "id": id, "type": "Multikey", "publicKeyMultibase": mb(seed) })
        };
        let mut defined: Vec<Json> = ["#k", "#", "##k", "#j"].iter().map(|r| method((*r).to_owned())).collect();
        for did in dids {
            defined.extend(["#k", "#j"].iter().map(|s| method(format!("{did}{s}"))));
        }
        let listed = vec![
            json!("did:web:example.co#k"),
            json!("did:web:example.com:a#k"),
            json!("did:web:example.com/p#k"),
            json!("#k"),
            json!("#"),
            json!("##k"),
            json!("#missing"),
            method("#e".to_owned()),
            method("did:web:example.co#e".to_owned()),
            method("did:web:example.com/p#e".to_owned()),
            json!("#j"),
        ];
        let parsed = DidDocument::from_json(&json!({
            "id": "did:web:example.com",
            "verificationMethod": defined,
            "assertionMethod": listed,
        }))
        .unwrap();
        let mut lookups: Vec<String> = suffixes.iter().map(|s| (*s).to_owned()).collect();
        lookups.extend(["#e", "#j", "#missing", "#absent"].map(str::to_owned));
        for did in dids {
            lookups.extend(suffixes.iter().chain(&["#e", "#j", "#missing"]).map(|s| format!("{did}{s}")));
        }
        for did in dids {
            let mut doc = parsed.clone();
            doc.id = did.to_owned();
            let kept = IndexedDocument::new(doc.clone());
            for id in &lookups {
                let scanned = format!("{:?}", scanned_assertion_key(&doc, id));
                assert_eq!(format!("{:?}", doc.assertion_key(id)), scanned, "{did:?}: {id:?}");
                assert_eq!(format!("{:?}", kept.assertion_key(id)), scanned, "{did:?}: {id:?}");
            }
        }
    }

    /// The echo of a reference in an error is the bounded absolute form,
    /// to the character, for references and `id`s on either side of the
    /// bound, and for characters of more than one byte (#464).
    #[test]
    fn the_echo_is_the_bounded_absolute_reference() {
        let mut doc = DidDocument::for_did_key(&Keypair::from_seed(&[1; 32]).did());
        for id_chars in [0, 1, 50, MAX_ECHO_CHARS - 1, MAX_ECHO_CHARS, MAX_ECHO_CHARS + 1, 4 * MAX_ECHO_CHARS] {
            for fill in ["a", "é"] {
                doc.id = format!("did:web:{}", fill.repeat(id_chars));
                for reference_chars in [0, 1, MAX_ECHO_CHARS - 1, MAX_ECHO_CHARS, 2 * MAX_ECHO_CHARS] {
                    let tail = fill.repeat(reference_chars);
                    for reference in [format!("#{tail}"), format!("did:web:x#{tail}"), tail.clone()] {
                        assert_eq!(
                            doc.echo(&reference),
                            bounded(&doc.absolute(&reference)),
                            "{id_chars} {reference_chars} {fill}"
                        );
                    }
                }
            }
        }
    }
}
