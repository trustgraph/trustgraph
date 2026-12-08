//! did:webvh witness approvals (`did-witness.json`): which approvals count,
//! and that checking them stays cheap for large, attacker-made inputs
//! (#274).
//!
//! The logs here are built by hand from the public API, because `create`
//! and `append` refuse logs with witnesses (they verify without a
//! `did-witness.json`).

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Map, Value as Json, json};
use trustgraph_core::did::webvh::{self, METHOD_V1_0, SCID_PLACEHOLDER};
use trustgraph_core::{Keypair, canonical, credential};

fn key(n: u32) -> Keypair {
    let mut seed = [7u8; 32];
    seed[..4].copy_from_slice(&n.to_be_bytes());
    Keypair::from_seed(&seed)
}

fn time(second: u64) -> Timestamp {
    Timestamp::from_second(1_767_225_600 + i64::try_from(second).unwrap()).unwrap()
}

fn json_hash(value: &Json) -> String {
    webvh::hash(canonical::to_string(value).unwrap().as_bytes())
}

fn sign(document: &Json, signer: &Keypair, created: Timestamp) -> Json {
    credential::sign(document, signer, created).unwrap()["proof"].take()
}

/// A witnessed log, as `did.jsonl` lines, and its version ids.
struct Log {
    did: String,
    lines: Vec<String>,
    version_ids: Vec<String>,
}

impl Log {
    fn text(&self) -> String {
        self.lines.iter().flat_map(|l| [l.as_str(), "\n"]).collect()
    }
}

fn signed_line(mut entry: Map<String, Json>, signer: &Keypair, created: Timestamp) -> String {
    let proof = sign(&Json::Object(entry.clone()), signer, created);
    entry.insert("proof".into(), json!([proof]));
    serde_json::to_string(&entry).unwrap()
}

/// A log of `versions` entries; the first sets `witness` and the rest
/// change nothing.
fn witnessed_log(witness: &Json, versions: usize) -> Log {
    let controller = key(0);
    let template = format!("did:webvh:{SCID_PLACEHOLDER}:example.com");
    let state = webvh::identity_document(&template, &controller.public(), 1);
    let preliminary = json!({
        "versionId": SCID_PLACEHOLDER,
        "versionTime": time(0).to_string(),
        "parameters": {
            "method": METHOD_V1_0,
            "scid": SCID_PLACEHOLDER,
            "updateKeys": [controller.public().to_multibase()],
            "witness": witness,
        },
        "state": state,
    });
    let scid = json_hash(&preliminary);
    let mut entry: Map<String, Json> =
        serde_json::from_str(&serde_json::to_string(&preliminary).unwrap().replace(SCID_PLACEHOLDER, &scid)).unwrap();
    let did = entry["state"]["id"].as_str().unwrap().to_owned();
    let state = entry["state"].clone();
    let version_id = format!("1-{}", json_hash(&Json::Object(entry.clone())));
    entry.insert("versionId".into(), json!(version_id));
    let mut log = Log { did, lines: vec![signed_line(entry, &controller, time(0))], version_ids: vec![version_id] };
    for number in 2..=versions {
        let at = time(number as u64);
        let mut entry = Map::new();
        entry.insert("versionId".into(), json!(log.version_ids.last().unwrap()));
        entry.insert("versionTime".into(), json!(at.to_string()));
        entry.insert("parameters".into(), json!({}));
        entry.insert("state".into(), state.clone());
        let version_id = format!("{number}-{}", json_hash(&Json::Object(entry.clone())));
        entry.insert("versionId".into(), json!(version_id));
        log.lines.push(signed_line(entry, &controller, at));
        log.version_ids.push(version_id);
    }
    log
}

fn witness_parameter(witnesses: &[Keypair], threshold: usize) -> Json {
    let list: Vec<Json> = witnesses.iter().map(|w| json!({ "id": w.did().to_string() })).collect();
    json!({ "threshold": threshold, "witnesses": list })
}

