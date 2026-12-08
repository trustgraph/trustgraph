//! Which DID version a signature is checked against (#271).
//!
//! - S-3: a credential's `validFrom` is tied to its proof's `created`. A
//!   `did:webvh` credential is checked at the later of the two, so the
//!   holder of a rotated-out key (or of a deactivated DID's key) can't sign
//!   with an old `created` and a far-future `validFrom`.
//! - S-13: in a proof set, `created` comes from the `eddsa-jcs-2022` proof,
//!   the one verification checks, so a pre-rotation credential in a proof
//!   set still verifies, and the "before the DID existed" check still runs.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use jiff::Timestamp;
use serde_json::{Map, Value as Json, json};
use trustgraph_core::did::webvh::{self, DidLog};
use trustgraph_core::did::{self, Resolved};
use trustgraph_core::feed::{self, FeedIndex};
use trustgraph_core::{Error, Keypair, Result, TrustAtom, api, credential};

fn key(n: u8) -> Keypair {
    Keypair::from_seed(&[n; 32])
}

fn t(s: &str) -> Timestamp {
    s.parse().unwrap()
}

const CREATED: &str = "2026-01-01T00:00:00Z";
const ROTATED: &str = "2026-02-01T00:00:00Z";
const BEFORE_ROTATION: &str = "2026-01-15T00:00:00Z";
const NOW: &str = "2026-03-01T00:00:00Z";

/// A did:webvh made with key 1 at [`CREATED`], rotated to key 2 at
/// [`ROTATED`]: the DID, its log text, and the verified log.
fn rotated() -> (String, String, DidLog) {
    let (did, log) = webvh::create_identity("example.com:dids:alice", &key(1), &[], false, t(CREATED)).unwrap();
    let log = webvh::rotate_identity(&did, &log, &key(1), &key(2), None, t(ROTATED)).unwrap();
    let verified = webvh::verify_log(&did, &log, None, Some(t(NOW))).unwrap();
    (did, log, verified)
}

fn atom(did: &str, valid_from: &str) -> TrustAtom {
    TrustAtom::new(did, "https://sushi.example")
        .with_content("sushi")
        .with_value("1".parse().unwrap())
        .with_timestamp(t(valid_from))
}

/// Signs `atom` with key 1, the key in force at [`BEFORE_ROTATION`], with
/// that `created`: what the holder of the rotated-out key can make.
fn signed_with_old_key(log: &DidLog, atom: &TrustAtom) -> Json {
    let old = log.document_at(Some(t(BEFORE_ROTATION))).unwrap();
    did::sign_atom_as(atom, &key(1), &old, t(BEFORE_ROTATION)).unwrap()
}

/// Verifies `credential` the way every caller does: against the document
/// [`Resolved::document_for`] picks.
fn verify(credential: &Json, log: &DidLog) -> Result<TrustAtom> {
    let resolved = Resolved::Log(log.clone());
    did::verify_atom_with(credential, &resolved.document_for(credential)?)
}

#[test]
fn a_rotated_out_key_cannot_forward_date_a_statement() {
    let (did, log_text, log) = rotated();
    let forged = signed_with_old_key(&log, &atom(&did, "2099-01-01T00:00:00Z"));
    assert_eq!(did::proof_created(&forged), Some(t(BEFORE_ROTATION)));
    assert_eq!(did::signed_at(&forged), Some(t("2099-01-01T00:00:00Z")));
    let err = verify(&forged, &log).unwrap_err();
    assert!(matches!(err, Error::Verification(_)), "{err}");

    // The JS/WebAssembly entry point (`verifyWith`) refuses it too.
    let result = api::verify_with(&forged, &json!({ "didLog": log_text }));
    assert!(!result.valid, "{result:?}");
}

#[test]
fn statements_dated_before_the_rotation_still_verify() {
    let (did, log_text, log) = rotated();
    // validFrom == created, and a backdated validFrom: `created` picks the version.
    for valid_from in [BEFORE_ROTATION, CREATED, "2020-01-01T00:00:00Z"] {
        let credential = signed_with_old_key(&log, &atom(&did, valid_from));
        assert_eq!(did::signed_at(&credential), Some(t(BEFORE_ROTATION)), "{valid_from}");
        assert_eq!(verify(&credential, &log).unwrap(), atom(&did, valid_from));
        assert!(api::verify_with(&credential, &json!({ "didLog": log_text })).valid, "{valid_from}");
    }
    // The new key signs statements dated after the rotation as before.
    let new = log.document_at(None).unwrap();
    let credential = did::sign_atom_as(&atom(&did, NOW), &key(2), &new, t(NOW)).unwrap();
    assert_eq!(verify(&credential, &log).unwrap(), atom(&did, NOW));
}

#[test]
fn the_boundary_is_the_rotation_time() {
    let (did, _, log) = rotated();
    let last_old_second = signed_with_old_key(&log, &atom(&did, "2026-01-31T23:59:59Z"));
    assert!(verify(&last_old_second, &log).is_ok());
    let at_rotation = signed_with_old_key(&log, &atom(&did, ROTATED));
    assert!(matches!(verify(&at_rotation, &log), Err(Error::Verification(_))));
}

