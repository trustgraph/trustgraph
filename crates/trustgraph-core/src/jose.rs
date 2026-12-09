//! Trust Atom credentials secured with JOSE: `application/vc+jwt`, as
//! defined by [VC-JOSE-COSE](https://www.w3.org/TR/vc-jose-cose/#securing-vcs-with-jose)
//! (a W3C Recommendation), signed with Ed25519.
//!
//! This is an *alternative* securing mechanism to the `eddsa-jcs-2022` Data
//! Integrity proof in [`credential`]: the same unsecured
//! credential, the same keys, but wrapped in a compact JWS that any JOSE
//! library can check. Verification here is as strict as the Data Integrity
//! path.
//!
//! # What we write
//!
//! - **Payload:** the unsecured Trust Atom credential, exactly as
//!   [`credential::to_credential`] makes it (v1 profile, no `proof`), as
//!   canonical JSON (RFC 8785), so the same atom and key always give the
//!   same JWT. There are no JWT claims (`iss`, `iat`, `exp`, …): the
//!   credential's own `issuer` and `validFrom` say who and when, and
//!   VC-JOSE-COSE §3.1.2 forbids the `vc` claim.
//! - **Protected header:** `{"alg":"Ed25519","cty":"vc","kid":"did:key:z…#z…","typ":"vc+jwt"}`.
//!   `alg` is the fully specified `Ed25519` of
//!   [RFC 9864](https://www.rfc-editor.org/rfc/rfc9864) (October 2025),
//!   which deprecates the polymorphic `EdDSA`. `kid` is required by
//!   VC-JOSE-COSE §4.1.1 because the key is a DID URL. Signing as a
//!   `did:web` or `did:webvh` ([`sign_atom_as`]), it is the key's ID in the
//!   issuer's DID document, such as `did:web:alice.example#key-1`.
//!
//! # What we accept
//!
//! A compact JWS (three unpadded base64url segments) whose
//! - header has `alg` `Ed25519` (or the deprecated `EdDSA`, which with an
//!   Ed25519 key means the same thing), `typ` `vc+jwt`, `cty` absent or
//!   `vc`, a `kid` that is a verification method of the issuer, and no
//!   `crit` or `b64` (no extensions are understood, RFC 7515 §4.1.11 and
//!   RFC 7797). For [`verify`], the `kid` is the issuer's `did:key:z…#z…`;
//!   for [`verify_with`], an `assertionMethod` in the issuer's resolved DID
//!   document, the same key lookup as
//!   [`did::verify_atom_with`](crate::did::verify_atom_with) uses for Data
//!   Integrity proofs;
//! - payload is a Trust Atom credential in the v1 profile with a
//!   `validFrom` and no `proof` (so also no JWT claims, which are not part
//!   of the profile);
//! - signature is a valid Ed25519 signature by that key over the signing
//!   input.
//!
//! Unknown header parameters are ignored, as RFC 7515 requires.

use jiff::Timestamp;
use serde_json::{Map, Value as Json, json};

use crate::did::{DidDocument, IndexedDocument, bounded, split_did_url};
use crate::{ContentId, Error, Keypair, PublicKey, Result, TrustAtom, canonical, credential};

/// The media type of a credential secured with JOSE.
pub const MEDIA_TYPE: &str = "application/vc+jwt";
/// The `typ` header parameter we write and require.
pub const TYP: &str = "vc+jwt";
/// The `cty` header parameter we write (and accept when present).
pub const CTY: &str = "vc";
/// The fully specified JOSE algorithm for Ed25519 (RFC 9864).
pub const ALG: &str = "Ed25519";
/// The polymorphic algorithm name RFC 9864 deprecates. Accepted on input.
pub const LEGACY_ALG: &str = "EdDSA";

/// Signs a Trust Atom as an `application/vc+jwt` compact JWS, as the
/// `did:key` of `keypair`.
///
/// An atom without a timestamp is stamped with `created` (truncated to whole
/// seconds), because signed credentials always have a `validFrom`.
///
/// # Errors
///
/// Returns [`Error::InvalidAtom`] if the atom is invalid or its `source` is
/// not the DID of `keypair`.
pub fn sign_atom(atom: &TrustAtom, keypair: &Keypair, created: Timestamp) -> Result<String> {
    let did = keypair.did();
    if atom.source != did.as_str() {
        let source = bounded(&atom.source);
        return Err(Error::InvalidAtom(format!("atom source `{source}` does not match signing key `{did}`")));
    }
    sign_with_kid(atom, keypair, &did.verification_method(), created)
}