/// One witness proof: `witness` approves `version_id`.
fn approval(version_id: &str, witness: &Keypair) -> Json {
    sign(&json!({ "versionId": version_id }), witness, time(0))
}

fn witness_file(records: &[(&str, Vec<Json>)]) -> String {
    let records: Vec<Json> =
        records.iter().map(|(version_id, proofs)| json!({ "versionId": version_id, "proof": proofs })).collect();
    serde_json::to_string(&records).unwrap()
}

#[test]
fn approvals_of_a_later_version_count_for_earlier_ones() {
    let witnesses: Vec<Keypair> = (1..=3).map(key).collect();
    let log = witnessed_log(&witness_parameter(&witnesses, 2), 3);
    let last = log.version_ids[2].as_str();
    let file = witness_file(&[(last, vec![approval(last, &witnesses[0]), approval(last, &witnesses[2])])]);
    let verified = webvh::verify_log(&log.did, &log.text(), Some(&file), None).unwrap();
    assert_eq!(verified.versions.len(), 3);

    // One approval of the last version, one of the first: the first
    // version has two, the later ones only one.
    let first = log.version_ids[0].as_str();
    let file =
        witness_file(&[(first, vec![approval(first, &witnesses[1])]), (last, vec![approval(last, &witnesses[0])])]);
    let err = webvh::verify_log(&log.did, &log.text(), Some(&file), None).unwrap_err();
    let expected = format!("version {} has 1 of the 2 witness approvals it needs", log.version_ids[1]);
    assert!(err.to_string().contains(&expected), "{err}");
}

#[test]
fn approvals_from_non_witnesses_do_not_count() {
    let witnesses: Vec<Keypair> = (1..=2).map(key).collect();
    let log = witnessed_log(&witness_parameter(&witnesses, 2), 1);
    let id = log.version_ids[0].as_str();
    // Validly signed, by keys that are not witnesses, many times over.
    let outsiders: Vec<Json> = (100..110).map(|n| approval(id, &key(n))).collect();
    let mut proofs = vec![approval(id, &witnesses[0])];
    proofs.extend(outsiders.iter().cycle().take(500).cloned());
    let file = witness_file(&[(id, proofs)]);
    let err = webvh::verify_log(&log.did, &log.text(), Some(&file), None).unwrap_err();
    assert!(err.to_string().contains("has 1 of the 2 witness approvals"), "{err}");

    // A witness's DID with another key's signature does not count either.
    let mut forged = approval(id, &key(100));
    forged["verificationMethod"] = json!(witnesses[1].did().verification_method());
    let file = witness_file(&[(id, vec![approval(id, &witnesses[0]), forged])]);
    let err = webvh::verify_log(&log.did, &log.text(), Some(&file), None).unwrap_err();
    assert!(err.to_string().contains("has 1 of the 2 witness approvals"), "{err}");

    // The same approval twice is one approval.
    let file = witness_file(&[(id, vec![approval(id, &witnesses[0]), approval(id, &witnesses[0])])]);
    assert!(webvh::verify_log(&log.did, &log.text(), Some(&file), None).is_err());

    let file = witness_file(&[(id, vec![approval(id, &witnesses[1]), approval(id, &witnesses[0])])]);
    webvh::verify_log(&log.did, &log.text(), Some(&file), None).unwrap();
}

#[test]
fn a_witness_list_over_the_cap_is_rejected() {
    let over: Vec<Keypair> = (1..=u32::try_from(webvh::MAX_WITNESSES).unwrap() + 1).map(key).collect();
    let log = witnessed_log(&witness_parameter(&over, 1), 1);
    let err = webvh::verify_log(&log.did, &log.text(), Some("[]"), None).unwrap_err();
    let limit = format!("more than the limit of {}", webvh::MAX_WITNESSES);
    assert!(err.to_string().contains(&limit), "{err}");

    let at_cap = &over[..webvh::MAX_WITNESSES];
    let log = witnessed_log(&witness_parameter(at_cap, 1), 1);
    let id = log.version_ids[0].as_str();
    let file = witness_file(&[(id, vec![approval(id, &at_cap[webvh::MAX_WITNESSES - 1])])]);
    webvh::verify_log(&log.did, &log.text(), Some(&file), None).unwrap();
}

