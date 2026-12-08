//! `eddsa-jcs-2022` proofs made with a key from a DID document, for issuers
//! other than `did:key`.
//!
//! [`crate::credential`] signs and verifies with `did:key` alone (the key is
//! the DID). Here the key comes from the issuer's resolved DID document
//! instead, so the same credential format works for `did:web` and
//! `did:webvh` issuers, whose keys can change over time. [`sign_as`] and
//! [`verify_with`] are the same for any signed document, such as a feed's
//! index.

use jiff::Timestamp;
use serde_json::Value as Json;

use super::{AssertionKeys, DidDocument, bounded};
use crate::credential;
use crate::{Error, Keypair, Result, TrustAtom};

/// Signs a Trust Atom as the DID that `document` describes, with `keypair`
/// (which must be one of the document's `assertionMethod` keys). The proof's
/// `verificationMethod` is that key's ID in the document. Like
/// [`credential::sign_atom`], `created` is truncated to whole seconds and
/// stamps an atom that has no timestamp, so the credential has a `validFrom`.
///
/// For a `did:key` source, [`credential::sign_atom`] gives the same result.
///
/// # Errors
///
/// Returns [`Error::InvalidAtom`] if the atom is invalid or its `source` is
/// not the document's DID, or [`Error::InvalidKey`] if `keypair` is not an
/// assertion key of the document.
pub fn sign_atom_as(atom: &TrustAtom, keypair: &Keypair, document: &DidDocument, created: Timestamp) -> Result<Json> {
    if atom.source != document.id {
        let (source, id) = (bounded(&atom.source), bounded(&document.id));
        return Err(Error::InvalidAtom(format!("atom source `{source}` is not `{id}`")));
    }
    credential::sign_atom_with_method(atom, keypair, &assertion_method(keypair, document)?, created)
}

/// Adds an `eddsa-jcs-2022` proof to any JSON object, made as the DID that
/// `document` describes with `keypair` (one of its `assertionMethod` keys).
/// The generic form of [`sign_atom_as`], used for feed indexes; `created` is
/// truncated to whole seconds.
///
/// For a `did:key` document, [`credential::sign`] gives the same result.
///
/// # Errors
///
/// Returns [`Error::InvalidKey`] if `keypair` is not an assertion key of the
/// document, or [`Error::InvalidCredential`] if `unsigned` is not a JSON
/// object or already has a proof.
pub fn sign_as(unsigned: &Json, keypair: &Keypair, document: &DidDocument, created: Timestamp) -> Result<Json> {
    credential::sign_with_method(unsigned, keypair, &assertion_method(keypair, document)?, created)
}

/// Verifies the `eddsa-jcs-2022` proof on any JSON object against
/// `document`, the signer's resolved DID document: the proof's
/// verification method must be one of its `assertionMethod` keys. Checks
/// only the proof (the generic form of [`verify_atom_with`], used for feed
/// indexes); what the document says is the caller's to check.
///
/// For `did:webvh`, pass the document in force when the proof was made
/// ([`Resolved::document_for`](super::Resolved::document_for)).
///
/// # Errors
///
/// Returns [`Error::Verification`] if the key is not an assertion key of
/// the document or the signature does not match, and
/// [`Error::InvalidCredential`] if the proof is malformed.
pub fn verify_with(secured: &Json, document: &DidDocument) -> Result<()> {
    credential::verify_with_key(secured, &|method| document.assertion_key(method)).map(drop)
}

/// The ID of `document`'s assertion method holding `keypair`'s key.
fn assertion_method(keypair: &Keypair, document: &DidDocument) -> Result<String> {
    document.assertion_method_for(&keypair.public()).ok_or_else(|| {
        Error::InvalidKey(format!(
            "{} is not an assertionMethod key of `{}`",
            keypair.public().to_multibase(),
            document.id
        ))
    })
}