/// Signs a Trust Atom as an `application/vc+jwt` as the DID that `document`
/// describes (a `did:web` or `did:webvh`, or a `did:key`), with `keypair`,
/// which must be one of the document's `assertionMethod` keys. The `kid` is
/// that key's ID in the document. Otherwise like [`sign_atom`], which gives
/// the same result for a `did:key` document.
///
/// For a `did:webvh`, verifiers use the key in force at the credential's
/// `validFrom` ([`signed_at`]), because a JWT has no proof `created`.
///
/// # Errors
///
/// Returns [`Error::InvalidAtom`] if the atom is invalid or its `source` is
/// not the document's DID, or [`Error::InvalidKey`] if `keypair` is not an
/// assertion key of the document.
pub fn sign_atom_as(atom: &TrustAtom, keypair: &Keypair, document: &DidDocument, created: Timestamp) -> Result<String> {
    if atom.source != document.id {
        let (source, id) = (bounded(&atom.source), bounded(&document.id));
        return Err(Error::InvalidAtom(format!("atom source `{source}` is not `{id}`")));
    }
    let kid = document.assertion_method_for(&keypair.public()).ok_or_else(|| {
        Error::InvalidKey(format!(
            "{} is not an assertionMethod key of `{}`",
            keypair.public().to_multibase(),
            bounded(&document.id)
        ))
    })?;
    sign_with_kid(atom, keypair, &kid, created)
}

fn sign_with_kid(atom: &TrustAtom, keypair: &Keypair, kid: &str, created: Timestamp) -> Result<String> {
    let mut atom = atom.clone();
    if atom.timestamp.is_none() {
        atom.timestamp = Some(credential::whole_seconds(created)?);
    }
    let payload = credential::to_credential(&atom)?;
    let header = json!({ "alg": ALG, "cty": CTY, "kid": kid, "typ": TYP });
    let signing_input = format!(
        "{}.{}",
        base64url::encode(canonical::to_string(&header)?.as_bytes()),
        base64url::encode(canonical::to_string(&payload)?.as_bytes())
    );
    let signature = keypair.sign(signing_input.as_bytes());
    Ok(format!("{signing_input}.{}", base64url::encode(&signature)))
}

/// A verified `vc+jwt`.
#[derive(Debug, Clone, PartialEq)]
pub struct Verified {
    /// The atom.
    pub atom: TrustAtom,
    /// The unsecured credential (the JWT payload).
    pub credential: Json,
    /// The `kid`: the verification method (a DID URL of the issuer) whose
    /// key signed it.
    pub kid: String,
}

/// Verifies an `application/vc+jwt` compact JWS holding a Trust Atom
/// credential from a `did:key` issuer (see the [module docs](self) for
/// every check). For other issuers, use [`verify_with`].
///
/// # Errors
///
/// Returns [`Error::InvalidCredential`] if the JWT is malformed or breaks
/// the profile, or [`Error::Verification`] if the signature does not match
/// or the key is not the issuer's.
pub fn verify(jwt: &str) -> Result<Verified> {
    verify_with_key(jwt, &|kid| {
        credential::did_key_lookup(kid)
            .map_err(|_| bad("`kid` must be a did:key Multikey verification method, `did:key:z…#z…`"))
    })
}

/// Verifies an `application/vc+jwt` against its issuer's resolved DID
/// document: the checks of [`verify`], run by the same code, except that
/// the key comes from `document`, which must be the issuer's and list the
/// `kid` under `assertionMethod`. Works for every method, `did:key`
/// included (with [`DidDocument::for_did_key`]).
///
/// For `did:webvh`, pass the document in force at [`signed_at`] (see
/// [`DidLog::document_at`](crate::did::webvh::DidLog::document_at)).
///
/// # Errors
///
/// As for [`verify`], and [`Error::Verification`] if the document is not the
/// issuer's or the `kid` is not one of its assertion keys.
pub fn verify_with(jwt: &str, document: &DidDocument) -> Result<Verified> {
    verify_as(jwt, &document.id, &|kid| document.assertion_key(kid))
}

/// As [`verify_with`], against a document indexed once for many JWTs
/// ([`IndexedDocument`]): the same checks, results and errors, but the
/// `kid` costs one lookup however many keys the document lists (#361).
///
/// # Errors
///
/// As [`verify_with`].
pub fn verify_indexed(jwt: &str, document: &IndexedDocument) -> Result<Verified> {
    verify_as(jwt, &document.document().id, &|kid| document.assertion_key(kid))
}

/// [`verify_with_key`], for a JWT whose issuer must be `did`.
fn verify_as(jwt: &str, did: &str, key: &dyn Fn(&str) -> Result<PublicKey>) -> Result<Verified> {
    if let Some(issuer) = claimed_issuer(jwt) {
        if issuer != did {
            let (did, issuer) = (bounded(did), bounded(&issuer));
            return Err(Error::Verification(format!("the DID document is for `{did}`, but the issuer is `{issuer}`")));
        }
    }
    verify_with_key(jwt, key)
}