#[test]
fn a_duplicate_witness_is_rejected() {
    let mut witnesses: Vec<Keypair> = (1..=200).map(key).collect();
    witnesses.push(key(57));
    let log = witnessed_log(&witness_parameter(&witnesses, 1), 1);
    let err = webvh::verify_log(&log.did, &log.text(), Some("[]"), None).unwrap_err();
    assert!(err.to_string().contains("witness ids must be distinct"), "{err}");
}

/// The issue's attack, at the cap: every witness must approve, there are
/// many versions, and `did-witness.json` repeats proofs that cannot change
/// the outcome (a non-witness's, and a witness's approval of the first
/// version) tens of thousands of times. The old check verified every
/// repeated proof and scanned every stored approval per witness per
/// version: about 90 times the cost of the same log with only the approvals
/// it needs. The bound compares against that baseline, measured on the
/// same machine in the same run, so a slow CI runner does not trip it.
#[test]
fn checking_many_witnesses_and_approvals_is_fast() {
    const VERSIONS: usize = 300;
    const REPEATS: usize = 20_000;
    let witnesses: Vec<Keypair> = (1..=u32::try_from(webvh::MAX_WITNESSES).unwrap()).map(key).collect();
    let log = witnessed_log(&witness_parameter(&witnesses, witnesses.len()), VERSIONS);
    let (first, last) = (log.version_ids[0].as_str(), log.version_ids[VERSIONS - 1].as_str());
    let needed: Vec<Json> = witnesses.iter().map(|w| approval(last, w)).collect();
    let outsider = approval(last, &key(9_999));
    let early = approval(first, &witnesses[0]);
    let baseline_file = witness_file(&[(last, needed.clone())]);
    let noisy_file = witness_file(&[(last, vec![outsider; REPEATS]), (first, vec![early; REPEATS]), (last, needed)]);
    let text = log.text();
    let timed = |file: &str| {
        let started = Instant::now();
        let verified = webvh::verify_log(&log.did, &text, Some(file), None).unwrap();
        assert_eq!(verified.versions.len(), VERSIONS);
        started.elapsed()
    };

    let baseline = timed(&baseline_file);
    let noisy = timed(&noisy_file);
    assert!(
        noisy < baseline * 10 + Duration::from_secs(2),
        "verifying took {noisy:?}, against {baseline:?} with only the approvals it needs"
    );
}

/// Versions that keep the same witnesses share one copy of the set, rather
/// than each holding its own: only an entry that sets `witness` makes a new
/// one (rs-generate-history: 120 entries, 21 of which set it).
#[test]
fn versions_share_their_witness_set() {
    let vectors = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors/didwebvh/rs-generate-history");
    let log = std::fs::read_to_string(vectors.join("did.jsonl")).unwrap();
    let witness = std::fs::read_to_string(vectors.join("did-witness.json")).unwrap();
    let last: Json = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    let did = last["state"]["id"].as_str().unwrap();
    let setting = log.lines().filter(|line| line.contains("\"witness\":")).count();

    let verified = webvh::verify_log(did, &log, Some(&witness), None).unwrap();
    let mut sets: Vec<*const webvh::Witnesses> = verified
        .versions
        .iter()
        .flat_map(|v| [v.witnessed_by.as_ref(), v.parameters.witness.as_ref()])
        .flatten()
        .map(std::sync::Arc::as_ptr)
        .collect();
    sets.sort_unstable();
    sets.dedup();
    assert!(
        !sets.is_empty() && sets.len() <= setting,
        "{} witness sets for {setting} entries that set one",
        sets.len()
    );
}

