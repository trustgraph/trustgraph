//! Verifying a feed checks every atom line against the owner's DID document
//! as it was when the line was signed. The document is borrowed for each
//! line, never copied or parsed again, so a large owner document does not
//! make each line cost more (#343). Each document is indexed once, so a
//! long list of keys does not either (#352). The per-version checks of a
//! did:webvh owner (not yet created, deactivated) still apply to each line.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Map, Value as Json, json};
use trustgraph_core::did::webvh::{self, SCID_PLACEHOLDER};
use trustgraph_core::did::{self, DidDocument, Resolved};
use trustgraph_core::feed::{self, Feed};
use trustgraph_core::{Error, Keypair, TrustAtom};

/// Atom lines in each feed.
const LINES: usize = 300;
/// Unknown members in a large owner document (kept in `extra`).
const MEMBERS: usize = 100_000;

fn key() -> Keypair {
    Keypair::from_seed(&[7; 32])
}

fn t(s: &str) -> Timestamp {
    s.parse().unwrap()
}

/// `MEMBERS` unknown members, as a JSON object.
fn padding() -> Map<String, Json> {
    (0..MEMBERS).map(|n| (format!("x{n}"), json!(n))).collect()
}

/// A feed of `LINES` distinct atoms by `owner`, signed by `key` against
/// its document `document`.
fn feed_of(owner: &Resolved, document: &DidDocument, signed: Timestamp) -> Feed {
    let credentials: Vec<Json> = (0..LINES)
        .map(|n| {
            let atom = TrustAtom::new(owner.did(), format!("https://{n}.example")).with_value("0.5".parse().unwrap());
            did::sign_atom_as(&atom, &key(), document, signed).unwrap()
        })
        .collect();
    feed::build_as(&credentials, &key(), owner, signed).unwrap()
}

/// How long `feed` takes to verify against `owner`.
fn timed(feed: &Feed, owner: &Resolved) -> Duration {
    let started = Instant::now();
    let verified = feed::verify_with(&feed.index, &feed.atoms, owner).unwrap();
    assert_eq!(verified.records.len(), LINES);
    started.elapsed()
}

/// A `did:web` owner (`Resolved::Document`) whose document carries many
/// unknown members. Copying it for each line cost lines × members. The
/// bound compares against the same feed with a small document, measured in
/// the same run, so a slow CI runner does not trip it.
#[test]
fn a_large_did_web_document_is_not_copied_per_line() {
    let did = "did:web:alice.example";
    let document = |extra: Map<String, Json>| {
        let mut doc = json!({
            "id": did,
            "verificationMethod": [
                { "id": "#key-1", "type": "Multikey", "controller": did, "publicKeyMultibase": key().public().to_multibase() }
            ],
            "assertionMethod": ["#key-1"],
        });
        doc.as_object_mut().unwrap().extend(extra);
        Resolved::Document(Box::new(DidDocument::from_json(&doc).unwrap()))
    };
    let (small, large) = (document(Map::new()), document(padding()));
    let signed = t("2026-01-01T00:00:00Z");
    let small_feed = feed_of(&small, small.document_at(None).unwrap(), signed);
    let large_feed = feed_of(&large, large.document_at(None).unwrap(), signed);

    let baseline = timed(&small_feed, &small);
    let padded = timed(&large_feed, &large);
    assert!(
        padded < baseline * 2 + Duration::from_millis(200),
        "verifying took {padded:?}, against {baseline:?} with a small document"
    );
}

/// The same for a `did:webvh` owner (`Resolved::Log`): parsing the
/// version's document again for each line cost lines × members.
#[test]
fn a_large_did_webvh_document_is_not_parsed_per_line() {
    let log = |extra: Map<String, Json>| {
        let template = format!("did:webvh:{SCID_PLACEHOLDER}:alice.example");
        let mut state = webvh::identity_document(&template, &key().public(), 1);
        state.as_object_mut().unwrap().extend(extra);
        let mut parameters = Map::new();
        parameters.insert("updateKeys".into(), json!([key().public().to_multibase()]));
        let (did, log) = webvh::create(state, parameters, t("2026-01-01T00:00:00Z"), &key()).unwrap();
        Resolved::Log(webvh::verify_log(&did, &log, None, None).unwrap())
    };
    let (small, large) = (log(Map::new()), log(padding()));
    let signed = t("2026-01-02T00:00:00Z");
    let small_feed = feed_of(&small, small.document_at(None).unwrap(), signed);
    let large_feed = feed_of(&large, large.document_at(None).unwrap(), signed);

    let baseline = timed(&small_feed, &small);
    let padded = timed(&large_feed, &large);
    assert!(
        padded < baseline * 2 + Duration::from_millis(200),
        "verifying took {padded:?}, against {baseline:?} with a small document"
    );
}