/// Verifies a `vc+jwt`, taking the public key for its `kid` from `key`: the
/// one implementation of the checks behind [`verify`] and [`verify_with`].
fn verify_with_key(jwt: &str, key: &dyn Fn(&str) -> Result<PublicKey>) -> Result<Verified> {
    let mut parts = jwt.split('.');
    let (Some(header_b64), Some(payload_b64), Some(signature_b64), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad("not a compact JWS: expected three base64url segments separated by `.`"));
    };
    let header = decode_object(header_b64, "header")?;
    check_header(&header)?;
    let kid = header.get("kid").and_then(Json::as_str).ok_or_else(|| bad("the header has no string `kid`"))?;
    let public_key = key(kid)?;

    let signature: [u8; 64] = base64url::decode(signature_b64)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| bad("the signature is not a base64url Ed25519 signature"))?;
    let signing_input = &jwt[..header_b64.len() + 1 + payload_b64.len()];
    public_key
        .verify(signing_input.as_bytes(), &signature)
        .map_err(|_| Error::Verification("signature does not match the JWT".into()))?;

    let payload = Json::Object(decode_object(payload_b64, "payload")?);
    if payload.get("proof").is_some() {
        return Err(bad("the payload must be an unsecured credential, without a `proof`"));
    }
    let atom = credential::from_credential(&payload)?;
    if atom.timestamp.is_none() {
        return Err(bad("a signed credential must have a `validFrom`"));
    }
    let signer = split_did_url(kid).0;
    if atom.source != signer {
        let source = bounded(&atom.source);
        // A relative `kid` (`#key-1`) has no DID to name as the signer (#478).
        if signer.is_empty() {
            let kid = bounded(kid);
            return Err(Error::Verification(format!(
                "issuer `{source}` did not sign this credential: the `kid` `{kid}` names no DID"
            )));
        }
        let signer = bounded(signer);
        return Err(Error::Verification(format!(
            "issuer `{source}` did not sign this credential (signed by `{signer}`)"
        )));
    }
    Ok(Verified { atom, credential: payload, kid: kid.to_owned() })
}

/// The issuer a `vc+jwt` claims, read without verifying anything: the DID
/// to resolve before calling [`verify_with`]. `None` if the JWT is
/// malformed.
#[must_use]
pub fn claimed_issuer(jwt: &str) -> Option<String> {
    issuer_to_resolve(jwt).ok()
}

/// As [`claimed_issuer`], but says why there is no issuer: the payload's
/// decode error (a duplicate key, say), or that it has no string `issuer`.
///
/// # Errors
///
/// [`Error::InvalidCredential`] if the payload does not decode to an object
/// with a string `issuer`.
pub fn issuer_to_resolve(jwt: &str) -> Result<String> {
    let segment = jwt
        .split('.')
        .nth(1)
        .ok_or_else(|| bad("not a compact JWS: expected three base64url segments separated by `.`"))?;
    decode_object(segment, "payload")?
        .get("issuer")
        .and_then(Json::as_str)
        .map(str::to_owned)
        .ok_or_else(|| bad("the payload has no string `issuer`"))
}

/// When a `vc+jwt` says it was signed, read without verifying anything: its
/// `validFrom`. A JWT has no proof `created`, so this picks the version of
/// a `did:webvh` issuer's document to verify it against.
#[must_use]
pub fn signed_at(jwt: &str) -> Option<Timestamp> {
    unverified_payload(jwt)?.get("validFrom")?.as_str()?.parse().ok()
}

fn unverified_payload(jwt: &str) -> Option<Map<String, Json>> {
    decode_object(jwt.split('.').nth(1)?, "payload").ok()
}

/// The credential ID of a `vc+jwt`: the CIDv1 (`bafkrei…`) of the compact
/// JWS bytes, which are the exact signed artifact.
#[must_use]
pub fn credential_id(jwt: &str) -> ContentId {
    ContentId::of_bytes(jwt.as_bytes())
}

/// True if `s` looks like a compact JWS (`eyJ…`: base64url of `{"`), so
/// callers can tell JWTs from JSON documents.
#[must_use]
pub fn looks_like_jwt(s: &str) -> bool {
    s.starts_with("eyJ") && s.bytes().filter(|&b| b == b'.').count() == 2
}