/// A log whose entries set these `parameters`, in order: the first adds
/// `method`, `scid` and `updateKeys`. Every entry is signed by the
/// controller.
fn log_with_parameters(parameters: &[Json]) -> Log {
    let controller = key(0);
    let template = format!("did:webvh:{SCID_PLACEHOLDER}:example.com");
    let mut first = json!({
        "method": METHOD_V1_0,
        "scid": SCID_PLACEHOLDER,
        "updateKeys": [controller.public().to_multibase()],
    });
    first.as_object_mut().unwrap().extend(parameters[0].as_object().unwrap().clone());
    let preliminary = json!({
        "versionId": SCID_PLACEHOLDER,
        "versionTime": time(0).to_string(),
        "parameters": first,
        "state": webvh::identity_document(&template, &controller.public(), 1),
    });
    let scid = json_hash(&preliminary);
    let mut entry: Map<String, Json> =
        serde_json::from_str(&serde_json::to_string(&preliminary).unwrap().replace(SCID_PLACEHOLDER, &scid)).unwrap();
    let did = entry["state"]["id"].as_str().unwrap().to_owned();
    let state = entry["state"].clone();
    let version_id = format!("1-{}", json_hash(&Json::Object(entry.clone())));
    entry.insert("versionId".into(), json!(version_id));
    let mut log = Log { did, lines: vec![signed_line(entry, &controller, time(0))], version_ids: vec![version_id] };
    for (number, parameters) in parameters.iter().enumerate().skip(1) {
        let number = number + 1;
        let at = time(number as u64);
        let mut entry = Map::new();
        entry.insert("versionId".into(), json!(log.version_ids.last().unwrap()));
        entry.insert("versionTime".into(), json!(at.to_string()));
        entry.insert("parameters".into(), parameters.clone());
        entry.insert("state".into(), state.clone());
        let version_id = format!("{number}-{}", json_hash(&Json::Object(entry.clone())));
        entry.insert("versionId".into(), json!(version_id));
        log.lines.push(signed_line(entry, &controller, at));
        log.version_ids.push(version_id);
    }
    log
}

/// Two witness sets: the first witnesses versions 1 and 2 (a new set takes
/// effect after the entry that sets it), the second versions 3 and 4. The
/// second set's witness approved only version 1, before its set took
/// effect, so version 3 is the first short of approvals, and the error
/// names it, not an earlier version of the first set (#301).
#[test]
fn the_witness_error_names_the_first_version_of_its_set() {
    let (first_witness, second_witness) = (key(1), key(2));
    let log = log_with_parameters(&[
        json!({ "witness": witness_parameter(std::slice::from_ref(&first_witness), 1) }),
        json!({ "witness": witness_parameter(std::slice::from_ref(&second_witness), 1) }),
        json!({}),
        json!({}),
    ]);
    let ids: Vec<&str> = log.version_ids.iter().map(String::as_str).collect();
    let verified = webvh::verify_log(
        &log.did,
        &log.text(),
        Some(&witness_file(&[
            (ids[3], vec![approval(ids[3], &second_witness)]),
            (ids[1], vec![approval(ids[1], &first_witness)]),
        ])),
        None,
    )
    .unwrap();
    assert!(!verified.versions[1].witnessed_by.as_ref().unwrap().witnesses.contains(&second_witness.did().to_string()));
    assert!(verified.versions[2].witnessed_by.as_ref().unwrap().witnesses.contains(&second_witness.did().to_string()));

    let file = witness_file(&[
        (ids[1], vec![approval(ids[1], &first_witness)]),
        (ids[0], vec![approval(ids[0], &second_witness)]),
    ]);
    let err = webvh::verify_log(&log.did, &log.text(), Some(&file), None).unwrap_err();
    let expected = format!("version {} has 0 of the 1 witness approvals it needs", ids[2]);
    assert!(err.to_string().contains(&expected), "{err}");
}
