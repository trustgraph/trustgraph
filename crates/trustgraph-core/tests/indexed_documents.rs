//! A DID document indexed once ([`IndexedDocument`]) answers every
//! signature exactly as the per-call checks do ([`did::verify_atom_with`],
//! [`jose::verify_with`]): the same atom, or the same error kind and
//! message, for valid, forged and malformed input alike (#361). Callers
//! that check a stream of signatures by one issuer keep one, so each costs
//! one lookup however many keys the issuer's document lists.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Value as Json, json};
use trustgraph_core::did::{self, DidDocument, IndexedDocument};
use trustgraph_core::{Keypair, TrustAtom, jose};

const DID: &str = "did:web:alice.example";

fn alice() -> Keypair {
    Keypair::from_seed(&[1; 32])
}

/// `DID`'s document: `#key-1` (alice) is an assertion key; `#auth` only
/// authenticates; `#missing` is listed but not defined; `extra` more keys
/// are listed ahead of them all.
fn document(extra: usize) -> DidDocument {
    let other = Keypair::from_seed(&[8; 32]).public().to_multibase();
    let mut methods: Vec<Json> = (0..extra)
        .map(|n| json!({ "id": format!("#other-{n}"), "type": "Multikey", "publicKeyMultibase": other }))
        .collect();
    methods.push(json!({ "id": "#key-1", "type": "Multikey", "publicKeyMultibase": alice().public().to_multibase() }));
    methods.push(json!({ "id": "#auth", "type": "Multikey", "publicKeyMultibase": other }));
    let mut listed: Vec<Json> = (0..extra).map(|n| json!(format!("#other-{n}"))).collect();
    listed.extend([json!("#key-1"), json!("#missing")]);
    DidDocument::from_json(&json!({
        "id": DID,
        "verificationMethod": methods,
        "authentication": ["#auth"],
        "assertionMethod": listed,
    }))
    .unwrap()
}

fn atom(n: usize) -> TrustAtom {
    TrustAtom::new(DID, format!("https://example.com/{n}")).with_content("sushi").with_value("0.9".parse().unwrap())
}

/// Signed credentials, valid and not, each as the per-call check sees it.
fn credentials(doc: &DidDocument) -> Vec<Json> {
    let signed = did::sign_atom_as(&atom(0), &alice(), doc, Timestamp::UNIX_EPOCH).unwrap();
    let edit = |f: &dyn Fn(&mut Json)| {
        let mut json = signed.clone();
        f(&mut json);
        json
    };
    vec![
        signed.clone(),
        did::sign_atom_as(&atom(1), &alice(), doc, Timestamp::UNIX_EPOCH).unwrap(),
        edit(&|j| j["credentialSubject"]["value"] = json!("-1")),
        edit(&|j| j["issuer"] = json!("did:web:mallory.example")),
        edit(&|j| j["proof"]["verificationMethod"] = json!("#key-1")),
        edit(&|j| j["proof"]["verificationMethod"] = json!(format!("{DID}#auth"))),
        edit(&|j| j["proof"]["verificationMethod"] = json!(format!("{DID}#missing"))),
        edit(&|j| j["proof"]["verificationMethod"] = json!(format!("{DID}#absent"))),
        edit(&|j| j["proof"]["verificationMethod"] = json!("did:web:mallory.example#key-1")),
        edit(&|j| j["proof"]["proofValue"] = json!("zzz")),
        edit(&|j| _ = j.as_object_mut().unwrap().remove("proof")),
        json!("not a credential"),
        json!({}),
    ]
}

/// The JWT counterparts: valid, re-signed by someone else, and broken.
fn jwts(doc: &DidDocument) -> Vec<String> {
    let jwt = jose::sign_atom_as(&atom(0), &alice(), doc, Timestamp::UNIX_EPOCH).unwrap();
    let mut forged = jwt.clone();
    forged.replace_range(forged.len() - 4.., "AAAA");
    let mut mallory = doc.clone();
    mallory.id = "did:web:mallory.example".into();
    let mut mallory_atom = atom(0);
    mallory_atom.source.clone_from(&mallory.id);
    vec![
        jwt,
        jose::sign_atom_as(&atom(1), &alice(), doc, Timestamp::UNIX_EPOCH).unwrap(),
        forged,
        jose::sign_atom_as(&mallory_atom, &alice(), &mallory, Timestamp::UNIX_EPOCH).unwrap(),
        "not.a.jwt".into(),
        String::new(),
    ]
}