fn check_header(header: &Map<String, Json>) -> Result<()> {
    match header.get("alg").and_then(Json::as_str) {
        Some(ALG | LEGACY_ALG) => {}
        Some(alg) => {
            let alg = bounded(alg);
            return Err(bad(&format!("`alg` must be `{ALG}` (or the deprecated `{LEGACY_ALG}`), not `{alg}`")));
        }
        None => return Err(bad("the header has no string `alg`")),
    }
    // Media types are case-insensitive, and `application/` may be omitted (RFC 7515 §4.1.9).
    let media_type = |key: &str, expected: &str| {
        header.get(key).map(|v| {
            v.as_str().is_some_and(|s| {
                let s = s.to_ascii_lowercase();
                s == expected || s.strip_prefix("application/") == Some(expected)
            })
        })
    };
    if media_type("typ", TYP) != Some(true) {
        return Err(bad(&format!("the header's `typ` must be `{TYP}`")));
    }
    if media_type("cty", CTY) == Some(false) {
        return Err(bad(&format!("the header's `cty`, when present, must be `{CTY}`")));
    }
    for unsupported in ["crit", "b64"] {
        if header.contains_key(unsupported) {
            return Err(bad(&format!("the header parameter `{unsupported}` is not supported")));
        }
    }
    Ok(())
}

fn decode_object(segment: &str, what: &str) -> Result<Map<String, Json>> {
    let bytes = base64url::decode(segment).ok_or_else(|| bad(&format!("the {what} is not unpadded base64url")))?;
    // A duplicate key is an error, as everywhere: plain `serde_json` would keep
    // the last one, while another verifier might read the first.
    match crate::json::from_slice(&bytes) {
        Ok(Json::Object(object)) => Ok(object),
        // The error can quote the input (a duplicate key's name), so it is bounded (#473).
        Err(e) if e.is_data() => Err(bad(&format!("the {what} is not valid: {}", bounded(&e.to_string())))),
        _ => Err(bad(&format!("the {what} is not a JSON object"))),
    }
}

fn bad(msg: &str) -> Error {
    Error::InvalidCredential(format!("vc+jwt: {msg}"))
}

/// Unpadded base64url (RFC 4648 §5), as JOSE uses it (RFC 7515 §2).
/// Decoding is strict: no padding, no other characters, and unused
/// trailing bits must be zero, so every value has exactly one encoding.
pub(crate) mod base64url {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

