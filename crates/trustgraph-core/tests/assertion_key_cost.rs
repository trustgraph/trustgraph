//! Looking up a relative key (`#k`) in an indexed DID document copies none
//! of the document `id`: the lookup decides by slice whether `#k` names a
//! key of the document, and never makes the reference absolute, however
//! long the `id` (#464). Making it absolute copied the whole `id` per
//! lookup, so a feed of many lines signed as `#k` by a DID with a long `id`
//! cost lines × `id` length, before any signature was checked.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::time::{Duration, Instant};

use serde_json::json;
use trustgraph_core::did::{DidDocument, IndexedDocument};
use trustgraph_core::{Error, Keypair};

/// Lookups of each kind per round.
const LOOKUPS: usize = 2_000;

/// Rounds of each document, interleaved.
const ROUNDS: usize = 20;

/// An indexed document with this `id`: `#k` is an assertion key, and
/// `#missing` is listed but not defined.
fn indexed(id: &str) -> IndexedDocument {
    let key = Keypair::from_seed(&[1; 32]).public().to_multibase();
    IndexedDocument::new(
        DidDocument::from_json(&json!({
            "id": id,
            "verificationMethod": [{ "id": "#k", "type": "Multikey", "publicKeyMultibase": key }],
            "assertionMethod": ["#k", "#missing"],
        }))
        .unwrap(),
    )
}

/// How long [`LOOKUPS`] lookups each of `#absent` (not listed) and
/// `#missing` (listed, not defined) take, or `None` as soon as they have
/// taken longer than `budget`: neither decodes a key, so the lookup itself
/// is what is timed.
fn timed(doc: &IndexedDocument, budget: Duration) -> Option<Duration> {
    let started = Instant::now();
    for _ in 0..LOOKUPS {
        assert!(matches!(doc.assertion_key("#absent"), Err(Error::Verification(_))));
        assert!(matches!(doc.assertion_key("#missing"), Err(Error::InvalidDid(_))));
        if started.elapsed() > budget {
            return None;
        }
    }
    Some(started.elapsed())
}

/// A 4 MiB DID `id` against a short one, the same lookups in each. Copying
/// the `id` per lookup made 16 GiB of copies a round here, where the short
/// `id` costs next to nothing. The budget is four times the short `id`'s
/// best round so far, measured in the same run, plus 50 ms; one round of
/// the long `id` within it passes. So a slow or loaded CI runner, which
/// slows both alike, does not trip it, and a copy per lookup fails it fast.
#[test]
fn looking_up_a_relative_key_does_not_copy_a_long_id() {
    let short = indexed("did:web:example.com");
    let long = indexed(&format!("did:web:{}", "a".repeat(1 << 22)));
    for doc in [&short, &long] {
        assert!(doc.assertion_key("#k").is_ok());
    }
    let mut short_best = Duration::MAX;
    let mut budget = Duration::ZERO;
    for _ in 0..ROUNDS {
        short_best = short_best.min(timed(&short, Duration::MAX).unwrap());
        budget = short_best * 4 + Duration::from_millis(50);
        if timed(&long, budget).is_some() {
            return;
        }
    }
    panic!("no round of lookups with a 4 MiB id took under {budget:?} (the short id's best: {short_best:?})");
}
