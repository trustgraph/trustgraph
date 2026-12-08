//! End-to-end tests: run the `trust` binary as a user would.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{Value as Json, json};
use tempfile::TempDir;

struct Env {
    home: TempDir,
}

impl Env {
    fn new() -> Self {
        Self { home: common::tempdir().unwrap() }
    }

    fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("trust").unwrap();
        cmd.env("TRUST_HOME", self.home.path()).env_remove("TRUST_KEY");
        cmd
    }

    /// Runs `trust ARGS` with `stdin`, expecting success; returns stdout.
    fn run(&self, args: &[&str], stdin: &str) -> String {
        let out = self.cmd().args(args).write_stdin(stdin).assert().success().get_output().stdout.clone();
        String::from_utf8(out).unwrap()
    }

    fn json_lines(&self, args: &[&str], stdin: &str) -> Vec<Json> {
        self.run(args, stdin).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn new_key(&self, name: &str) -> String {
        let out = self.json_lines(&["key", "new", name], "");
        out[0]["did"].as_str().unwrap().to_owned()
    }
}

#[test]
fn help_and_version() {
    let env = Env::new();
    env.cmd()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("Agent Lens").and(predicate::str::contains("Examples:")));
    env.cmd().arg("--version").assert().success().stdout(format!("trust {}\n", env!("CARGO_PKG_VERSION")));
    env.cmd().assert().code(2).stderr(predicate::str::contains("Usage: trust"));
}