/// Verifies a signed Trust Atom credential against its issuer's resolved
/// DID document, and returns the atom.
///
/// The checks are exactly those of [`credential::verify_atom`] (the v1
/// profile, `validFrom`, one `eddsa-jcs-2022` proof whose verification
/// method is a DID URL of the issuer, and the signature), run by the same
/// code; only the key comes from `document`, which must be the issuer's and
/// list the method under `assertionMethod`. Works for every method,
/// `did:key` included (with [`DidDocument::for_did_key`]).
///
/// For `did:webvh`, pass the document that was current when the proof was
/// made ([`Resolved::document_for`](super::Resolved::document_for), or
/// [`webvh::DidLog::document_at`](super::webvh::DidLog::document_at) with
/// [`signed_at`]), so credentials signed before a key rotation stay valid.
///
/// # Errors
///
/// Returns [`Error::Verification`] if the document is not the issuer's, the
/// key is not an assertion key, or the signature does not match, and
/// [`Error::InvalidCredential`] if the credential is malformed.
pub fn verify_atom_with(secured: &Json, document: &DidDocument) -> Result<TrustAtom> {
    verify_atom_with_keys(secured, &document.assertion_keys())
}

/// As [`verify_atom_with`], against a document already indexed: a feed
/// indexes its owner's document once and checks every line against it
/// (#352).
pub(crate) fn verify_atom_with_keys(secured: &Json, keys: &AssertionKeys<'_>) -> Result<TrustAtom> {
    let document = keys.document();
    if let Some(issuer) = secured.get("issuer").and_then(Json::as_str) {
        if issuer != document.id {
            return Err(Error::Verification(format!(
                "the DID document is for `{}`, but the issuer is `{}`",
                bounded(&document.id),
                bounded(issuer)
            )));
        }
    }
    credential::verify_atom_with_key(secured, &|method| keys.get(method))
}

/// The `created` time of a credential's proof, if it has a valid one: the
/// time of its one `eddsa-jcs-2022` proof, the proof verification checks,
/// whether `proof` is a single proof or a proof set. `None` if there is no
/// such proof, more than one, or it has no valid `created`.
#[must_use]
pub fn proof_created(secured: &Json) -> Option<Timestamp> {
    let proofs: Vec<_> = match secured.get("proof")? {
        Json::Array(proofs) => proofs.iter().filter_map(Json::as_object).collect(),
        Json::Object(proof) => vec![proof],
        _ => return None,
    };
    let mut ours = proofs.into_iter().filter(|p| credential::is_eddsa_jcs(p));
    let (Some(proof), None) = (ours.next(), ours.next()) else {
        return None;
    };
    proof.get("created")?.as_str()?.parse().ok()
}