    pub(crate) fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
            for i in 0..=chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i)) as usize & 63]));
            }
        }
        out
    }

    pub(crate) fn decode(s: &str) -> Option<Vec<u8>> {
        if s.len() % 4 == 1 {
            return None;
        }
        let mut out = Vec::with_capacity(s.len() * 3 / 4);
        let (mut acc, mut bits) = (0u32, 0u32);
        for c in s.bytes() {
            let v = ALPHABET.iter().position(|&a| a == c)?;
            acc = ((acc << 6) | u32::try_from(v).ok()?) & 0xffff;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push(u8::try_from((acc >> bits) & 0xff).ok()?);
            }
        }
        // Leftover bits must be zero padding.
        (acc & ((1 << bits) - 1) == 0).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alice() -> Keypair {
        Keypair::from_seed(&[1; 32])
    }

    fn atom() -> TrustAtom {
        TrustAtom::new(alice().did().to_string(), "https://example.com/sushi-bar")
            .with_content("sushi")
            .with_value("0.9".parse().unwrap())
            .with_timestamp("2024-05-01T12:00:00Z".parse().unwrap())
    }

    fn jwt() -> String {
        sign_atom(&atom(), &alice(), "2024-05-01T12:00:01Z".parse().unwrap()).unwrap()
    }

    fn segments(jwt: &str) -> (Json, Json) {
        let parts: Vec<_> = jwt.split('.').collect();
        let decode = |s| serde_json::from_slice(&base64url::decode(s).unwrap()).unwrap();
        (decode(parts[0]), decode(parts[1]))
    }

    /// Re-signs a JWT made from an edited header and payload, so tests reach
    /// the checks after the signature.
    fn forge(header: &Json, payload: &Json, key: &Keypair) -> String {
        let input = format!(
            "{}.{}",
            base64url::encode(header.to_string().as_bytes()),
            base64url::encode(payload.to_string().as_bytes())
        );
        format!("{input}.{}", base64url::encode(&key.sign(input.as_bytes())))
    }

    #[test]
    fn base64url_round_trips_and_is_strict() {
        for bytes in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", &[0xfb, 0xff, 0xfe]] {
            assert_eq!(base64url::decode(&base64url::encode(bytes)).unwrap(), bytes);
        }
        assert_eq!(base64url::encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64url::encode(&[0xfb, 0xff, 0xfe]), "-__-");
        assert!(base64url::decode("Zm9v=").is_none(), "no padding");
        assert!(base64url::decode("Zm+v").is_none(), "not base64url");
        assert!(base64url::decode("Zh").is_none(), "non-zero trailing bits");
        assert!(base64url::decode("Z").is_none());
    }

    /// RFC 8037 Appendix A.4: Ed25519 signing over a JWS signing input.
    #[test]
    fn reproduces_rfc8037_ed25519_jws() {
        let seed: [u8; 32] =
            base64url::decode("nWGxne_9WmC6hEr0kuwsxERJxWl7MmkZcDusAxyuf2A").unwrap().try_into().unwrap();
        let key = Keypair::from_seed(&seed);
        let input = "eyJhbGciOiJFZERTQSJ9.RXhhbXBsZSBvZiBFZDI1NTE5IHNpZ25pbmc";
        assert_eq!(base64url::encode(r#"{"alg":"EdDSA"}"#.as_bytes()), input.split('.').next().unwrap());
        assert_eq!(
            base64url::encode(&key.sign(input.as_bytes())),
            "hgyY0il_MGCjP0JzlnLWG1PPOt7-09PGcvMg3AIbQR6dWbhijcNR4ki4iylGjg5BhVsPt9g7sVvpAr_MuM0KAg"
        );
    }

    #[test]
    fn sign_then_verify() {
        let jwt = jwt();
        assert!(looks_like_jwt(&jwt));
        let (header, payload) = segments(&jwt);
        assert_eq!(
            header,
            json!({ "alg": "Ed25519", "cty": "vc", "kid": alice().did().verification_method(), "typ": "vc+jwt" })
        );
        assert_eq!(payload, credential::to_credential(&atom()).unwrap(), "the payload is the unsecured credential");
        let verified = verify(&jwt).unwrap();
        assert_eq!(verified.atom, atom());
        assert_eq!(verified.kid, alice().did().verification_method());
        assert_eq!(jwt, self::jwt(), "deterministic");
        assert_ne!(credential_id(&jwt), atom().id().unwrap());
    }

    #[test]
    fn stamps_atoms_without_a_timestamp() {
        let mut atom = atom();
        atom.timestamp = None;
        let jwt = sign_atom(&atom, &alice(), "2024-05-01T12:00:01.5Z".parse().unwrap()).unwrap();
        assert_eq!(segments(&jwt).1["validFrom"], "2024-05-01T12:00:01Z");
    }

    #[test]
    fn signing_needs_the_sources_key() {
        let bob = Keypair::from_seed(&[2; 32]);
        assert!(sign_atom(&atom(), &bob, Timestamp::UNIX_EPOCH).is_err());
    }

    #[test]
    fn rejects_tampering_and_wrong_keys() {
        let jwt = jwt();
        let (header, mut payload) = segments(&jwt);
        payload["credentialSubject"]["value"] = json!("-1");
        let parts: Vec<_> = jwt.split('.').collect();
        let tampered = format!("{}.{}.{}", parts[0], base64url::encode(payload.to_string().as_bytes()), parts[2]);
        assert!(matches!(verify(&tampered), Err(Error::Verification(_))));

        // Bob signs a credential claiming Alice issued it, with his own kid.
        let bob = Keypair::from_seed(&[2; 32]);
        let mut bobs = header.clone();
        bobs["kid"] = json!(bob.did().verification_method());
        let err = verify(&forge(&bobs, &segments(&jwt).1, &bob)).unwrap_err();
        assert!(err.to_string().contains("did not sign"), "{err}");
        // Or with Alice's kid.
        assert!(matches!(verify(&forge(&header, &segments(&jwt).1, &bob)), Err(Error::Verification(_))));
    }

    #[test]
    fn header_checks() {
        let jwt = jwt();
        let (header, payload) = segments(&jwt);
        let with = |key: &str, value: Json| {
            let mut h = header.clone();
            if value.is_null() {
                h.as_object_mut().unwrap().remove(key);
            } else {
                h[key] = value;
            }
            verify(&forge(&h, &payload, &alice()))
        };
        assert!(with("alg", json!("EdDSA")).is_ok(), "legacy alg accepted");
        assert!(with("typ", json!("application/VC+JWT")).is_ok());
        assert!(with("cty", Json::Null).is_ok(), "cty is optional");
        assert!(with("x-unknown", json!(1)).is_ok(), "unknown parameters are ignored");
        for (key, value, message) in [
            ("alg", json!("none"), "`alg`"),
            ("alg", json!("ES256"), "`alg`"),
            ("alg", Json::Null, "`alg`"),
            ("typ", Json::Null, "`typ`"),
            ("typ", json!("JWT"), "`typ`"),
            ("cty", json!("json"), "`cty`"),
            ("crit", json!(["b64"]), "`crit`"),
            ("b64", json!(false), "`b64`"),
            ("kid", Json::Null, "`kid`"),
            ("kid", json!(alice().did().to_string()), "`kid`"),
            ("kid", json!("did:web:example.com#key-1"), "`kid`"),
        ] {
            let err = with(key, value).unwrap_err().to_string();
            assert!(err.contains(message), "{key}: {err}");
        }
    }

    #[test]
    fn payload_checks() {
        let jwt = jwt();
        let (header, payload) = segments(&jwt);
        let with = |edit: &dyn Fn(&mut Json)| {
            let mut p = payload.clone();
            edit(&mut p);
            verify(&forge(&header, &p, &alice()))
        };
        for (edit, message) in [
            (&(|p: &mut Json| p["iss"] = json!("x")) as &dyn Fn(&mut Json), "`iss`"),
            (&|p: &mut Json| p["vc"] = json!({}), "`vc`"),
            (&|p: &mut Json| p["exp"] = json!(1), "`exp`"),
            (&|p: &mut Json| p["proof"] = json!({}), "`proof`"),
            (&|p: &mut Json| _ = p.as_object_mut().unwrap().remove("validFrom"), "validFrom"),
            (&|p: &mut Json| p["@context"] = json!(["https://www.w3.org/ns/credentials/v2"]), "@context"),
            (&|p: &mut Json| p["credentialSubject"]["value"] = json!(0.9), "decimal string"),
        ] {
            let err = with(edit).unwrap_err().to_string();
            assert!(err.contains(message), "{message}: {err}");
        }
    }

    fn web_doc(key: &Keypair) -> DidDocument {
        let id = "did:web:alice.example";
        DidDocument {
            context: None,
            id: id.into(),
            also_known_as: vec![],
            verification_method: vec![crate::did::VerificationMethod::multikey(
                format!("{id}#key-1"),
                id,
                &key.public(),
            )],
            authentication: vec![],
            assertion_method: vec![crate::did::Relationship::Reference("#key-1".into())],
            service: vec![],
            extra: Map::new(),
        }
    }

    #[test]
    fn signs_and_verifies_against_a_did_document() {
        let doc = web_doc(&alice());
        let mut web_atom = atom();
        web_atom.source = doc.id.clone();
        let jwt = sign_atom_as(&web_atom, &alice(), &doc, Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(segments(&jwt).0["kid"], "did:web:alice.example#key-1");
        assert_eq!(claimed_issuer(&jwt).as_deref(), Some("did:web:alice.example"));
        assert_eq!(signed_at(&jwt), web_atom.timestamp);
        let verified = verify_with(&jwt, &doc).unwrap();
        assert_eq!((verified.atom, verified.kid.as_str()), (web_atom.clone(), "did:web:alice.example#key-1"));
        // Not a did:key, so the did:key path refuses it.
        assert!(verify(&jwt).unwrap_err().to_string().contains("`kid`"));
        // A rotated document (new key) no longer verifies it, nor does someone else's.
        assert!(matches!(verify_with(&jwt, &web_doc(&Keypair::from_seed(&[2; 32]))), Err(Error::Verification(_))));
        let mut other = doc.clone();
        other.id = "did:web:mallory.example".into();
        assert!(verify_with(&jwt, &other).is_err());
        // A method of the DID that isn't an assertion key is refused.
        let mut auth_only = doc.clone();
        auth_only.authentication = std::mem::take(&mut auth_only.assertion_method);
        assert!(verify_with(&jwt, &auth_only).is_err());
        // Signing needs the document's DID and one of its assertion keys.
        assert!(sign_atom_as(&atom(), &alice(), &doc, Timestamp::UNIX_EPOCH).is_err());
        assert!(sign_atom_as(&web_atom, &Keypair::from_seed(&[9; 32]), &doc, Timestamp::UNIX_EPOCH).is_err());

        // did:key credentials verify against their own document, and sign the same.
        let key_doc = DidDocument::for_did_key(&alice().did());
        assert_eq!(verify_with(&self::jwt(), &key_doc).unwrap(), verify(&self::jwt()).unwrap());
        assert_eq!(
            sign_atom_as(&atom(), &alice(), &key_doc, "2024-05-01T12:00:01Z".parse().unwrap()).unwrap(),
            self::jwt()
        );
    }

    #[test]
    fn rejects_malformed_jws() {
        let jwt = jwt();
        for bad_jwt in [
            String::new(),
            "a.b".into(),
            format!("{jwt}.extra"),
            format!("{jwt}="),
            jwt.replacen('.', "..", 1),
            format!("e30.{}", jwt.split_once('.').unwrap().1),
            format!("{}.e30.{}", jwt.split('.').next().unwrap(), jwt.rsplit('.').next().unwrap()),
        ] {
            assert!(verify(&bad_jwt).is_err(), "{bad_jwt}");
        }
        let short = format!("{}.{}", jwt.rsplit_once('.').unwrap().0, base64url::encode(&[0; 63]));
        assert!(verify(&short).unwrap_err().to_string().contains("signature"));
        assert!(!looks_like_jwt("{\"a\":1}"));
    }

    /// Signs `header` and `payload` exactly as given, so a test can sign
    /// JSON text that no `Json` value prints (a duplicate key).
    fn forge_text(header: &str, payload: &str, key: &Keypair) -> String {
        let input = format!("{}.{}", base64url::encode(header.as_bytes()), base64url::encode(payload.as_bytes()));
        format!("{input}.{}", base64url::encode(&key.sign(input.as_bytes())))
    }

    /// A signed token with the same claim twice has two readings (first wins
    /// or last wins), so it is rejected rather than read as either.
    #[test]
    fn rejects_a_duplicate_key_in_the_header_or_payload() {
        let (header, payload) = segments(&jwt());
        let (header, payload) = (header.to_string(), payload.to_string());
        // The honest token, re-signed from its own text, still verifies.
        assert_eq!(verify(&forge_text(&header, &payload, &alice())).unwrap().atom, atom());

        let twice = payload.replacen(r#""value":"0.9""#, r#""value":"-1","value":"0.9""#, 1);
        assert_ne!(twice, payload);
        let err = verify(&forge_text(&header, &twice, &alice())).unwrap_err().to_string();
        assert!(err.contains("the payload is not valid: duplicate key `value`"), "{err}");
        let err = api_verify(&forge_text(&header, &twice, &alice()));
        assert!(err.contains("duplicate key `value`"), "{err}");

        let twice = header.replacen(r#""alg":"Ed25519""#, r#""alg":"none","alg":"Ed25519""#, 1);
        assert_ne!(twice, header);
        let err = verify(&forge_text(&twice, &payload, &alice())).unwrap_err().to_string();
        assert!(err.contains("the header is not valid: duplicate key `alg`"), "{err}");
    }

    fn api_verify(jwt: &str) -> String {
        serde_json::to_string(&crate::api::verify_vc_jwt(jwt)).unwrap()
    }

    /// The resolved-issuer path reads the issuer before it verifies, so it
    /// must report the duplicate key too, not a missing `issuer`.
    #[test]
    fn verify_with_a_resolved_issuer_names_a_duplicate_key() {
        let (header, payload) = segments(&jwt());
        let payload = payload.to_string();
        let twice = payload.replacen(r#""value":"0.9""#, r#""value":"-1","value":"0.9""#, 1);
        assert_ne!(twice, payload);
        let forged = forge_text(&header.to_string(), &twice, &alice());
        let resolved = DidDocument::for_did_key(&alice().did()).to_json();
        let result = crate::api::verify_vc_jwt_with(&forged, &resolved);
        assert!(!result.valid);
        let err = result.error.unwrap();
        assert!(err.contains("duplicate key `value`"), "{err}");
    }

    /// `long` is echoed in `err` only as its first `MAX_ECHO_CHARS`
    /// characters and `…`, so the error stays short (#473).
    fn assert_bounded(err: &str, long: &str) {
        use crate::did::MAX_ECHO_CHARS;
        let cut: String = long.chars().take(MAX_ECHO_CHARS).collect();
        assert!(err.contains(&format!("{cut}…")), "{err}");
        assert!(!err.contains(long), "echoed whole: {} chars", err.len());
        assert!(err.chars().count() < 4 * MAX_ECHO_CHARS, "{} chars", err.chars().count());
    }

    /// The issuer is read from the payload before the signature is checked,
    /// and the document's id comes from whoever served it: a mismatch names
    /// both, each cut to the bound (#473).
    #[test]
    fn verify_with_bounds_the_issuer_and_document_id_it_echoes() {
        let long_id = format!("did:web:{}", "d".repeat(10_000));
        let mut doc = DidDocument::for_did_key(&alice().did());
        doc.id.clone_from(&long_id);
        let err = verify_with(&jwt(), &doc).unwrap_err().to_string();
        assert_bounded(&err, &long_id);
        assert!(err.contains(&format!("but the issuer is `{}`", alice().did().as_str())), "{err}");

        let long_issuer = format!("did:web:{}", "i".repeat(10_000));
        let (header, mut payload) = segments(&jwt());
        payload["issuer"] = Json::String(long_issuer.clone());
        let forged = forge(&header, &payload, &alice());
        let key_doc = DidDocument::for_did_key(&alice().did());
        let err = verify_with(&forged, &key_doc).unwrap_err().to_string();
        assert_bounded(&err, &long_issuer);
        assert!(err.contains(&format!("the DID document is for `{}`", key_doc.id)), "{err}");

        // Both long: both cut, still both named.
        let err = verify_with(&forged, &doc).unwrap_err().to_string();
        assert_bounded(&err, &long_id);
        assert_bounded(&err, &long_issuer);
    }

    /// A header `alg` and a duplicate key's name are the JWT's own text,
    /// echoed before the signature is checked: both are cut (#473).
    #[test]
    fn header_and_decode_errors_bound_what_they_echo() {
        let (mut header, payload) = segments(&jwt());
        let long_alg = "A".repeat(10_000);
        header["alg"] = Json::String(long_alg.clone());
        let err = verify(&forge(&header, &payload, &alice())).unwrap_err().to_string();
        assert_bounded(&err, &long_alg);

        let (header, payload) = segments(&jwt());
        let long_key = "k".repeat(10_000);
        let twice = payload.to_string().replacen('{', &format!(r#"{{"{long_key}":1,"{long_key}":2,"#), 1);
        let err = verify(&forge_text(&header.to_string(), &twice, &alice())).unwrap_err().to_string();
        assert!(err.contains("the payload is not valid: duplicate key `k"), "{err}");
        // The decode error is cut whole, so less of the key shows.
        let shown = crate::did::bounded(err.split_once("is not valid: ").unwrap().1).into_owned();
        assert!(err.ends_with(&shown) && shown.ends_with('…'), "{err}");
        assert!(err.chars().count() < 4 * crate::did::MAX_ECHO_CHARS, "{} chars", err.chars().count());
    }

    /// Signing as a document whose id is not the atom's source names both,
    /// each cut to the bound, as `did::sign_atom_as` does (#431, #473).
    #[test]
    fn signing_errors_bound_the_document_id_and_source() {
        let long_id = format!("did:web:{}", "d".repeat(10_000));
        let mut doc = web_doc(&alice());
        doc.id.clone_from(&long_id);
        let err = sign_atom_as(&atom(), &alice(), &doc, Timestamp::UNIX_EPOCH).unwrap_err().to_string();
        assert_bounded(&err, &long_id);
        assert!(err.contains(&format!("atom source `{}`", atom().source)), "{err}");

        let mut long_atom = atom();
        long_atom.source.clone_from(&long_id);
        let err = sign_atom_as(&long_atom, &Keypair::from_seed(&[9; 32]), &doc, Timestamp::UNIX_EPOCH)
            .unwrap_err()
            .to_string();
        assert!(err.contains("is not an assertionMethod key of"), "{err}");
        assert_bounded(&err, &long_id);

        // The did:key signer names the source it refused, cut too.
        let err = sign_atom(&long_atom, &alice(), Timestamp::UNIX_EPOCH).unwrap_err().to_string();
        assert_bounded(&err, &long_id);
    }

    /// Two more echoes, each cut to the bound (#473): `verify` checks the
    /// payload's issuer against the `kid` only after the signature, so any
    /// did:key holder can sign a token naming a long issuer; and signing
    /// an atom with a long source as a document that is not its DID.
    #[test]
    fn source_mismatch_errors_bound_a_long_source() {
        let long_issuer = format!("did:web:{}", "i".repeat(10_000));
        let (header, mut payload) = segments(&jwt());
        payload["issuer"] = Json::String(long_issuer.clone());
        let err = verify(&forge(&header, &payload, &alice())).unwrap_err().to_string();
        assert!(err.contains("did not sign this credential"), "{err}");
        assert!(err.contains(&format!("(signed by `{}`)", alice().did().as_str())), "{err}");
        assert_bounded(&err, &long_issuer);

        let doc = web_doc(&alice());
        let mut long_atom = atom();
        long_atom.source.clone_from(&long_issuer);
        let err = sign_atom_as(&long_atom, &alice(), &doc, Timestamp::UNIX_EPOCH).unwrap_err().to_string();
        assert!(err.ends_with(&format!("is not `{}`", doc.id)), "{err}");
        assert_bounded(&err, &long_issuer);
    }

    /// A relative `kid` (`#key-1`) resolves against the document, but names
    /// no DID: the refusal says so, rather than naming an empty signer (#478).
    #[test]
    fn a_relative_kid_is_refused_naming_the_kid() {
        let doc = web_doc(&alice());
        let (mut header, mut payload) = segments(&jwt());
        payload["issuer"] = json!(doc.id);
        header["kid"] = json!("#key-1");
        let err = verify_with(&forge(&header, &payload, &alice()), &doc).unwrap_err();
        assert!(matches!(err, Error::Verification(_)), "{err}");
        let err = err.to_string();
        assert_eq!(
            err,
            format!(
                "verification failed: issuer `{}` did not sign this credential: the `kid` `#key-1` names no DID",
                doc.id
            )
        );

        // A long relative `kid` is cut to the bound.
        let long_kid = format!("#{}", "k".repeat(10_000));
        let mut long_doc = doc.clone();
        long_doc.verification_method[0].id = format!("{}{long_kid}", doc.id);
        long_doc.assertion_method = vec![crate::did::Relationship::Reference(long_kid.clone())];
        header["kid"] = json!(long_kid);
        let err = verify_with(&forge(&header, &payload, &alice()), &long_doc).unwrap_err().to_string();
        assert!(err.contains("names no DID"), "{err}");
        assert_bounded(&err, &long_kid);
    }
}