#[test]
fn key_lifecycle() {
    let env = Env::new();
    assert_eq!(env.run(&["key", "list"], ""), "");
    let did = env.new_key("default");
    assert!(did.starts_with("did:key:z6Mk"));

    env.cmd().args(["key", "new"]).assert().failure().stderr(predicate::str::contains("already exists"));

    let shown = &env.json_lines(&["key", "show"], "")[0];
    assert_eq!(shown["did"], did.as_str());
    assert_eq!(format!("did:key:{}", shown["publicKeyMultibase"].as_str().unwrap()), did);

    // Export, then import under another name: same identity.
    let secret = env.run(&["key", "export"], "");
    let imported = &env.json_lines(&["key", "import", "copy"], &secret)[0];
    assert_eq!(imported["did"], did.as_str());

    let names: Vec<_> = env.json_lines(&["key", "list"], "").iter().map(|k| k["name"].clone()).collect();
    assert_eq!(names, [json!("copy"), json!("default")]);

    env.cmd().args(["key", "new", "../evil"]).assert().code(2);
    env.cmd()
        .args(["key", "show", "missing"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("trust key new missing"));
    env.cmd().args(["key", "import", "bad"]).write_stdin("not a key").assert().failure();
}

#[test]
fn atom_creation() {
    let env = Env::new();
    let did = env.new_key("default");

    let atom = &env.json_lines(
        &["atom", "--target", "https://example.com", "--content", "sushi", "--value", "4/5", "--extra", "lang=en"],
        "",
    )[0];
    assert_eq!(atom["source"], did.as_str());
    assert_eq!(atom["value"], "0.8");
    assert_eq!(atom["extra"], json!({ "lang": "en" }));
    assert!(atom["timestamp"].as_str().unwrap().ends_with('Z'));

    // An explicit source needs no key; negative values parse.
    let atom = &env
        .json_lines(&["atom", "-s", "did:web:alice.example", "-t", "urn:bob", "-v", "-0.5", "--no-timestamp"], "")[0];
    assert_eq!(atom, &json!({ "source": "did:web:alice.example", "target": "urn:bob", "value": "-0.5" }));

    env.cmd().args(["atom", "-t", "urn:x", "-v", "1.5"]).assert().code(2);
    env.cmd().args(["atom", "-t", "urn:x", "-v", "6/5"]).assert().code(2);
    env.cmd()
        .args(["atom", "-s", "a b", "-t", "urn:x"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("whitespace"));
    env.cmd().args(["atom", "-t", "bob"]).assert().failure().stderr(predicate::str::contains("absolute URI"));
    env.cmd().args(["atom", "-t", "urn:x", "--sign", "--no-timestamp"]).assert().code(2);
    env.cmd().args(["atom", "-t", "urn:x", "--replaces", "nope"]).assert().code(2);
}

#[test]
fn sign_verify_pipeline() {
    let env = Env::new();
    env.new_key("default");
    let atom = env.run(&["atom", "-t", "https://example.com", "-c", "sushi", "-v", "1"], "");
    let signed = env.run(&["sign", "--created", "2024-01-01T00:00:00Z"], &atom);
    let credential: Json = serde_json::from_str(&signed).unwrap();
    assert_eq!(credential["proof"]["cryptosuite"], "eddsa-jcs-2022");
    assert_eq!(credential["proof"]["created"], "2024-01-01T00:00:00Z");

    let verified = &env.json_lines(&["verify"], &signed)[0];
    assert_eq!(verified["valid"], true);
    assert_eq!(verified["atom"], serde_json::from_str::<Json>(&atom).unwrap());
    assert!(verified["id"].as_str().unwrap().starts_with("bafkrei"));
    assert_eq!(verified["credentialId"], env.run(&["id", "--credential"], &signed).trim());

    // Tampering is detected and gives exit code 1.
    let tampered = signed.replace("\"value\":\"1\"", "\"value\":\"-1\"");
    assert_ne!(tampered, signed);
    env.cmd().arg("verify").write_stdin(tampered).assert().code(1).stdout(predicate::str::contains("\"valid\":false"));

    // Signing someone else's atom, or re-signing, fails.
    let foreign = env.run(&["atom", "-s", "did:key:z6MkSomeoneElse", "-t", "urn:x"], "");
    env.cmd().arg("sign").write_stdin(foreign).assert().failure().stderr(predicate::str::contains("does not match"));
    env.cmd().arg("sign").write_stdin(signed).assert().failure().stderr(predicate::str::contains("already signed"));
}

#[test]
fn atom_sign_flag_matches_sign_command() {
    let env = Env::new();
    env.new_key("default");
    let signed = &env.json_lines(&["atom", "-t", "urn:x", "-v", "1", "--sign"], "")[0];
    assert_eq!(env.json_lines(&["verify"], &signed.to_string())[0]["valid"], true);
}

#[test]
fn ids_are_stable_across_formats() {
    let env = Env::new();
    env.new_key("default");
    let atom = env.run(&["atom", "-t", "urn:x", "-v", "0.5", "--timestamp", "2024-01-01T00:00:00Z"], "");
    let signed = env.run(&["sign"], &atom);
    let pretty: Json = serde_json::from_str(&atom).unwrap();
    let id = env.run(&["id"], &atom);
    assert!(id.starts_with("bafkrei"), "{id}");
    assert_eq!(env.run(&["id"], &signed), id);
    assert_eq!(env.run(&["id"], &serde_json::to_string_pretty(&pretty).unwrap()), id);

    // The credential ID names the exact signed bytes, so it differs.
    let credential_id = env.run(&["id", "--credential"], &signed);
    assert!(credential_id.starts_with("bafkrei"));
    assert_ne!(credential_id, id);
    env.cmd()
        .args(["id", "--credential"])
        .write_stdin(atom)
        .assert()
        .failure()
        .stderr(predicate::str::contains("not a credential"));
}

#[test]
fn replaces_supersedes_a_credential() {
    let env = Env::new();
    let alice = env.new_key("default");
    let bob = env.new_key("bob");
    let typo = env.run(&["atom", "-t", "https://sushi.exmaple", "-c", "sushi", "-v", "0.9", "--sign"], "");
    let typo_id = env.run(&["id", "--credential"], &typo);
    let fixed = env.run(
        &["atom", "-t", "https://sushi.example", "-c", "sushi", "-v", "0.9", "--replaces", typo_id.trim(), "--sign"],
        "",
    );
    let credential: Json = serde_json::from_str(&fixed).unwrap();
    assert_eq!(credential["credentialSubject"]["replaces"], format!("ipfs://{}", typo_id.trim()));
    // Someone else cannot withdraw Alice's credential.
    let hostile =
        env.run(&["atom", "--key", "bob", "-t", &alice, "-v", "-1", "--replaces", typo_id.trim(), "--sign"], "");
    env.run(&["add"], &format!("{typo}{fixed}{hostile}"));

    let lens = env.json_lines(&["lens", "--topic", "sushi"], "");
    assert_eq!(lens.len(), 1);
    assert_eq!(lens[0]["target"], "https://sushi.example");
    assert_eq!(env.json_lines(&["lens", &bob], "")[0]["target"], alice.as_str());
    // The store keeps everything; supersession is applied when reading.
    assert_eq!(env.json_lines(&["query"], "").len(), 3);
}

#[test]
fn store_written_with_legacy_ids_still_works() {
    let env = Env::new();
    let did = env.new_key("default");
    let signed = env.run(&["atom", "-t", "https://sushi.example", "-c", "sushi", "-v", "1", "--sign"], "");
    let id = env.run(&["id"], &signed).trim().to_owned();
    // The same digest, written the pre-v1 way.
    let legacy_id = legacy_multihash(&id);
    assert!(legacy_id.starts_with("Qm"));
    // A store line exactly as an older `trust` wrote it.
    let atom: Json = serde_json::from_str(&env.run(&["convert", "--to", "atom"], &signed)).unwrap();
    let credential: Json = serde_json::from_str(&signed).unwrap();
    let line = json!({ "id": legacy_id, "atom": atom, "credential": credential });
    common::write(env.home.path().join("atoms.ndjson"), format!("{line}\n")).unwrap();

    let full = &env.json_lines(&["query", "--full"], "")[0];
    assert_eq!(full["id"], id.as_str(), "legacy IDs are read, and shown in the new form");
    assert_eq!(env.json_lines(&["add"], &signed)[0]["added"], false, "same atom, same ID");
    assert_eq!(env.json_lines(&["lens", &did], "").len(), 1);
    // New records are written with new IDs, alongside the old line.
    env.run(&["add"], &env.run(&["atom", "-t", "https://ramen.example", "-v", "1", "--sign"], ""));
    let lines = std::fs::read_to_string(env.home.path().join("atoms.ndjson")).unwrap();
    assert!(lines.lines().next().unwrap().contains(&legacy_id));
    assert!(lines.lines().nth(1).unwrap().contains("\"id\":\"bafkrei"));
}

/// Re-encodes a `bafkrei…` CID as a legacy base58btc multihash (`Qm…`).
fn legacy_multihash(cid: &str) -> String {
    const BASE32: &[u8] = b"abcdefghijklmnopqrstuvwxyz234567";
    const BASE58: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut bytes = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0);
    for c in cid[1..].bytes() {
        buffer = (buffer << 5) | u32::try_from(BASE32.iter().position(|&b| b == c).unwrap()).unwrap();
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push(u8::try_from((buffer >> bits) & 0xff).unwrap());
        }
    }
    // Drop the CIDv1 + raw codec prefix, keeping the multihash.
    let multihash = &bytes[2..];
    let mut digits = vec![0u32];
    for &byte in multihash {
        let mut carry = u32::from(byte);
        for digit in &mut digits {
            carry += *digit << 8;
            *digit = carry % 58;
            carry /= 58;
        }
        while carry > 0 {
            digits.push(carry % 58);
            carry /= 58;
        }
    }
    digits.iter().rev().map(|&d| char::from(BASE58[d as usize])).collect()
}

