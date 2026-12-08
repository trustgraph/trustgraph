//! The implicit did:webvh services (`#files`, `#whois`): resolving a
//! version checks whether its document defines them itself, and that check
//! copies no `id` per service entry, however long the `id` (#459).

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Map, Value as Json, json};
use trustgraph_core::Keypair;
use trustgraph_core::did::webvh::{self, DidLog, VersionQuery};

fn time(second: i64) -> Timestamp {
    Timestamp::from_second(1_767_225_600 + second).unwrap()
}

/// How long resolving `version` of `log` takes, and how many services its
/// document then has.
fn timed(log: &DidLog, version: u64) -> (Duration, usize) {
    let started = Instant::now();
    let resolution = log.resolve(&VersionQuery::Number(version)).unwrap();
    let elapsed = started.elapsed();
    (elapsed, resolution.did_document["service"].as_array().unwrap().len())
}

/// A 384 KiB DID `id`, and 50,000 services in the second version. Formatting
/// `#{name}` and `{id}#{name}` for each entry cost id length × services:
/// about 40 GB of copies here. The bound compares against the first
/// version of the same log (the same `id` to parse and copy, no services to
/// compare it with), measured in the same run, so a slow CI runner does not
/// trip it.
#[test]
fn resolving_a_long_id_with_many_services_is_cheap() {
    const SERVICES: usize = 50_000;
    let controller = Keypair::from_seed(&[7; 32]);
    let location = format!("example.com:{}", "a".repeat(3 << 17));
    let (did, log) = webvh::create_identity(&location, &controller, &[], false, time(0)).unwrap();
    let mut state = webvh::identity_document(&did, &controller.public(), 1);
    let services: Vec<Json> = (0..SERVICES).map(|n| json!({ "id": format!("#s{n}"), "type": "Other" })).collect();
    state["service"] = json!(services);
    let log = webvh::append(&did, &log, state, Map::new(), time(1), &controller).unwrap();
    let log = webvh::verify_log(&did, &log, None, None).unwrap();

    let (baseline, implicit) = timed(&log, 1);
    let (scanned, all) = timed(&log, 2);
    assert_eq!(implicit, 2, "#files and #whois");
    assert_eq!(all, SERVICES + 2);
    assert!(
        scanned < baseline * 2 + Duration::from_millis(200),
        "resolving took {scanned:?}, against {baseline:?} with no services"
    );
}
