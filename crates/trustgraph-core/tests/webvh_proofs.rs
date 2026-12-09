//! did:webvh entry proofs: an entry may carry at most
//! `webvh::MAX_ENTRY_PROOFS` proofs, and one with more is rejected before
//! any proof is checked, so a large entry signed many times stays cheap to
//! reject (#311).

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Map, Value as Json, json};
use trustgraph_core::did::webvh::{self, MAX_ENTRY_PROOFS, SCID_PLACEHOLDER};
use trustgraph_core::{Keypair, credential};

fn key(n: u32) -> Keypair {
    let mut seed = [5u8; 32];
    seed[..4].copy_from_slice(&n.to_be_bytes());
    Keypair::from_seed(&seed)
}

fn time() -> Timestamp {
    Timestamp::from_second(1_767_225_600).unwrap()
}

/// A one-entry log whose update keys are `keys`, signed by the first, with
/// `watchers` watcher URLs to make the entry as large as a test needs.
/// Returns the DID and the entry (with its one proof).
fn entry(keys: &[Keypair], watchers: usize) -> (String, Map<String, Json>) {
    let template = format!("did:webvh:{SCID_PLACEHOLDER}:example.com");
    let state = webvh::identity_document(&template, &keys[0].public(), 1);
    let mut parameters = Map::new();
    parameters.insert("updateKeys".into(), json!(keys.iter().map(|k| k.public().to_multibase()).collect::<Vec<_>>()));
    if watchers > 0 {
        let urls: Vec<String> = (0..watchers).map(|n| format!("https://watcher-{n}.example")).collect();
        parameters.insert("watchers".into(), json!(urls));
    }
    let (did, log) = webvh::create(state, parameters, time(), &keys[0]).unwrap();
    (did, serde_json::from_str(log.trim_end()).unwrap())
}

/// `entry` with `proofs` as its proof array, as `did.jsonl` text.
fn with_proofs(entry: &Map<String, Json>, proofs: Vec<Json>) -> String {
    let mut entry = entry.clone();
    entry.insert("proof".into(), Json::Array(proofs));
    format!("{}\n", serde_json::to_string(&entry).unwrap())
}

/// An entry signed by `MAX_ENTRY_PROOFS` authorized keys, one proof each,
/// verifies.
#[test]
fn an_entry_at_the_cap_verifies() {
    let keys: Vec<Keypair> = (0..u32::try_from(MAX_ENTRY_PROOFS).unwrap()).map(key).collect();
    let (did, signed) = entry(&keys, 0);
    let mut unsigned = signed.clone();
    unsigned.remove("proof");
    let proofs: Vec<Json> = keys
        .iter()
        .map(|k| credential::sign(&Json::Object(unsigned.clone()), k, time()).unwrap()["proof"].take())
        .collect();
    let log = with_proofs(&signed, proofs);
    let verified = webvh::verify_log(&did, &log, None, None).unwrap();
    assert_eq!(verified.versions.len(), 1);
}

/// One proof over the cap is rejected, before any proof is checked: the
/// proofs here are empty objects, which would fail as proofs, and the error
/// names the cap instead.
#[test]
fn an_entry_over_the_cap_is_rejected_before_its_proofs_are_checked() {
    let (did, signed) = entry(&[key(0)], 0);
    let log = with_proofs(&signed, vec![json!({}); MAX_ENTRY_PROOFS + 1]);
    let err = webvh::verify_log(&did, &log, None, None).unwrap_err().to_string();
    assert!(
        err.contains(&format!("{} proofs, more than the limit of {MAX_ENTRY_PROOFS}", MAX_ENTRY_PROOFS + 1)),
        "{err}"
    );
    assert!(!err.contains("entry proof"), "{err}");
}

/// A large entry carrying its one valid proof thousands of times. Each
/// proof is checked over the whole entry, so verifying them all cost the
/// entry's size times the proof count. The bound compares against the same
/// entry with its one proof (the same entry bytes to parse, hash and
/// check), measured in the same run, so a slow CI runner does not trip it.
#[test]
fn a_large_entry_signed_many_times_is_cheap_to_reject() {
    const WATCHERS: usize = 20_000;
    const PROOFS: usize = 2_000;
    let (did, signed) = entry(&[key(0)], WATCHERS);
    let proof = signed["proof"][0].clone();
    let (single, repeated) = (with_proofs(&signed, vec![proof.clone()]), with_proofs(&signed, vec![proof; PROOFS]));

    let started = Instant::now();
    let verified = webvh::verify_log(&did, &single, None, None).unwrap();
    assert_eq!(verified.parameters().watchers.len(), WATCHERS);
    let baseline = started.elapsed();

    let started = Instant::now();
    let err = webvh::verify_log(&did, &repeated, None, None).unwrap_err().to_string();
    let rejected = started.elapsed();
    assert!(err.contains("more than the limit"), "{err}");
    assert!(
        rejected < baseline * 2 + Duration::from_millis(200),
        "rejecting took {rejected:?}, against {baseline:?} to verify the entry with one proof"
    );
}

/// Every proof is checked, not only the first: an entry whose first proof
/// is valid is rejected when a later one is forged, or made by a key that
/// is not an update key.
#[test]
fn every_proof_of_an_entry_is_checked() {
    let (did, signed) = entry(&[key(0)], 0);
    let valid = signed["proof"][0].clone();
    let mut unsigned = signed.clone();
    unsigned.remove("proof");

    let mut forged = valid.clone();
    forged["created"] = json!("2026-01-01T00:00:01Z");
    let unauthorized = credential::sign(&Json::Object(unsigned), &key(1), time()).unwrap()["proof"].take();
    for (case, second, expected) in
        [("forged", forged, "entry proof"), ("unauthorized", unauthorized, "not an authorized update key")]
    {
        let log = with_proofs(&signed, vec![valid.clone(), second]);
        let err = webvh::verify_log(&did, &log, None, None).unwrap_err().to_string();
        assert!(err.contains(expected), "{case}: {err}");
    }
}
