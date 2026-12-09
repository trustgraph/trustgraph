//! did:webvh parameters that later versions inherit (`updateKeys`,
//! `nextKeyHashes`, `watchers`): versions share one copy of each list
//! rather than copying it, and checking pre-rotation stays cheap for long
//! lists (#300).
//!
//! The logs here are built by hand from the public API, so that one entry
//! can carry lists far longer than `create` and `append` callers use.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Map, Value as Json, json};
use trustgraph_core::did::webvh::{self, DidLog, METHOD_V1_0, SCID_PLACEHOLDER};
use trustgraph_core::{Keypair, canonical, credential};

fn key(n: u32) -> Keypair {
    let mut seed = [9u8; 32];
    seed[..4].copy_from_slice(&n.to_be_bytes());
    Keypair::from_seed(&seed)
}

fn time(second: u64) -> Timestamp {
    Timestamp::from_second(1_767_225_600 + i64::try_from(second).unwrap()).unwrap()
}

fn json_hash(value: &Json) -> String {
    webvh::hash(canonical::to_string(value).unwrap().as_bytes())
}

fn signed_line(mut entry: Map<String, Json>, signer: &Keypair, created: Timestamp) -> String {
    let proof = credential::sign(&Json::Object(entry.clone()), signer, created).unwrap()["proof"].take();
    entry.insert("proof".into(), json!([proof]));
    serde_json::to_string(&entry).unwrap()
}

/// A log, as `did.jsonl` text, and its DID.
struct Log {
    did: String,
    text: String,
}

impl Log {
    fn verify(&self) -> DidLog {
        webvh::verify_log(&self.did, &self.text, None, None).unwrap()
    }
}

/// A log with one entry per item of `entries`: the parameters that entry
/// sets (beyond `method`, `scid` and the first `updateKeys`), and the key
/// that signs it. The first entry's signer is its update key.
fn log(entries: &[(Json, &Keypair)]) -> Log {
    let (first_parameters, controller) = &entries[0];
    let template = format!("did:webvh:{SCID_PLACEHOLDER}:example.com");
    let mut parameters = json!({
        "method": METHOD_V1_0,
        "scid": SCID_PLACEHOLDER,
        "updateKeys": [controller.public().to_multibase()],
    });
    parameters.as_object_mut().unwrap().extend(first_parameters.as_object().unwrap().clone());
    let preliminary = json!({
        "versionId": SCID_PLACEHOLDER,
        "versionTime": time(0).to_string(),
        "parameters": parameters,
        "state": webvh::identity_document(&template, &controller.public(), 1),
    });
    let scid = json_hash(&preliminary);
    let mut entry: Map<String, Json> =
        serde_json::from_str(&serde_json::to_string(&preliminary).unwrap().replace(SCID_PLACEHOLDER, &scid)).unwrap();
    let did = entry["state"]["id"].as_str().unwrap().to_owned();
    let state = entry["state"].clone();
    let mut version_id = format!("1-{}", json_hash(&Json::Object(entry.clone())));
    entry.insert("versionId".into(), json!(version_id));
    let mut lines = vec![signed_line(entry, controller, time(0))];
    for (number, (parameters, signer)) in entries.iter().enumerate().skip(1) {
        let number = number + 1;
        let at = time(number as u64);
        let mut entry = Map::new();
        entry.insert("versionId".into(), json!(version_id));
        entry.insert("versionTime".into(), json!(at.to_string()));
        entry.insert("parameters".into(), parameters.clone());
        entry.insert("state".into(), state.clone());
        version_id = format!("{number}-{}", json_hash(&Json::Object(entry.clone())));
        entry.insert("versionId".into(), json!(version_id));
        lines.push(signed_line(entry, signer, at));
    }
    Log { did, text: lines.iter().flat_map(|l| [l.as_str(), "\n"]).collect() }
}

fn watchers(count: usize) -> Json {
    json!((0..count).map(|n| format!("https://watcher-{n}.example")).collect::<Vec<_>>())
}

