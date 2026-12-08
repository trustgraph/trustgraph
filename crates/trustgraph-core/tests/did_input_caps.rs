//! Attacker-sized inputs in DID parsing are refused before a quadratic
//! step (#421): a `did:web` label before punycode, and a multibase key
//! (`updateKeys`, `publicKeyMultibase`) before base58 decoding.
//!
//! Each bound compares against a same-length input that is refused
//! without the quadratic step, measured in the same run, so a slow CI
//! runner does not trip it.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::time::{Duration, Instant};

use serde_json::json;
use trustgraph_core::did::web::document_url;
use trustgraph_core::did::{VerificationMethod, webvh};

const BASE58_ALPHABET: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// `len` base58btc characters, cycling through the alphabet.
fn base58(len: usize) -> String {
    BASE58_ALPHABET.chars().cycle().take(len).collect()
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let started = Instant::now();
    let value = f();
    (value, started.elapsed())
}

fn assert_cheap(refused: Duration, baseline: Duration, what: &str) {
    assert!(
        refused < baseline * 2 + Duration::from_millis(200),
        "refusing {what} took {refused:?}, against {baseline:?} for the baseline"
    );
}

/// A `did:web` whose first label is 20,000 distinct CJK code points.
/// Punycode makes one pass over the label for each distinct code point,
/// so encoding it first cost labels × code points. The baseline is an
/// ASCII label of the same length, which skips punycode.
#[test]
fn a_long_non_ascii_domain_label_is_refused_before_punycode() {
    const LEN: u32 = 20_000;
    let label: String = (0..LEN).map(|n| char::from_u32(0x4e00 + n).unwrap()).collect();
    let ascii = "a".repeat(label.chars().count());

    let (baseline, baseline_time) = timed(|| document_url(&format!("did:web:{ascii}.example")));
    let (refused, refused_time) = timed(|| document_url(&format!("did:web:{label}.example")));
    assert!(baseline.is_err());
    let error = refused.unwrap_err().to_string();
    assert!(error.contains("domain label too long"), "{error}");
    assert_cheap(refused_time, baseline_time, "a long non-ASCII label");
}

/// A did:webvh log whose first entry sets one 50,000-character
/// `updateKeys` string. The entry is refused at its parameters, before
/// any hash or proof check. The baseline is the same string without the
/// `z` multibase prefix, which is refused before it is decoded.
#[test]
fn a_long_update_key_is_refused_before_decoding() {
    let did = format!("did:webvh:{}:example.com", webvh::hash(b"scid"));
    let log = |key: String| {
        let entry = json!({
            "versionId": "1-x",
            "versionTime": "2026-01-01T00:00:00Z",
            "parameters": { "updateKeys": [key] },
            "state": {},
            "proof": [{}],
        });
        serde_json::to_string(&entry).unwrap()
    };
    let body = base58(50_000);
    let (multibase, plain) = (log(format!("z{body}")), log(format!("x{body}")));

    let (baseline, baseline_time) = timed(|| webvh::verify_log(&did, &plain, None, None));
    let (refused, refused_time) = timed(|| webvh::verify_log(&did, &multibase, None, None));
    assert!(baseline.is_err());
    let error = refused.unwrap_err().to_string();
    assert!(error.contains("longer than an Ed25519 Multikey"), "{error}");
    assert_cheap(refused_time, baseline_time, "a long updateKeys string");
}

/// A verification method whose `publicKeyMultibase` is 50,000
/// characters, as a hostile DID document can serve. The baseline is the
/// same string without the `z` prefix.
#[test]
fn a_long_public_key_multibase_is_refused_before_decoding() {
    let method = |multibase: String| -> VerificationMethod {
        serde_json::from_value(json!({ "id": "#key-1", "type": "Multikey", "publicKeyMultibase": multibase })).unwrap()
    };
    let body = base58(50_000);
    let (multibase, plain) = (method(format!("z{body}")), method(format!("x{body}")));

    let (baseline, baseline_time) = timed(|| plain.public_key());
    let (refused, refused_time) = timed(|| multibase.public_key());
    assert!(baseline.is_err());
    let error = refused.unwrap_err().to_string();
    assert!(error.contains("longer than an Ed25519 Multikey"), "{error}");
    assert_cheap(refused_time, baseline_time, "a long publicKeyMultibase");
}

/// A did:webvh log whose first entry names one witness with a
/// 50,000-character `did:key` id. Parsing the id decodes its key, so it
/// is refused at its length first. The baseline is the same id without
/// the `z` multibase prefix, which is refused before it is decoded.
#[test]
fn a_long_witness_id_is_refused_before_decoding() {
    let did = format!("did:webvh:{}:example.com", webvh::hash(b"scid"));
    let log = |id: String| {
        let entry = json!({
            "versionId": "1-x",
            "versionTime": "2026-01-01T00:00:00Z",
            "parameters": { "witness": { "threshold": 1, "witnesses": [{ "id": id }] } },
            "state": {},
            "proof": [{}],
        });
        serde_json::to_string(&entry).unwrap()
    };
    let body = base58(50_000);
    let (multibase, plain) = (log(format!("did:key:z{body}")), log(format!("did:key:x{body}")));

    let (baseline, baseline_time) = timed(|| webvh::verify_log(&did, &plain, None, None));
    let (refused, refused_time) = timed(|| webvh::verify_log(&did, &multibase, None, None));
    assert!(baseline.is_err());
    let error = refused.unwrap_err().to_string();
    assert!(error.contains("witness ids must be Ed25519 did:key DIDs"), "{error}");
    assert_cheap(refused_time, baseline_time, "a long witness id");
}