/// The same results, and the same error kinds and messages, from a
/// document indexed once and reused as from the per-call checks: for an
/// issuer's own document, a rotated one, and someone else's.
#[test]
fn an_indexed_document_answers_as_the_per_call_checks_do() {
    let doc = document(3);
    let mut rotated = doc.clone();
    rotated.verification_method.retain(|m| m.id != "#key-1");
    rotated.verification_method.push(did::VerificationMethod::multikey(
        "#key-1",
        DID,
        &Keypair::from_seed(&[2; 32]).public(),
    ));
    let mut mallory = doc.clone();
    mallory.id = "did:web:mallory.example".into();
    let mut auth_only = doc.clone();
    auth_only.authentication = std::mem::take(&mut auth_only.assertion_method);

    let (credentials, jwts) = (credentials(&doc), jwts(&doc));
    for against in [doc, rotated, mallory, auth_only] {
        let indexed = IndexedDocument::new(against.clone());
        assert_eq!(indexed.document(), &against);
        for round in 0..2 {
            for credential in &credentials {
                let (once, per_call) = (indexed.verify_atom(credential), did::verify_atom_with(credential, &against));
                assert_eq!(format!("{once:?}"), format!("{per_call:?}"), "round {round}: {credential}");
            }
            for jwt in &jwts {
                let (once, per_call) = (jose::verify_indexed(jwt, &indexed), jose::verify_with(jwt, &against));
                assert_eq!(format!("{once:?}"), format!("{per_call:?}"), "round {round}: {jwt}");
            }
            for id in ["#key-1", "#auth", "#missing", "#absent", "#other-0", "did:web:mallory.example#key-1", ""] {
                let (once, per_call) = (indexed.assertion_key(id), against.assertion_key(id));
                assert_eq!(format!("{once:?}"), format!("{per_call:?}"), "round {round}: {id}");
            }
        }
    }
    // The valid ones are valid, and the rest are not.
    let indexed = IndexedDocument::new(document(3));
    let valid: Vec<bool> = credentials.iter().map(|c| indexed.verify_atom(c).is_ok()).collect();
    assert_eq!(valid.iter().filter(|&&v| v).count(), 2, "{valid:?}");
    let valid: Vec<bool> = jwts.iter().map(|j| jose::verify_indexed(j, &indexed).is_ok()).collect();
    assert_eq!(valid, [true, true, false, false, false, false]);
}

/// Keys listed ahead of the signing key in the issuer's document.
const ENTRIES: usize = 20_000;
/// Signatures checked against one document.
const SIGNATURES: usize = 200;

/// Checks `SIGNATURES` credentials and as many JWTs against one indexed
/// document, and returns how long that took.
fn timed(doc: &DidDocument) -> Duration {
    let signer = document(0);
    let credential = did::sign_atom_as(&atom(0), &alice(), &signer, Timestamp::UNIX_EPOCH).unwrap();
    let jwt = jose::sign_atom_as(&atom(0), &alice(), &signer, Timestamp::UNIX_EPOCH).unwrap();
    let started = Instant::now();
    let indexed = IndexedDocument::new(doc.clone());
    for _ in 0..SIGNATURES {
        indexed.verify_atom(&credential).unwrap();
        jose::verify_indexed(&jwt, &indexed).unwrap();
    }
    started.elapsed()
}

/// Against an indexed document, a long key list costs once, not once per
/// signature: checking a stream of signatures against a document listing
/// `ENTRIES` keys ahead of the signing key costs about what it does against
/// a one-key document, measured in the same run (so a slow runner does not
/// trip it). Indexing per signature cost signatures × entries (#361).
#[test]
fn a_long_key_list_is_indexed_once_not_per_signature() {
    let baseline = timed(&document(0));
    let lengthened = timed(&document(ENTRIES));
    assert!(
        lengthened < baseline * 2 + Duration::from_millis(200),
        "checking took {lengthened:?}, against {baseline:?} with a one-key document"
    );
}