#[test]
fn a_deactivated_did_cannot_be_forward_dated_into() {
    let (did, log) = webvh::create_identity("example.com", &key(1), &[], false, t(CREATED)).unwrap();
    let state = webvh::verify_log(&did, &log, None, None).unwrap().latest().state.clone();
    let mut parameters = Map::new();
    parameters.insert("deactivated".into(), json!(true));
    let log = webvh::append(&did, &log, state, parameters, t(ROTATED), &key(1)).unwrap();
    let log = webvh::verify_log(&did, &log, None, None).unwrap();

    let before = signed_with_old_key(&log, &atom(&did, BEFORE_ROTATION));
    assert!(verify(&before, &log).is_ok(), "signed and dated before the deactivation");
    let after = signed_with_old_key(&log, &atom(&did, "2099-01-01T00:00:00Z"));
    let err = verify(&after, &log).unwrap_err().to_string();
    assert!(err.contains("deactivated"), "{err}");
}

#[test]
fn did_key_credentials_are_unaffected() {
    // A did:key has one key forever: there is no version to pick, and a
    // forward-dated statement verifies as before.
    let did = key(1).did();
    let credential = credential::sign_atom(&atom(did.as_str(), "2099-01-01T00:00:00Z"), &key(1), t(CREATED)).unwrap();
    assert_eq!(did::signed_at(&credential), Some(t("2099-01-01T00:00:00Z")));
    assert!(credential::verify_atom(&credential).is_ok());
    let resolved = Resolved::did_key(&did);
    assert!(did::verify_atom_with(&credential, &resolved.document_for(&credential).unwrap()).is_ok());
}

#[test]
fn a_rotated_out_key_cannot_forward_date_a_feed_index() {
    let (did, _, log) = rotated();
    let index = FeedIndex {
        owner: did.clone(),
        updated: t("2099-01-01T00:00:00Z"),
        atom_count: 0,
        atoms_digest: feed::digest(""),
    };
    let old = log.document_at(Some(t(BEFORE_ROTATION))).unwrap();
    let forged = did::sign_as(&index.to_credential(), &key(1), &old, t(BEFORE_ROTATION)).unwrap();
    let err = feed::verify_with(&forged, "", &Resolved::Log(log.clone())).unwrap_err();
    assert!(matches!(err, Error::Verification(_)), "{err}");

    // Dated before the rotation, the same key's index verifies.
    let index = FeedIndex { updated: t(BEFORE_ROTATION), ..index };
    let genuine = did::sign_as(&index.to_credential(), &key(1), &old, t(BEFORE_ROTATION)).unwrap();
    assert!(feed::verify_with(&genuine, "", &Resolved::Log(log)).is_ok());
}

/// A proof from another suite, to put beside ours in a proof set.
fn other_suite_proof() -> Json {
    json!({
        "type": "DataIntegrityProof",
        "cryptosuite": "ecdsa-jcs-2019",
        "created": "2099-01-01T00:00:00Z",
        "verificationMethod": "did:example:other#key",
        "proofPurpose": "assertionMethod",
        "proofValue": "z111"
    })
}

fn in_proof_set(credential: &Json) -> Json {
    let mut set = credential.clone();
    set["proof"] = json!([other_suite_proof(), credential["proof"]]);
    set
}

#[test]
fn proof_created_reads_the_eddsa_jcs_proof_of_a_proof_set() {
    let (did, _, log) = rotated();
    let credential = signed_with_old_key(&log, &atom(&did, BEFORE_ROTATION));
    let set = in_proof_set(&credential);
    assert_eq!(did::proof_created(&set), Some(t(BEFORE_ROTATION)));
    assert_eq!(did::signed_at(&set), Some(t(BEFORE_ROTATION)));

    // No single eddsa-jcs-2022 proof: no time (verification fails anyway).
    let mut two = credential.clone();
    two["proof"] = json!([credential["proof"], credential["proof"]]);
    assert_eq!(did::proof_created(&two), None);
    let mut none = credential.clone();
    none["proof"] = json!([other_suite_proof()]);
    assert_eq!(did::proof_created(&none), None);
    // No `created`: the latest version, as before.
    let mut undated = credential.clone();
    undated["proof"].as_object_mut().unwrap().remove("created");
    assert_eq!(did::proof_created(&undated), None);
    assert_eq!(did::signed_at(&undated), None);
}

#[test]
fn a_pre_rotation_credential_in_a_proof_set_verifies() {
    let (did, log_text, log) = rotated();
    let set = in_proof_set(&signed_with_old_key(&log, &atom(&did, BEFORE_ROTATION)));
    assert_eq!(verify(&set, &log).unwrap(), atom(&did, BEFORE_ROTATION));
    assert!(api::verify_with(&set, &json!({ "didLog": log_text })).valid);

    // Forward-dated, it is refused in a proof set too.
    let forged = in_proof_set(&signed_with_old_key(&log, &atom(&did, "2099-01-01T00:00:00Z")));
    assert!(verify(&forged, &log).is_err());
}

#[test]
fn a_proof_set_signed_before_the_did_existed_is_refused() {
    let (did, _, log) = rotated();
    let doc = log.document_at(Some(t(BEFORE_ROTATION))).unwrap();
    let early =
        did::sign_atom_as(&atom(&did, "2025-01-01T00:00:00Z"), &key(1), &doc, t("2025-01-01T00:00:00Z")).unwrap();
    for credential in [early.clone(), in_proof_set(&early)] {
        let err = Resolved::Log(log.clone()).document_for(&credential).unwrap_err().to_string();
        assert!(err.contains("did not exist yet"), "{err}");
    }
}