#[test]
fn convert_formats() {
    let env = Env::new();
    let atom = r#"{"source":"did:web:alice.example","target":"urn:bob","content":"sushi","value":"1"}"#;

    let canonical = env.run(&["convert", "--to", "canonical"], atom);
    assert_eq!(
        canonical,
        "{\"content\":\"sushi\",\"source\":\"did:web:alice.example\",\"target\":\"urn:bob\",\"value\":\"1\"}\n"
    );

    let credential = env.run(&["convert", "--to", "credential"], atom);
    assert!(credential.contains("TrustAtomCredential"));
    assert_eq!(env.run(&["convert", "--to", "atom"], &credential), format!("{atom}\n"));

    env.cmd().args(["convert", "--to", "xml"]).write_stdin(atom).assert().code(2);
    env.cmd().arg("convert").write_stdin(atom).assert().code(2).stderr(predicate::str::contains("--to"));
}

#[test]
fn convert_to_and_from_reputons() {
    let env = Env::new();
    let atoms = "{\"source\":\"urn:alice\",\"target\":\"urn:bob\",\"content\":\"sushi\",\"value\":\"0.9\",\"timestamp\":\"2026-10-05T12:00:00Z\"}\n\
                 {\"source\":\"urn:alice\",\"target\":\"urn:carol\",\"value\":\"-1\"}\n";

    // Every input item goes into one response document.
    let reputons = env.json_lines(&["convert", "--to", "reputon"], atoms);
    assert_eq!(
        reputons,
        [json!({
            "application": "trustgraph",
            "reputons": [
                { "rater": "urn:alice", "assertion": "sushi", "rated": "urn:bob", "rating": 0.95, "generated": 1_791_201_600 },
                { "rater": "urn:alice", "assertion": "trust", "rated": "urn:carol", "rating": 0.0 },
            ],
        })]
    );

    // And back, losslessly; `--to` defaults to atom.
    let response = reputons[0].to_string();
    assert_eq!(env.run(&["convert", "--from", "reputon"], &response), atoms);
    assert_eq!(env.run(&["convert", "--from", "reputon", "--to", "reputon"], &response), format!("{response}\n"));
    let credential = env.run(&["convert", "--from", "reputon", "--to", "credential"], &response);
    assert_eq!(credential.lines().count(), 2);
    assert!(credential.contains("TrustAtomCredential"));

    // Credentials convert too; atoms without a value can't.
    assert_eq!(env.json_lines(&["convert", "--to", "reputon"], &credential), reputons);
    env.cmd()
        .args(["convert", "--to", "reputon"])
        .write_stdin(
            "{\"source\":\"urn:a\",\"target\":\"urn:b\",\"value\":1} {\"source\":\"urn:a\",\"target\":\"urn:b\"}",
        )
        .assert()
        .failure()
        .stderr(predicate::str::contains("item 2").and(predicate::str::contains("no value")));
    env.cmd()
        .args(["convert", "--from", "reputon"])
        .write_stdin(atoms)
        .assert()
        .failure()
        .stderr(predicate::str::contains("item 1").and(predicate::str::contains("invalid reputon")));
}

#[test]
fn lens_rollups_export_as_reputons() {
    let env = Env::new();
    let alice = env.new_key("default");
    let bob = env.new_key("bob");
    let mut atoms = env.run(&["atom", "-t", &bob, "-c", "sushi", "-v", "1", "--sign"], "");
    atoms +=
        &env.run(&["atom", "-t", "https://sushi.example", "-c", "sushi", "-v", "0.6", "--sign", "--key", "bob"], "");
    env.run(&["add"], &atoms);

    let rollups = env.run(&["lens", "--topic", "sushi", "--rollup"], "");
    let response = &env.json_lines(&["convert", "--to", "reputon"], &rollups)[0];
    let sushi =
        response["reputons"].as_array().unwrap().iter().find(|r| r["rated"] == "https://sushi.example").unwrap();
    assert_eq!(sushi["rater"], alice.as_str());
    assert_eq!(sushi["assertion"], "sushi");
    assert_eq!(sushi["rating"], 0.8);
    assert_eq!(sushi["confidence"], 0.5);
    assert_eq!(sushi["sample-size"], 1);
    assert_eq!(env.run(&["convert", "--from", "reputon"], &response.to_string()), rollups);
}