/// A did:webvh owner's lines are still checked against the version in
/// force when each was signed: a line signed before the DID existed, or
/// after it was deactivated, is refused, naming the line.
#[test]
fn did_webvh_version_checks_apply_to_each_line() {
    let (did, log) = webvh::create_identity("alice.example", &key(), &[], false, t("2026-01-01T00:00:00Z")).unwrap();
    let created = webvh::verify_log(&did, &log, None, None).unwrap();
    let document = created.latest().state.clone();
    let mut parameters = Map::new();
    parameters.insert("deactivated".into(), json!(true));
    let deactivated = webvh::append(&did, &log, document, parameters, t("2026-03-01T00:00:00Z"), &key()).unwrap();
    let owner = Resolved::Log(webvh::verify_log(&did, &deactivated, None, None).unwrap());
    // Signs as the first version's document, whatever the time; the feed
    // is built against that document alone, so nothing is checked yet.
    let stale = Resolved::Document(Box::new(created.document_at(None).unwrap().clone()));
    let sign = |target: &str, when: &str| {
        let atom = TrustAtom::new(did.clone(), target).with_value("0.5".parse().unwrap());
        did::sign_atom_as(&atom, &key(), stale.document_at(None).unwrap(), t(when)).unwrap()
    };
    let feed_of = |lines: &[Json]| feed::build_as(lines, &key(), &stale, t("2026-02-01T00:00:00Z")).unwrap();

    let good = sign("https://a.example", "2026-01-15T00:00:00Z");
    let fine = feed_of(std::slice::from_ref(&good));
    assert_eq!(feed::verify_with(&fine.index, &fine.atoms, &owner).unwrap().records.len(), 1);

    let early = feed_of(&[good.clone(), sign("https://b.example", "2025-12-01T00:00:00Z")]);
    let err = feed::verify_with(&early.index, &early.atoms, &owner).unwrap_err();
    assert!(matches!(err, Error::Verification(_)), "{err}");
    let err = err.to_string();
    assert!(err.contains("atoms.ndjson line 2") && err.contains("did not exist yet"), "{err}");

    let late = feed_of(&[good, sign("https://c.example", "2026-03-02T00:00:00Z")]);
    let err = feed::verify_with(&late.index, &late.atoms, &owner).unwrap_err();
    assert!(matches!(err, Error::Verification(_)), "{err}");
    let err = err.to_string();
    assert!(err.contains("atoms.ndjson line 2") && err.contains("was deactivated"), "{err}");
}

/// Entries put ahead of the signing key in a long owner document's
/// `assertionMethod` and `verificationMethod` lists.
const ENTRIES: usize = 20_000;

/// Puts `ENTRIES` other keys ahead of the signing key in `document`'s
/// `assertionMethod` and `verificationMethod`, so a scan of either list for
/// the signing key walks all of them.
fn lengthen(document: &mut Json) {
    let other = Keypair::from_seed(&[8; 32]).public().to_multibase();
    for (list, entry) in [
        ("assertionMethod", &(|n: usize| json!(format!("#other-{n}"))) as &dyn Fn(usize) -> Json),
        (
            "verificationMethod",
            &|n: usize| json!({ "id": format!("#other-{n}"), "type": "Multikey", "publicKeyMultibase": other }),
        ),
    ] {
        let list = document[list].as_array_mut().unwrap();
        let signing = std::mem::take(list);
        list.extend((0..ENTRIES).map(entry));
        list.extend(signing);
    }
}

/// A one-key document for `did`, with the signing key as `#key-1`: what the
/// test feeds' atoms are signed against. Signing looks the key up in the
/// document once per atom, so signing against the long document would only
/// slow the setup.
fn signer(did: &str) -> DidDocument {
    DidDocument::from_json(&json!({
        "id": did,
        "verificationMethod": [
            { "id": "#key-1", "type": "Multikey", "controller": did, "publicKeyMultibase": key().public().to_multibase() }
        ],
        "assertionMethod": ["#key-1"],
    }))
    .unwrap()
}

/// A `did:web` owner whose document lists many keys ahead of the signing
/// key. Looking the signing key up by scanning the lists for every line
/// cost lines × entries (#352); the owner's document is now indexed once
/// per verification. The bound is against a same-run baseline, as above.
#[test]
fn a_long_did_web_key_list_is_not_scanned_per_line() {
    let did = "did:web:alice.example";
    let document = |long: bool| {
        let mut doc = json!({
            "id": did,
            "verificationMethod": [
                { "id": "#key-1", "type": "Multikey", "controller": did, "publicKeyMultibase": key().public().to_multibase() }
            ],
            "assertionMethod": ["#key-1"],
        });
        if long {
            lengthen(&mut doc);
        }
        Resolved::Document(Box::new(DidDocument::from_json(&doc).unwrap()))
    };
    let (small, large) = (document(false), document(true));
    let signed = t("2026-01-01T00:00:00Z");
    let small_feed = feed_of(&small, &signer(did), signed);
    let large_feed = feed_of(&large, &signer(did), signed);

    let baseline = timed(&small_feed, &small);
    let lengthened = timed(&large_feed, &large);
    assert!(
        lengthened < baseline * 2 + Duration::from_millis(200),
        "verifying took {lengthened:?}, against {baseline:?} with a one-key document"
    );
}

/// The same for a `did:webvh` owner, whose documents (one per version) are
/// each indexed once.
#[test]
fn a_long_did_webvh_key_list_is_not_scanned_per_line() {
    let log = |long: bool| {
        let template = format!("did:webvh:{SCID_PLACEHOLDER}:alice.example");
        let mut state = webvh::identity_document(&template, &key().public(), 1);
        if long {
            lengthen(&mut state);
        }
        let mut parameters = Map::new();
        parameters.insert("updateKeys".into(), json!([key().public().to_multibase()]));
        let (did, log) = webvh::create(state, parameters, t("2026-01-01T00:00:00Z"), &key()).unwrap();
        Resolved::Log(webvh::verify_log(&did, &log, None, None).unwrap())
    };
    let (small, large) = (log(false), log(true));
    let signed = t("2026-01-02T00:00:00Z");
    let small_feed = feed_of(&small, &signer(small.did()), signed);
    let large_feed = feed_of(&large, &signer(large.did()), signed);

    let baseline = timed(&small_feed, &small);
    let lengthened = timed(&large_feed, &large);
    assert!(
        lengthened < baseline * 2 + Duration::from_millis(200),
        "verifying took {lengthened:?}, against {baseline:?} with a one-key document"
    );
}