/// The time to check a signed document's proof at: the later of its
/// proof's `created` ([`proof_created`]) and its `validFrom`. `None` (check
/// against the latest version) if the proof has no `created`.
///
/// A `did:webvh` signature is checked against the DID version in force at
/// this time. Readers date a statement by its `validFrom`, so a
/// `validFrom` later than `created` must also fall in a time the key was
/// the DID's: otherwise the holder of a rotated-out key (or of a
/// since-deactivated DID's key) could sign with an old `created` and a
/// far-future `validFrom`, a statement that outranks everything the DID's
/// owner says later. Backdating `validFrom` changes nothing: `created`
/// still picks the version.
#[must_use]
pub fn signed_at(secured: &Json) -> Option<Timestamp> {
    let created = proof_created(secured)?;
    let valid_from = secured.get("validFrom").and_then(Json::as_str).and_then(|s| s.parse().ok());
    Some(valid_from.map_or(created, |valid_from: Timestamp| valid_from.max(created)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::did::{Relationship, VerificationMethod};
    use serde_json::{Map, json};

    fn alice() -> Keypair {
        Keypair::from_seed(&[1; 32])
    }

    fn web_doc(key: &Keypair) -> DidDocument {
        let id = "did:web:alice.example";
        DidDocument {
            context: None,
            id: id.into(),
            also_known_as: vec![],
            verification_method: vec![VerificationMethod::multikey(format!("{id}#key-1"), id, &key.public())],
            authentication: vec![],
            assertion_method: vec![Relationship::Reference("#key-1".into())],
            service: vec![],
            extra: Map::new(),
        }
    }

    fn atom(source: &str) -> TrustAtom {
        TrustAtom::new(source, "https://sushi.example").with_content("sushi").with_value("0.9".parse().unwrap())
    }

    #[test]
    fn signs_and_verifies_as_a_did_web() {
        let doc = web_doc(&alice());
        let signed = sign_atom_as(&atom(&doc.id), &alice(), &doc, Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(signed["proof"]["verificationMethod"], "did:web:alice.example#key-1");
        assert_eq!(
            verify_atom_with(&signed, &doc).unwrap(),
            atom(&doc.id).with_timestamp(Timestamp::UNIX_EPOCH),
            "stamped"
        );
        assert_eq!(proof_created(&signed), Some(Timestamp::UNIX_EPOCH));

        // A rotated document (new key) no longer verifies it.
        assert!(verify_atom_with(&signed, &web_doc(&Keypair::from_seed(&[2; 32]))).is_err());
        // Nor does someone else's document.
        let mut other = doc.clone();
        other.id = "did:web:mallory.example".into();
        assert!(verify_atom_with(&signed, &other).is_err());
        // Tampering is caught.
        let mut forged = signed.clone();
        forged["credentialSubject"]["value"] = json!("-1");
        assert!(matches!(verify_atom_with(&forged, &doc), Err(Error::Verification(_))));
        // A method of the right DID that isn't an assertion key is refused.
        let mut auth_only = doc.clone();
        auth_only.authentication = std::mem::take(&mut auth_only.assertion_method);
        assert!(verify_atom_with(&signed, &auth_only).is_err());
    }

    #[test]
    fn did_key_credentials_verify_against_their_document() {
        let signed = credential::sign_atom(&atom(alice().did().as_str()), &alice(), Timestamp::UNIX_EPOCH).unwrap();
        let doc = DidDocument::for_did_key(&alice().did());
        assert_eq!(verify_atom_with(&signed, &doc).unwrap(), credential::verify_atom(&signed).unwrap());
        assert_eq!(sign_atom_as(&atom(alice().did().as_str()), &alice(), &doc, Timestamp::UNIX_EPOCH).unwrap(), signed);
    }

    #[test]
    fn signs_and_verifies_any_document() {
        let doc = web_doc(&alice());
        let index = json!({ "issuer": doc.id, "note": "any JSON object" });
        let signed = sign_as(&index, &alice(), &doc, Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(signed["proof"]["verificationMethod"], "did:web:alice.example#key-1");
        verify_with(&signed, &doc).unwrap();
        let mut tampered = signed.clone();
        tampered["note"] = json!("changed");
        assert!(matches!(verify_with(&tampered, &doc), Err(Error::Verification(_))));
        assert!(verify_with(&signed, &web_doc(&Keypair::from_seed(&[2; 32]))).is_err(), "rotated key");
        let mut other = doc.clone();
        other.id = "did:web:mallory.example".into();
        assert!(verify_with(&signed, &other).is_err(), "someone else's document");
        assert!(sign_as(&signed, &alice(), &doc, Timestamp::UNIX_EPOCH).is_err(), "already signed");
        assert!(sign_as(&index, &Keypair::from_seed(&[9; 32]), &doc, Timestamp::UNIX_EPOCH).is_err());

        // For a did:key, the same bytes as `credential::sign`.
        let key_doc = DidDocument::for_did_key(&alice().did());
        let by_key = credential::sign(&index, &alice(), Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(sign_as(&index, &alice(), &key_doc, Timestamp::UNIX_EPOCH).unwrap(), by_key);
        verify_with(&by_key, &key_doc).unwrap();
    }

    #[test]
    fn refuses_to_sign_for_others_or_with_unlisted_keys() {
        let doc = web_doc(&alice());
        assert!(sign_atom_as(&atom("did:web:bob.example"), &alice(), &doc, Timestamp::UNIX_EPOCH).is_err());
        assert!(sign_atom_as(&atom(&doc.id), &Keypair::from_seed(&[9; 32]), &doc, Timestamp::UNIX_EPOCH).is_err());
    }

    /// Signs any document with `doc`'s assertion key, bypassing the atom
    /// checks, to build validly signed credentials that break the profile.
    fn signed_proof_over(unsigned: &Json, doc: &DidDocument) -> Json {
        let method = doc.assertion_method_for(&alice().public()).unwrap();
        credential::sign_with_method(unsigned, &alice(), &method, Timestamp::UNIX_EPOCH).unwrap()
    }

    #[test]
    fn rejects_malformed_proofs() {
        let doc = web_doc(&alice());
        let signed = sign_atom_as(&atom(&doc.id), &alice(), &doc, Timestamp::UNIX_EPOCH).unwrap();
        for (path, value) in [
            ("cryptosuite", json!("eddsa-rdfc-2022")),
            ("proofPurpose", json!("authentication")),
            ("created", json!("yesterday")),
            ("proofValue", json!("zzz")),
            ("verificationMethod", json!("did:web:mallory.example#key-1")),
            ("@context", json!(["https://example.com"])),
        ] {
            let mut bad = signed.clone();
            bad["proof"][path] = value;
            assert!(verify_atom_with(&bad, &doc).is_err(), "{path}");
        }
        let mut no_proof = signed.clone();
        no_proof.as_object_mut().unwrap().remove("proof");
        assert!(verify_atom_with(&no_proof, &doc).is_err());
        // As in the v1 profile: one eddsa-jcs-2022 proof in a set is fine, two are not.
        let mut proof_set = signed.clone();
        proof_set["proof"] = json!([signed["proof"]]);
        assert!(verify_atom_with(&proof_set, &doc).is_ok());
        proof_set["proof"] = json!([signed["proof"], signed["proof"]]);
        assert!(verify_atom_with(&proof_set, &doc).is_err());
        // A relative method (`#key-1`) is not a DID URL of the issuer.
        let mut relative = signed.clone();
        relative["proof"]["verificationMethod"] = json!("#key-1");
        assert!(verify_atom_with(&relative, &doc).is_err());
        // Credentials outside the v1 profile are rejected here too.
        let unstamped = sign_atom_as(&atom(&doc.id), &alice(), &doc, Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(unstamped["validFrom"], "1970-01-01T00:00:00Z", "signing stamps the atom");
        let mut extra_member = credential::to_credential(&atom(&doc.id).with_timestamp(Timestamp::UNIX_EPOCH)).unwrap();
        extra_member["stars"] = json!("5");
        let mut no_valid_from = credential::to_credential(&atom(&doc.id)).unwrap();
        no_valid_from.as_object_mut().unwrap().remove("validFrom");
        for unsigned in [extra_member, no_valid_from] {
            let proof = signed_proof_over(&unsigned, &doc);
            assert!(verify_atom_with(&proof, &doc).is_err(), "{unsigned}");
        }
    }

    /// An issuer of any length, checked against a document of any `id`,
    /// gives an error of bounded length (#446).
    #[test]
    fn an_issuer_mismatch_error_is_bounded() {
        let long = "a".repeat(100_000);
        let mut document = DidDocument::for_did_key(&Keypair::from_seed(&[1; 32]).did());
        let short = verify_atom_with(&json!({ "issuer": "did:web:example.com" }), &document).unwrap_err().to_string();
        assert!(short.ends_with("but the issuer is `did:web:example.com`"), "{short}");
        document.id = format!("did:web:example.com:{long}");
        let error =
            verify_atom_with(&json!({ "issuer": format!("did:web:{long}") }), &document).unwrap_err().to_string();
        assert!(error.chars().count() < 3 * crate::did::MAX_ECHO_CHARS, "{} characters", error.chars().count());
    }

    /// Signing an atom whose source is not the document's DID gives an error
    /// of bounded length, whatever the length of either (#446).
    #[test]
    fn a_source_mismatch_error_is_bounded() {
        let long = "a".repeat(100_000);
        let keypair = Keypair::from_seed(&[1; 32]);
        let mut document = DidDocument::for_did_key(&keypair.did());
        let created = "2026-01-01T00:00:00Z".parse().unwrap();
        let short = sign_atom_as(&atom("did:web:example.com"), &keypair, &document, created).unwrap_err().to_string();
        assert!(short.ends_with(&format!("atom source `did:web:example.com` is not `{}`", document.id)), "{short}");
        document.id = format!("did:web:example.com:{long}");
        let error = sign_atom_as(&atom(&format!("did:web:{long}.example")), &keypair, &document, created)
            .unwrap_err()
            .to_string();
        assert!(error.chars().count() < 3 * crate::did::MAX_ECHO_CHARS, "{} characters", error.chars().count());
    }
}