/// Versions that do not change `updateKeys`, `nextKeyHashes` or
/// `watchers` share the list in force, rather than each holding a copy.
#[test]
fn versions_share_the_lists_they_inherit() {
    let controller = key(0);
    let mut entries = vec![(json!({ "watchers": watchers(3) }), &controller)];
    entries.extend((0..4).map(|_| (json!({}), &controller)));
    // Pre-rotation: the committed key takes over and commits to the next.
    let (next, after) = (key(1), key(2));
    entries.push((json!({ "nextKeyHashes": [webvh::next_key_hash(&next.public())] }), &controller));
    entries.push((
        json!({
            "updateKeys": [next.public().to_multibase()],
            "nextKeyHashes": [webvh::next_key_hash(&after.public())],
        }),
        &next,
    ));
    let verified = log(&entries).verify();
    let versions = &verified.versions;
    assert_eq!(versions.len(), 7);

    let first = &versions[0].parameters;
    for version in &versions[1..] {
        let parameters = &version.parameters;
        assert_eq!(parameters.watchers.as_ptr(), first.watchers.as_ptr(), "watchers, {}", version.version_id);
    }
    for version in &versions[1..6] {
        let parameters = &version.parameters;
        assert_eq!(parameters.update_keys.as_ptr(), first.update_keys.as_ptr(), "updateKeys, {}", version.version_id);
    }
    let (set, kept) = (&versions[5].parameters, &versions[6].parameters);
    assert_eq!(set.next_key_hashes.len(), 1);
    assert_ne!(kept.update_keys.as_ptr(), set.update_keys.as_ptr(), "the last entry set new update keys");
}

/// A long `watchers` list set in the second entry and inherited by every
/// later version. Copying it into each version cost entries × watchers. The bound compares
/// against the same log with the list set in the last entry instead (the
/// same bytes to parse, hash and sign, but nothing inherits it), measured
/// in the same run, so a slow CI runner does not trip it.
#[test]
fn inheriting_a_long_list_is_cheap() {
    const ENTRIES: usize = 1_000;
    const WATCHERS: usize = 100_000;
    let controller = key(0);
    let with_list_at = |index: usize| {
        let entries: Vec<(Json, &Keypair)> = (0..ENTRIES)
            .map(|n| (if n == index { json!({ "watchers": watchers(WATCHERS) }) } else { json!({}) }, &controller))
            .collect();
        log(&entries)
    };
    let (inherited, baseline) = (with_list_at(1), with_list_at(ENTRIES - 1));
    let timed = |log: &Log| {
        let started = Instant::now();
        let verified = log.verify();
        assert_eq!(verified.parameters().watchers.len(), WATCHERS);
        started.elapsed()
    };

    let baseline = timed(&baseline);
    let inherited = timed(&inherited);
    assert!(
        inherited < baseline * 2 + Duration::from_millis(200),
        "verifying took {inherited:?}, against {baseline:?} with the list set last"
    );
}

/// Pre-rotation with long lists: an entry commits to many key hashes, and
/// the next sets many update keys, each of which must be committed to.
/// Scanning the commitments for each key cost keys × hashes. The bound
/// compares against the same log with the committed hash first in the list
/// instead of last (the same bytes; a scan finds it at once), measured in
/// the same run.
#[test]
fn checking_pre_rotation_with_long_lists_is_cheap() {
    const KEYS: usize = 4_000;
    const HASHES: usize = 80_000;
    let (controller, next) = (key(0), key(1));
    let committed = webvh::next_key_hash(&next.public());
    let with_commitment_at = |index: usize| {
        let mut hashes: Vec<String> = (1..HASHES).map(|n| webvh::hash(&n.to_be_bytes())).collect();
        hashes.insert(index, committed.clone());
        log(&[
            (json!({ "nextKeyHashes": hashes }), &controller),
            (json!({ "updateKeys": vec![next.public().to_multibase(); KEYS], "nextKeyHashes": [] }), &next),
        ])
    };
    let (last, first) = (with_commitment_at(HASHES - 1), with_commitment_at(0));
    let timed = |log: &Log| {
        let started = Instant::now();
        let verified = log.verify();
        assert_eq!(verified.parameters().update_keys.len(), KEYS);
        started.elapsed()
    };

    let baseline = timed(&first);
    let scanned = timed(&last);
    assert!(
        scanned < baseline * 2 + Duration::from_millis(200),
        "verifying took {scanned:?}, against {baseline:?} with the committed hash first"
    );
}