#[test]
fn convert_to_and_from_vc_jwt() {
    let env = Env::new();
    let alice = env.new_key("default");
    let atoms = env.run(&["atom", "-t", "https://sushi.example", "-c", "sushi", "-v", "0.9"], "")
        + &env.run(&["atom", "-t", "did:web:bob.example", "-v", "-1", "--sign"], "");

    // One compact JWS per item; `trust verify` checks them like credentials.
    let jwts = env.run(&["convert", "--to", "vc-jwt"], &atoms);
    assert_eq!(jwts.lines().count(), 2);
    assert!(jwts.lines().all(|l| l.starts_with("eyJ") && l.split('.').count() == 3));
    let checks = env.json_lines(&["verify"], &jwts);
    assert!(checks.iter().all(|c| c["valid"] == true && c["issuer"] == alice.as_str()));
    assert_eq!(checks[0]["id"], env.run(&["id"], &atoms).lines().next().unwrap());

    // Import: verified, then any format.
    let back = env.json_lines(&["convert", "--from", "vc-jwt"], &jwts);
    assert_eq!(back[0]["target"], "https://sushi.example");
    let credential = &env.json_lines(&["convert", "--from", "vc-jwt", "--to", "credential"], &jwts)[1];
    assert_eq!(credential["credentialSubject"]["value"], "-1");
    assert!(credential.get("proof").is_none());

    // Tampering is caught on import and by verify; JWTs need --from.
    let first = jwts.lines().next().unwrap();
    let (rest, signature) = first.rsplit_once('.').unwrap();
    let flipped = if signature.starts_with('A') { "B" } else { "A" };
    let tampered = format!("{rest}.{flipped}{}", &signature[1..]);
    env.cmd().args(["verify"]).write_stdin(tampered.clone()).assert().code(1);
    env.cmd()
        .args(["convert", "--from", "vc-jwt"])
        .write_stdin(tampered)
        .assert()
        .failure()
        .stderr(predicate::str::contains("item 1"));
    env.cmd()
        .args(["convert", "--to", "atom"])
        .write_stdin(jwts)
        .assert()
        .failure()
        .stderr(predicate::str::contains("--from vc-jwt"));

    // Signing someone else's atom fails.
    env.cmd()
        .args(["convert", "--to", "vc-jwt"])
        .write_stdin(r#"{"source":"did:web:carol.example","target":"urn:x:y"}"#)
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not match signing key"));
}

#[test]
fn convert_to_other_formats() {
    let env = Env::new();
    let atoms = "{\"source\":\"did:web:alice.example\",\"target\":\"did:web:bob.example\",\"content\":\"Rust code review\",\"value\":\"0.8\",\"timestamp\":\"2026-10-08T12:00:00Z\",\"extra\":{\"reason\":\"pairing\"}}\n\
                 {\"source\":\"did:web:alice.example\",\"target\":\"https://sushi.example\",\"content\":\"sushi\",\"value\":\"-0.5\",\"timestamp\":\"2026-10-08T13:00:00Z\"}\n";

    let peer = env.json_lines(&["convert", "--to", "caip-261"], atoms);
    assert_eq!(peer.len(), 2);
    assert_eq!(peer[0]["type"], json!(["VerifiableCredential", "PeerTrustCredential"]));
    assert_eq!(
        peer[0]["credentialSubject"]["trustworthiness"],
        json!([{ "scope": "Rust code review", "level": 0.8, "reason": ["pairing"] }])
    );
    // CAIP-261 round-trips; `--to` defaults to atom.
    let peer_text = peer.iter().map(|p| p.to_string() + "\n").collect::<String>();
    assert_eq!(env.run(&["convert", "--from", "caip-261"], &peer_text), atoms);

    assert_eq!(
        env.run(&["convert", "--to", "ijv-csv"], atoms),
        "i,j,v\ndid:web:alice.example,did:web:bob.example,0.8\n"
    );
    assert_eq!(
        env.run(&["convert", "--to", "ijv-csv", "--negative", "keep", "--topic", "sushi"], atoms),
        "i,j,v\ndid:web:alice.example,https://sushi.example,-0.5\n"
    );

    let labels = env.json_lines(&["convert", "--to", "atproto-label"], atoms);
    assert_eq!(labels[0]["val"], "trusted-rust-code-review");
    assert_eq!(labels[1]["val"], "distrusted-sushi");
    let events = env.json_lines(&["convert", "--to", "nostr-label"], atoms);
    assert_eq!(events[1]["kind"], 1985);
    assert_eq!(events[1]["tags"][2], json!(["r", "https://sushi.example"]));

    let reviews = env.json_lines(&["convert", "--to", "schema-org"], atoms);
    assert_eq!(reviews.len(), 1, "one JSON-LD document");
    assert_eq!(reviews[0]["@graph"][1]["reviewRating"]["ratingValue"], json!(-0.5));

    // Formats that need a value say which item lacks one.
    env.cmd()
        .args(["convert", "--to", "caip-261"])
        .write_stdin(format!("{atoms}{{\"source\":\"did:web:alice.example\",\"target\":\"urn:x:y\"}}"))
        .assert()
        .failure()
        .stderr(predicate::str::contains("item 3").and(predicate::str::contains("no value")));
    env.cmd().arg("convert").write_stdin(atoms).assert().code(2).stderr(predicate::str::contains("--to"));
}

#[test]
fn reads_ndjson_files_and_concatenated_json() {
    let env = Env::new();
    let path = env.home.path().join("atoms.json");
    common::write(
        &path,
        "{\"source\":\"urn:a\",\"target\":\"urn:b\"}\n\n{\"source\":\"urn:a\",\"target\":\"urn:c\"} {\"source\":\"urn:a\",\"target\":\"urn:d\"}",
    )
    .unwrap();
    assert_eq!(env.run(&["id", path.to_str().unwrap()], "").lines().count(), 3);

    env.cmd().args(["id", "missing.json"]).assert().failure().stderr(predicate::str::contains("missing.json"));
    env.cmd()
        .arg("id")
        .write_stdin("{\"source\":\"urn:a\",\"target\":\"urn:b\"} {oops")
        .assert()
        .failure()
        .stderr(predicate::str::contains("item 2"));
    env.cmd().arg("id").write_stdin("").assert().failure().stderr(predicate::str::contains("no input"));
}

#[test]
fn store_and_query() {
    let env = Env::new();
    env.new_key("default");
    let signed = env.run(&["atom", "-t", "did:web:bob.example", "-c", "sushi, ramen", "-v", "1", "--sign"], "");
    let plain =
        env.run(&["atom", "-s", "did:web:carol.example", "-t", "did:web:bob.example", "-c", "rust", "-v", "0.5"], "");

    let added = env.json_lines(&["add"], &format!("{signed}{plain}"));
    assert_eq!(added.len(), 2);
    assert_eq!((added[0]["added"].clone(), added[0]["signed"].clone()), (json!(true), json!(true)));
    assert_eq!(added[0]["credentialId"], env.run(&["id", "--credential"], &signed).trim());
    assert_eq!(added[1]["signed"], false);
    assert!(added[1].get("credentialId").is_none());
    // Adding again is a no-op.
    assert_eq!(env.json_lines(&["add"], &signed)[0]["added"], false);

    assert_eq!(env.json_lines(&["query"], "").len(), 2);
    assert_eq!(env.json_lines(&["query", "--topic", "ramen"], "").len(), 1);
    assert_eq!(env.json_lines(&["query", "--source", "did:web:carol.example"], "")[0]["content"], "rust");
    assert_eq!(env.json_lines(&["query", "--signed-only"], "").len(), 1);
    let full = &env.json_lines(&["query", "--signed-only", "--full"], "")[0];
    assert!(full["id"].as_str().unwrap().starts_with("bafkrei"));
    assert!(full["credential"]["proof"].is_object());

    // Forged credentials never reach the store.
    let forged = signed.replace("\"value\":\"1\"", "\"value\":\"0.1\"");
    env.cmd().arg("add").write_stdin(forged).assert().failure().stderr(predicate::str::contains("verification failed"));
    assert_eq!(env.json_lines(&["query"], "").len(), 2);
}

#[test]
fn lens_and_rollups() {
    let env = Env::new();
    let alice = env.new_key("default");
    let bob = env.new_key("bob");
    for (key, target, value) in
        [("default", bob.as_str(), "1"), ("bob", "https://sushi.example", "0.8"), ("bob", "https://bad.example", "-1")]
    {
        let signed = env.run(&["atom", "--key", key, "-t", target, "-c", "sushi", "-v", value, "--sign"], "");
        env.run(&["add"], &signed);
    }
    let lens = env.json_lines(&["lens", "--topic", "sushi"], "");
    let targets: Vec<_> = lens.iter().map(|e| e["target"].as_str().unwrap()).collect();
    assert_eq!(targets, [bob.as_str(), "https://sushi.example", "https://bad.example"]);
    assert_eq!(lens[1]["score"], 0.8);
    assert_eq!(lens[1]["confidence"], 0.5);
    assert_eq!(lens[1]["hops"], 2);

    assert_eq!(env.json_lines(&["lens", "--topic", "sushi", "--depth", "1"], "").len(), 1);
    assert_eq!(env.json_lines(&["lens", "--topic", "sushi", "--limit", "2"], "").len(), 2);
    assert_eq!(env.run(&["lens", "--topic", "ramen"], ""), "");
    assert_eq!(env.json_lines(&["lens", &bob, "--topic", "sushi"], "").len(), 2);

    // Rollups are atoms from the agent that can be signed, verified, and stored.
    let rollups = env.run(&["lens", "--topic", "sushi", "--rollup"], "");
    let signed = env.run(&["sign", "--key", "default"], &rollups);
    let verified = env.json_lines(&["verify"], &signed);
    assert_eq!(verified.len(), 3);
    assert!(verified.iter().all(|v| v["valid"] == true && v["issuer"] == alice.as_str()));
    assert_eq!(verified[1]["atom"]["extra"]["rollup"], "agent-lens");

    env.cmd().args(["lens", "--decay", "2"]).assert().code(2);
    env.cmd().args(["lens", "--depth", "0"]).assert().code(2);
}

#[test]
fn info_and_completions() {
    let env = Env::new();
    let info = &env.json_lines(&["info"], "")[0];
    assert_eq!(info["home"], env.home.path().to_str().unwrap());
    assert!(info["store"].as_str().unwrap().ends_with("atoms.ndjson"));
    env.cmd().args(["completions", "bash"]).assert().success().stdout(predicate::str::contains("_trust"));
}

#[test]
fn pretty_output() {
    let env = Env::new();
    let out = env.run(&["--pretty", "atom", "-s", "urn:a", "-t", "urn:b", "--no-timestamp"], "");
    assert_eq!(out, "{\n  \"source\": \"urn:a\",\n  \"target\": \"urn:b\"\n}\n");
}

/// alice (default key) trusts bob about sushi; bob rates two sushi places.
fn sushi_world(env: &Env) -> (String, String) {
    let alice = env.new_key("default");
    let bob = env.new_key("bob");
    for (key, target, value) in
        [("default", bob.as_str(), "1"), ("bob", "https://sushi.example", "0.8"), ("bob", "https://bad.example", "-1")]
    {
        env.run(&["rate", "--key", key, "-t", target, "-c", "sushi", "-v", value], "");
    }
    (alice, bob)
}

#[test]
fn contacts_stand_in_for_dids() {
    let env = Env::new();
    let (_, bob) = sushi_world(&env);
    assert_eq!(env.run(&["contact", "list"], ""), "");
    assert_eq!(env.json_lines(&["contact", "add", "bob", &bob], "")[0], json!({ "name": "bob", "did": bob }));
    env.cmd()
        .args(["contact", "add", "bob", "did:key:z6MkOther"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--force"));
    env.cmd().args(["contact", "add", "bad/name", &bob]).assert().code(2);
    env.run(&["contact", "add", "carol", "did:key:z6MkCarol"], "");
    let listed = env.json_lines(&["contact", "list"], "");
    assert_eq!(listed.iter().map(|c| c["name"].as_str().unwrap()).collect::<Vec<_>>(), ["bob", "carol"]);
    let table = env.run(&["contact", "list", "--format", "table"], "");
    assert_eq!(table.lines().next().unwrap().split_whitespace().collect::<Vec<_>>(), ["NAME", "DID"]);
    assert!(table.contains(&format!("@bob    {bob}")), "{table}");

    // @name and bare names resolve; DIDs and URLs pass through; other bare names are errors.
    for target in ["@bob", "bob"] {
        assert_eq!(env.json_lines(&["atom", "-t", target, "--no-timestamp"], "")[0]["target"], bob.as_str());
    }
    env.cmd()
        .args(["atom", "-t", "dave", "--no-timestamp"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not a contact or an absolute URI"));
    env.cmd()
        .args(["contact", "add", "dave", "dave"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("absolute URI"));
    let atom = &env.json_lines(&["atom", "-s", "@carol", "-t", "https://x.example", "--no-timestamp"], "")[0];
    assert_eq!(atom["source"], "did:key:z6MkCarol");
    assert_eq!(atom["target"], "https://x.example");
    env.cmd()
        .args(["atom", "-t", "@dave"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no contact named `dave`").and(predicate::str::contains("trust contact add")));

    // Lens agents and query filters take contacts too.
    assert_eq!(env.json_lines(&["lens", "@bob", "--topic", "sushi"], "").len(), 2);
    assert_eq!(env.json_lines(&["query", "--source", "@bob"], "").len(), 2);
    assert_eq!(env.json_lines(&["query", "--target", "bob"], "").len(), 1);

    let removed = &env.json_lines(&["contact", "rm", "bob"], "")[0];
    assert_eq!(removed["removed"], true);
    env.cmd().args(["contact", "rm", "bob"]).assert().failure().stderr(predicate::str::contains("no contact"));
    env.cmd().args(["atom", "-t", "bob", "--no-timestamp"]).assert().failure();

    let info = &env.json_lines(&["info"], "")[0];
    assert!(info["contacts"].as_str().unwrap().ends_with("contacts.json"));
}

#[test]
fn rate_signs_and_stores_from_flags() {
    let env = Env::new();
    let alice = env.new_key("default");
    env.run(&["contact", "add", "sushi-bar", "https://sushi.example"], "");
    let added = &env.json_lines(&["rate", "-t", "@sushi-bar", "-c", "sushi", "-v", "4/5"], "")[0];
    assert_eq!(added["added"], true);
    assert_eq!(added["signed"], true);
    let stored = &env.json_lines(&["query", "--full"], "")[0];
    assert_eq!(stored["id"], added["id"]);
    assert_eq!(stored["atom"]["source"], alice.as_str());
    assert_eq!(stored["atom"]["target"], "https://sushi.example");
    assert_eq!(stored["atom"]["value"], "0.8");
    assert!(stored["credential"]["proof"].is_object());

    // --no-add prints the credential and stores nothing.
    let credential = env.run(&["rate", "-t", "urn:x", "-v", "-0.5", "--no-add"], "");
    assert_eq!(env.json_lines(&["verify"], &credential)[0]["valid"], true);
    assert_eq!(env.json_lines(&["query"], "").len(), 1);

    // Without a terminal, missing answers are an error, not a hang.
    for args in [&["rate"][..], &["rate", "-t", "urn:x"], &["rate", "-v", "1"]] {
        env.cmd()
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("needs --target and --value when not run in a terminal"));
    }
    env.cmd().args(["rate", "-t", "urn:x", "-v", "2"]).assert().code(2);
    env.cmd().args(["rate", "-t", "x", "-v", "1"]).assert().failure().stderr(predicate::str::contains("absolute URI"));
    env.cmd().args(["rate", "-t", "a b", "-v", "1"]).assert().failure().stderr(predicate::str::contains("whitespace"));
    Env::new()
        .cmd()
        .args(["rate", "-t", "urn:x", "-v", "1"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("trust key new"));
}

#[test]
fn lens_value_filters() {
    let env = Env::new();
    let (_, bob) = sushi_world(&env);
    let targets = |args: &[&str]| -> Vec<String> {
        let mut all = vec!["lens", "--topic", "sushi"];
        all.extend_from_slice(args);
        env.json_lines(&all, "").iter().map(|e| e["target"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(targets(&["--min-value", "0.5"]), [bob.as_str(), "https://sushi.example"]);
    assert_eq!(targets(&["--max-value", "0"]), ["https://bad.example"]);
    assert_eq!(targets(&["--min-value", "-1", "--max-value", "4/5"]), ["https://sushi.example", "https://bad.example"]);
    assert_eq!(targets(&["--min-value", "0.5", "--limit", "1"]), [bob.as_str()]);

    env.cmd().args(["lens", "--min-value", "1.5"]).assert().code(2);
    env.cmd()
        .args(["lens", "--min-value", "0.5", "--max-value", "0"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--min-value (0.5) is above --max-value (0)"));
}

#[test]
fn lens_explains_each_hop() {
    let env = Env::new();
    let (alice, bob) = sushi_world(&env);
    let plain = env.json_lines(&["lens", "--topic", "sushi"], "");
    assert!(plain.iter().all(|e| e.get("via").is_none()));

    let explained = env.json_lines(&["lens", "--topic", "sushi", "--explain"], "");
    assert_eq!(explained.len(), plain.len());
    let sushi = &explained[1];
    assert_eq!(sushi["target"], "https://sushi.example");
    assert_eq!(
        sushi["via"],
        json!([{
            "rater": bob,
            "value": 0.8,
            "weight": 0.5,
            "path": [
                { "from": alice, "to": bob, "value": 1.0, "weight": 1.0 },
                { "from": bob, "to": "https://sushi.example", "value": 0.8, "weight": 0.5 },
            ],
        }])
    );

    env.run(&["contact", "add", "bob", &bob], "");
    let table = env.run(&["lens", "--topic", "sushi", "--explain", "--format", "table"], "");
    let lines: Vec<_> = table.lines().collect();
    assert_eq!(lines[0].split_whitespace().collect::<Vec<_>>(), ["TARGET", "SCORE", "CONFIDENCE", "HOPS", "RATERS"]);
    assert_eq!(lines[1].split_whitespace().collect::<Vec<_>>(), ["@bob", "1", "1", "1", "1"]);
    assert_eq!(lines[2], "  <- you rated 1, counts 1: you =(1)=> @bob [1]");
    assert_eq!(lines[3].split_whitespace().collect::<Vec<_>>(), ["https://sushi.example", "0.8", "0.5", "2", "1"]);
    assert_eq!(lines[4], "  <- @bob rated 0.8, counts 0.5: you =(1)=> @bob [1] =(0.8)=> https://sushi.example [0.5]");
    assert_eq!(lines.len(), 7);

    // Without --explain the table is just the entries.
    assert_eq!(env.run(&["lens", "--topic", "sushi", "--format", "table"], "").lines().count(), 4);

    env.cmd().args(["lens", "--explain", "--rollup"]).assert().code(2);
}

#[test]
fn lens_draws_graphs() {
    let env = Env::new();
    let (alice, bob) = sushi_world(&env);
    env.run(&["contact", "add", "bob", &bob], "");

    let dot = env.run(&["lens", "--topic", "sushi", "--format", "dot"], "");
    assert!(dot.starts_with("digraph lens {\n") && dot.ends_with("}\n"), "{dot}");
    assert!(dot.contains("label=\"Trust lens of you (topic: sushi)\""), "{dot}");
    assert!(dot.contains(&format!("\"{bob}\" [label=\"@bob\\nscore 1\"];")), "{dot}");
    assert!(dot.contains(&format!("\"{alice}\" -> \"{bob}\" [label=\"sushi: 1\"];")), "{dot}");
    assert!(dot.contains(&format!("\"{bob}\" -> \"https://bad.example\" [label=\"sushi: -1\", style=dashed")), "{dot}");

    let mermaid = env.run(&["lens", "--topic", "sushi", "--format", "mermaid"], "");
    assert!(mermaid.starts_with("---\ntitle: \"Trust lens of you (topic: sushi)\"\n---\nflowchart LR\n"), "{mermaid}");
    assert!(mermaid.contains("  n0 -->|\"sushi: 1\"| n1\n"), "{mermaid}");
    assert!(mermaid.contains("-.->|\"sushi: -1\"|"), "{mermaid}");

    // Someone else's lens is titled with their name.
    let theirs = env.run(&["lens", "@bob", "--topic", "sushi", "--format", "mermaid"], "");
    assert!(theirs.contains("Trust lens of @bob"), "{theirs}");

    env.cmd()
        .args(["lens", "--rollup", "--format", "dot"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--rollup"));
    env.cmd().args(["lens", "--format", "svg"]).assert().code(2);
}

#[test]
fn query_table() {
    let env = Env::new();
    let (_, bob) = sushi_world(&env);
    env.run(&["contact", "add", "bob", &bob], "");
    env.run(&["add"], r#"{"source":"urn:carol","target":"urn:dave"}"#);
    let table = env.run(&["query", "--format", "table"], "");
    let lines: Vec<Vec<&str>> = table.lines().map(|l| l.split_whitespace().collect()).collect();
    assert_eq!(lines[0], ["SOURCE", "TARGET", "CONTENT", "VALUE", "TIMESTAMP", "SIGNED"]);
    assert_eq!(lines.len(), 5);
    assert_eq!(&lines[2][..4], ["@bob", "https://sushi.example", "sushi", "0.8"]);
    assert_eq!(lines[2][5], "yes");
    assert_eq!(lines[4], ["urn:carol", "urn:dave", "no"]);
    let full = env.run(&["query", "--full", "--format", "table", "--source", "@bob"], "");
    assert!(full.lines().next().unwrap().starts_with("ID "));
    assert!(full.lines().nth(1).unwrap().starts_with("bafkrei"));
}

#[test]
fn atom_input_must_be_an_object_with_unique_keys() {
    let env = Env::new();
    env.new_key("default");
    for input in [r#"["did:key:z6MkA","urn:x"]"#, "[]", r#""urn:x""#, "1"] {
        for cmd in [&["id"][..], &["sign"][..]] {
            env.cmd()
                .args(cmd)
                .write_stdin(input)
                .assert()
                .failure()
                .stderr(predicate::str::contains("expected a JSON object"));
        }
    }
    // Duplicate keys, at the top or nested, name the key instead of keeping the last.
    let top = r#"{"source":"did:key:z6MkA","target":"urn:x","target":"urn:y"}"#;
    let nested = r#"{"source":"did:key:z6MkA","target":"urn:x","extra":{"k":"a","k":"b"}}"#;
    for (input, key) in [(top, "`target`"), (nested, "`k`")] {
        for cmd in [&["id"][..], &["sign"][..], &["verify"][..]] {
            env.cmd()
                .args(cmd)
                .write_stdin(input)
                .assert()
                .failure()
                .stderr(predicate::str::contains(format!("duplicate key {key}")));
        }
    }
    // The same keys in separate objects are fine.
    let ok = r#"{"source":"did:key:z6MkA","target":"urn:x","extra":{"target":"a"}}"#;
    assert!(env.run(&["id"], ok).starts_with("bafkrei"));
}

impl Env {
    /// Runs `trust ARGS` with `stdin`, expecting exit code 1, empty stdout and
    /// `stderr` containing every one of `messages`.
    fn fails(&self, args: &[&str], stdin: &str, messages: &[&str]) {
        let out = self.cmd().args(args).write_stdin(stdin).assert().code(1).stdout("").get_output().stderr.clone();
        let stderr = String::from_utf8(out).unwrap();
        assert!(stderr.starts_with("error: "), "{stderr}");
        for message in messages {
            assert!(stderr.contains(message), "`{message}` not in {stderr}");
        }
    }
}

#[test]
fn key_import_rejects_malformed_secrets() {
    let env = Env::new();
    for secret in ["", "not a key", "z6Mkxx", r#"{"secretKeyMultibase":1}"#] {
        env.fails(
            &["key", "import", "bad"],
            secret,
            &["invalid key", "is not a base58btc multibase Ed25519 secret key"],
        );
    }
    // A public key is not a secret key.
    let did = env.new_key("default");
    let public = did.strip_prefix("did:key:").unwrap();
    env.fails(&["key", "import", "bad"], public, &["invalid key"]);
    // Nothing was stored under the rejected name.
    let names: Vec<_> = env.json_lines(&["key", "list"], "").iter().map(|k| k["name"].clone()).collect();
    assert_eq!(names, [json!("default")]);
}

#[test]
fn sign_and_verify_reject_empty_and_malformed_stdin() {
    let env = Env::new();
    env.new_key("default");
    for command in ["sign", "verify"] {
        env.fails(&[command], "", &["stdin: no input"]);
        env.fails(&[command], "{not json", &["stdin: item 1 is not valid JSON"]);
        env.fails(&[command], "[1, 2", &["stdin: item 1 is not valid JSON"]);
    }
    env.fails(&["sign"], r#"{"a":1}"#, &["item 1: not a Trust Atom", "unknown field `a`"]);
    // A bad second item fails the whole run: nothing is signed or printed.
    let atom = env.run(&["atom", "-t", "urn:x", "--no-timestamp"], "");
    env.fails(&["sign"], &format!("{atom}{{not json"), &["item 2 is not valid JSON"]);
}

#[test]
fn rate_without_a_key_fails() {
    let env = Env::new();
    env.fails(&["rate", "-t", "urn:x", "-v", "1"], "", &["no key named `default`", "trust key new default"]);
    env.fails(&["rate", "--key", "alice", "-t", "urn:x", "-v", "1"], "", &["no key named `alice`"]);
    // Nothing was stored.
    assert_eq!(env.run(&["query"], ""), "");
}

#[test]
fn query_on_a_corrupt_store_fails() {
    let env = Env::new();
    let store = env.home.path().join("atoms.ndjson");

    // A corrupt line is skipped with a warning naming it; the good records still come back.
    env.run(&["add"], r#"{"source":"urn:carol","target":"urn:dave"}"#);
    let mut contents = std::fs::read_to_string(&store).unwrap();
    contents.push_str("garbage\n{\"a\":1}\n");
    common::write(&store, contents).unwrap();
    let out = env.cmd().arg("query").assert().success().get_output().clone();
    let records: Vec<Json> =
        String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(records, [json!({ "source": "urn:carol", "target": "urn:dave" })]);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("atoms.ndjson:2: not a valid record"), "{stderr}");
    assert!(stderr.contains("atoms.ndjson:3: not a valid record"), "{stderr}");
    assert!(stderr.contains("missing field `id`"), "{stderr}");

    // A store that cannot be read at all fails, and prints nothing.
    std::fs::remove_file(&store).unwrap();
    common::create_dir(&store).unwrap();
    env.fails(&["query"], "", &["opening", "atoms.ndjson"]);
}

#[test]
fn contact_rm_of_an_unknown_name_fails() {
    let env = Env::new();
    env.fails(&["contact", "rm", "nobody"], "", &["no contact named `nobody`"]);
    env.run(&["contact", "add", "carol", "did:key:z6MkCarol"], "");
    env.fails(&["contact", "rm", "nobody"], "", &["no contact named `nobody`"]);
    // The known contact is untouched.
    assert_eq!(env.json_lines(&["contact", "list"], "").len(), 1);
}

/// See #176: a store line with the same key twice inside its untyped
/// `credential` is skipped with a warning, as a duplicate in a typed field is.
#[test]
fn store_lines_with_a_duplicate_key_are_skipped() {
    let env = Env::new();
    let store = env.home.path().join("atoms.ndjson");
    env.run(&["add"], r#"{"source":"urn:a","target":"urn:b"}"#);
    let line = std::fs::read_to_string(&store).unwrap();
    let line = line.trim_end().strip_suffix('}').unwrap();
    common::write(&store, format!("{line},\"credential\":{{\"k\":1,\"k\":2}}}}\n")).unwrap();
    let out = env.cmd().arg("query").assert().success().get_output().clone();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("atoms.ndjson:1: not a valid record: duplicate key `k`"), "{stderr}");
}

/// #409: in a shared `--home`, another user's link at `contacts.json` aimed
/// at a key file is not followed: `contact add` is refused, naming the
/// link, and neither the link nor the key file it names is rewritten (the
/// save would have copied the secret into a new `0644` `contacts.json`).
#[cfg(unix)]
#[test]
fn contact_add_refuses_a_linked_contacts_file() {
    let env = Env::new();
    let elsewhere = common::tempdir().unwrap();
    let key = elsewhere.path().join("a.json");
    let secret = r#"{"secretKeyMultibase": "z3u2secret"}"#;
    common::write(&key, secret).unwrap();
    let contacts = env.home.path().join("contacts.json");
    std::os::unix::fs::symlink(&key, &contacts).unwrap();
    let refused = format!("refusing to use {}: it is a symbolic link", contacts.display());
    env.cmd()
        .args(["contact", "add", "bob", "did:key:z6MkBob"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(refused.as_str()));
    env.cmd().args(["contact", "list"]).assert().failure().stderr(predicate::str::contains(refused.as_str()));
    assert!(std::fs::symlink_metadata(&contacts).unwrap().file_type().is_symlink(), "the link is left as it was");
    assert_eq!(std::fs::read_to_string(&key).unwrap(), secret);
}
