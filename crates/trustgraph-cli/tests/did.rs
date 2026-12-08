//! End-to-end tests for did:web and did:webvh: identities are created with
//! the `trust` binary, "published" on an in-process HTTP server, and
//! resolved from it. No external network is used.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value as Json;
use tempfile::TempDir;

/// A tiny static web server: path → body. Counts the requests it serves.
#[derive(Clone)]
struct Server {
    origin: String,
    files: Arc<Mutex<HashMap<String, String>>>,
    hits: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = Self { origin, files: Arc::default(), hits: Arc::default() };
        let state = server.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap_or_default();
                // Skip the headers.
                let mut header = String::new();
                while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                    header.clear();
                }
                let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                state.hits.lock().unwrap().push(path.clone());
                let body = state.files.lock().unwrap().get(&path).cloned();
                let response = match body {
                    Some(body) => {
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    }
                    None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                };
                let _ = stream.write_all(response.as_bytes());
            }
        });
        server
    }

    fn publish(&self, path: &str, body: String) {
        self.files.lock().unwrap().insert(path.to_owned(), body);
    }

    fn hits(&self) -> usize {
        self.hits.lock().unwrap().len()
    }
}

struct Env {
    home: TempDir,
    server: Server,
}

impl Env {
    fn new() -> Self {
        Self { home: tempfile::tempdir().unwrap(), server: Server::start() }
    }

    fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("trust").unwrap();
        cmd.env("TRUST_HOME", self.home.path())
            .env("TRUST_DID_TEST_ORIGIN", &self.server.origin)
            .env_remove("TRUST_KEY")
            .env_remove("TRUST_OFFLINE");
        cmd
    }

    fn run(&self, args: &[&str], stdin: &str) -> String {
        let out = self.cmd().args(args).write_stdin(stdin).assert().success().get_output().stdout.clone();
        String::from_utf8(out).unwrap()
    }

    fn json(&self, args: &[&str], stdin: &str) -> Vec<Json> {
        self.run(args, stdin).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    /// Runs `trust [ARGS] verify` on `stdin`; it exits 1 if any are invalid.
    fn verify(&self, args: &[&str], stdin: &str) -> Vec<Json> {
        let output = self.cmd().args(args).arg("verify").write_stdin(stdin).output().unwrap();
        let results: Vec<Json> =
            String::from_utf8(output.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(output.status.success(), results.iter().all(|r| r["valid"] == true));
        results
    }

    fn file(&self, name: &str) -> PathBuf {
        self.home.path().join(name)
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.file(name)).unwrap()
    }

    /// Signs an atom by the default key, as of `created`.
    fn sign(&self, target: &str, created: &str) -> String {
        let atom = self.run(&["atom", "-t", target, "-v", "0.8", "--no-timestamp"], "");
        self.run(&["sign", "--created", created], &atom)
    }
}

#[test]
fn did_webvh_identity_signs_and_verifies_over_https() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let created = &env.json(
        &[
            "did",
            "webvh",
            "create",
            "--domain",
            "example.com",
            "--path",
            "dids/alice",
            "--version-time",
            "2026-01-01T00:00:00Z",
            "-o",
            log.to_str().unwrap(),
        ],
        "",
    )[0];
    let did = created["did"].as_str().unwrap().to_owned();
    assert!(did.starts_with("did:webvh:Qm") && did.ends_with(":example.com:dids:alice"), "{did}");
    assert_eq!(created["at"], "https://example.com/dids/alice/did.jsonl");
    assert_eq!(env.json(&["did", "show"], "")[0]["did"], did.as_str());
    env.cmd()
        .args(["did", "webvh", "create", "--domain", "example.com", "-o", "-"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already signs as"));

    // Atoms are now signed as the did:webvh, with its key's verification method.
    let credential = env.sign("https://sushi.example", "2026-01-15T00:00:00Z");
    let parsed: Json = serde_json::from_str(&credential).unwrap();
    assert_eq!(parsed["issuer"], did.as_str());
    assert_eq!(parsed["proof"]["verificationMethod"], format!("{did}#key-1"));

    // Not published yet: verification fails.
    let result = &env.verify(&[], &credential);
    assert_eq!(result[0]["valid"], false);
    assert!(result[0]["error"].as_str().unwrap().contains("not found"), "{result:?}");

    // Published: it verifies, and the log is cached.
    env.server.publish("/dids/alice/did.jsonl", env.read("did.jsonl"));
    assert_eq!(env.verify(&[], &credential)[0]["valid"], true);
    let hits = env.server.hits();
    assert_eq!(env.verify(&[], &credential)[0]["valid"], true);
    assert_eq!(env.server.hits(), hits, "served from the cache");
    assert_eq!(env.verify(&["--offline"], &credential)[0]["valid"], true);

    // Verified credentials can be stored, and the lens is from the did:webvh.
    let added = &env.json(&["add"], &credential)[0];
    assert_eq!(added["signed"], true);
    assert_eq!(env.json(&["lens"], "")[0]["target"], "https://sushi.example");

    // `trust did resolve` returns the document, with the implicit services.
    let resolved = &env.json(&["did", "resolve", &did], "")[0];
    assert_eq!(resolved["didDocument"]["id"], did.as_str());
    assert_eq!(resolved["didDocumentMetadata"]["versionNumber"], 1);
    assert_eq!(resolved["didDocument"]["service"][0]["serviceEndpoint"], "https://example.com/dids/alice");
}

#[test]
fn did_webvh_key_rotation_with_pre_rotation() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let did = env.json(
        &[
            "did",
            "webvh",
            "create",
            "--domain",
            "example.com",
            "--prerotate",
            "--version-time",
            "2026-01-01T00:00:00Z",
            "-o",
            log,
        ],
        "",
    )[0]["did"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = env.sign("https://a.example", "2026-01-15T00:00:00Z");

    let rotated = &env.json(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log], "")[0];
    assert_eq!(rotated["version"], 2);
    let after = env.sign("https://b.example", "2026-02-15T00:00:00Z");
    assert!(after.contains(&format!("{did}#key-2")), "{after}");
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-03-01T00:00:00Z", "-o", log], "");
    let latest = env.sign("https://c.example", "2026-03-15T00:00:00Z");

    env.server.publish("/.well-known/did.jsonl", env.read("did.jsonl"));
    let results = env.verify(&[], &format!("{before}{after}{latest}"));
    assert!(results.iter().all(|r| r["valid"] == true), "credentials from every key stay valid: {results:?}");

    // vc+jwt: checked against the key in force at its validFrom, so after a
    // rotation, an atom signed with the current key verifies.
    let jwt = env.run(&["convert", "--to", "vc-jwt"], &latest);
    assert!(jwt.contains("eyJ"), "{jwt}");
    let result = &env.verify(&[], &jwt)[0];
    assert_eq!(result["valid"], true, "{result}");
    assert_eq!(result["issuer"], did.as_str());
    // Re-signing an atom dated before the rotations with today's key does not:
    // that key was not yet in force at its validFrom.
    let old = env.run(&["convert", "--to", "vc-jwt"], &before);
    assert_eq!(env.verify(&[], &old)[0]["valid"], false);

    let first = &env.json(&["did", "resolve", &did, "--version-number", "1"], "")[0];
    assert_eq!(first["didDocumentMetadata"]["versionId"].as_str().unwrap().split('-').next(), Some("1"));
    let at = &env.json(&["did", "resolve", &did, "--version-time", "2026-02-15T00:00:00Z"], "")[0];
    assert_eq!(at["didDocumentMetadata"]["versionNumber"], 2);
    let latest = &env.json(&["did", "resolve", &did], "")[0];
    assert_eq!(latest["didDocumentMetadata"]["versionNumber"], 3);
}

/// A cached did:webvh log is only replaced by one that extends it: a host
/// serving the pre-rotation prefix of the log can't bring a rotated-out key
/// back, online or offline, nor can `did resolve --log` (#270).
#[test]
fn a_shorter_webvh_log_never_replaces_the_cached_one() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let create = ["did", "webvh", "create", "--domain", "example.com", "--prerotate"];
    let did = env.json(&[&create[..], &["--version-time", "2026-01-01T00:00:00Z", "-o", log]].concat(), "")[0]["did"]
        .as_str()
        .unwrap()
        .to_owned();
    let prefix = env.read("did.jsonl");
    std::fs::write(env.file("prefix.jsonl"), &prefix).unwrap();
    // Signed by key 1, but dated after it is rotated out.
    let forged = env.sign("https://a.example", "2026-02-15T00:00:00Z");
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log], "");

    env.server.publish("/.well-known/did.jsonl", env.read("did.jsonl"));
    assert_eq!(env.verify(&[], &forged)[0]["valid"], false, "key 1 was rotated out");

    // The host serves the old prefix: the failed check refetches it, and it is refused.
    env.server.publish("/.well-known/did.jsonl", prefix);
    let output = env.cmd().arg("verify").write_stdin(forged.as_str()).output().unwrap();
    let result: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["valid"], false, "{result}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("does not extend the cached one"), "{stderr}");
    // An older copy: no `did forget` advice, which would take it (#344, S-10).
    assert!(stderr.contains("an older copy of the cached log") && !stderr.contains("did forget"), "{stderr}");
    assert_eq!(env.verify(&["--offline"], &forged)[0]["valid"], false, "the cache still holds the rotated log");
    assert_eq!(env.json(&["--offline", "did", "resolve", &did], "")[0]["didDocumentMetadata"]["versionNumber"], 2);

    // Nor does a shorter log given with `did resolve --log` replace it.
    let prefix_file = env.file("prefix.jsonl");
    env.cmd()
        .args(["--offline", "did", "resolve", &did, "--log", prefix_file.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"versionNumber\":2"))
        .stderr(predicate::str::contains("does not extend the cached one"))
        .stderr(predicate::str::contains("an older copy").and(predicate::str::contains("did forget").not()));
    assert_eq!(env.verify(&["--offline"], &forged)[0]["valid"], false);

    // A log that extends the cached one is taken as usual.
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-03-01T00:00:00Z", "-o", log], "");
    let latest = env.sign("https://c.example", "2026-03-15T00:00:00Z");
    env.server.publish("/.well-known/did.jsonl", env.read("did.jsonl"));
    assert_eq!(env.verify(&[], &latest)[0]["valid"], true);
    assert_eq!(env.json(&["--offline", "did", "resolve", &did], "")[0]["didDocumentMetadata"]["versionNumber"], 3);
}

#[test]
fn tampered_or_wrong_logs_are_rejected() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    env.run(
        &[
            "did",
            "webvh",
            "create",
            "--domain",
            "example.com",
            "--version-time",
            "2026-01-01T00:00:00Z",
            "-o",
            log.to_str().unwrap(),
        ],
        "",
    );
    let credential = env.sign("https://sushi.example", "2026-01-15T00:00:00Z");

    let tampered = env.read("did.jsonl").replace("Multikey", "MultiKey");
    env.server.publish("/.well-known/did.jsonl", tampered);
    let result = &env.verify(&[], &credential)[0];
    assert_eq!(result["valid"], false);
    assert!(result["error"].as_str().unwrap().contains("entry hash"), "{result}");
    env.cmd().arg("add").write_stdin(credential.clone()).assert().failure();

    // A fresh home, offline, with nothing cached.
    let offline = Env::new();
    let result = &offline.verify(&["--offline"], &credential)[0];
    assert!(result["error"].as_str().unwrap().contains("offline"), "{result}");
    // ...until the log is given by hand: then it verifies offline.
    let issuer = serde_json::from_str::<Json>(&credential).unwrap()["issuer"].as_str().unwrap().to_owned();
    offline.run(&["--offline", "did", "resolve", &issuer, "--log", log.to_str().unwrap()], "");
    assert_eq!(offline.verify(&["--offline"], &credential)[0]["valid"], true);
}

#[test]
fn did_web_identity() {
    let env = Env::new();
    env.run(&["key", "new", "org"], "");
    let doc = env.file("did.json");
    let created = &env.json(
        &[
            "did",
            "web",
            "create",
            "--key",
            "org",
            "--domain",
            "example.com",
            "--path",
            "org",
            "-o",
            doc.to_str().unwrap(),
        ],
        "",
    )[0];
    assert_eq!(created["did"], "did:web:example.com:org");
    assert_eq!(created["at"], "https://example.com/org/did.json");

    let atom = env.run(&["atom", "--key", "org", "-t", "https://sushi.example", "-v", "1", "--sign"], "");
    assert!(atom.contains("did:web:example.com:org#key-1"));
    env.server.publish("/org/did.json", env.read("did.json"));
    assert_eq!(env.verify(&[], &atom)[0]["valid"], true);

    // A vc+jwt signed as the did:web verifies through the same resolved document.
    let jwt = env.run(&["convert", "--to", "vc-jwt", "--key", "org"], &atom);
    assert!(jwt.starts_with("eyJ"), "{jwt}");
    let result = &env.verify(&[], &jwt)[0];
    assert_eq!(result["valid"], true, "{result}");
    assert_eq!(result["issuer"], "did:web:example.com:org");
    assert_eq!(result["id"], env.verify(&[], &atom)[0]["id"], "the same atom");
    let back = &env.json(&["convert", "--from", "vc-jwt"], &jwt)[0];
    assert_eq!(back["source"], "did:web:example.com:org");

    // A did.json for another DID is refused.
    let other = Env::new();
    other.server.publish("/org/did.json", env.read("did.json").replace("example.com:org", "example.org:org"));
    let result = &other.verify(&[], &atom)[0];
    assert!(result["error"].as_str().unwrap().contains("is for"), "{result}");
}

#[test]
fn resolve_other_dids() {
    let env = Env::new();
    let did = env.json(&["key", "new"], "")[0]["did"].as_str().unwrap().to_owned();
    let resolved = &env.json(&["--offline", "did", "resolve", &did], "")[0];
    assert_eq!(resolved["didDocument"]["assertionMethod"][0], format!("{did}#{}", &did[8..]));
    env.cmd()
        .args(["did", "resolve", "did:plc:ewvi7nxzyoun6zhxrhs64oiz"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("only did:key, did:web and did:webvh"));
    env.cmd()
        .args(["did", "resolve", &did, "--version-number", "1"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("versions"));
    env.cmd()
        .args(["did", "webvh", "rotate"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no did:webvh identity"));
    // did:key credentials still verify without any resolution.
    let atom = env.run(&["atom", "-t", "https://x.example", "--sign"], "");
    assert_eq!(env.verify(&["--offline"], &atom)[0]["valid"], true);
}

/// See #176: a did.json with the same key twice is refused, not read as its
/// last value.
#[test]
fn did_json_with_a_duplicate_key_is_refused() {
    let env = Env::new();
    env.run(&["key", "new", "org"], "");
    let doc = env.file("did.json");
    env.run(&["did", "web", "create", "--key", "org", "--domain", "example.com", "-o", doc.to_str().unwrap()], "");
    let atom = env.run(&["atom", "--key", "org", "-t", "https://sushi.example", "-v", "1", "--sign"], "");
    let text = env.read("did.json");
    let twice = text.replacen("\"id\":", "\"id\":\"did:web:evil.example\",\"id\":", 1);
    assert_ne!(twice, text);
    env.server.publish("/.well-known/did.json", twice);
    let result = &env.verify(&[], &atom)[0];
    assert_eq!(result["valid"], false, "{result}");
    assert!(result["error"].as_str().unwrap().contains("duplicate key `id`"), "{result}");
}

/// A server that sends `body` gzipped, with `Content-Encoding: gzip`, for
/// every request. Returns its origin.
fn serve_gzip(body: &[u8]) -> String {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(body).unwrap();
    let body = encoder.finish().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&[head.as_bytes(), &body].concat());
        }
    });
    origin
}

/// The `did.json` cap (8 MiB) bounds the decoded body, not the gzip bytes
/// on the wire (#269).
#[test]
fn a_gzip_did_json_is_capped_after_decoding() {
    let env = Env::new();
    env.run(&["key", "new", "org"], "");
    let doc = env.file("did.json");
    env.run(&["did", "web", "create", "--key", "org", "--domain", "example.com", "-o", doc.to_str().unwrap()], "");
    let atom = env.run(&["atom", "--key", "org", "-t", "https://sushi.example", "-v", "1", "--sign"], "");

    // Under the cap, a gzip did.json resolves.
    let origin = serve_gzip(env.read("did.json").as_bytes());
    let output = env.cmd().env("TRUST_DID_TEST_ORIGIN", &origin).arg("verify").write_stdin(atom.as_str()).output();
    let result: Json = serde_json::from_slice(&output.unwrap().stdout).unwrap();
    assert_eq!(result["valid"], true, "{result}");

    // The same document with 9 MiB of JSON whitespace: a few KiB of gzip,
    // but past the cap once decoded.
    let mut padded = env.read("did.json").into_bytes();
    padded.extend(std::iter::repeat_n(b' ', 9 * 1024 * 1024));
    let origin = serve_gzip(&padded);
    let other = Env::new();
    let output = other.cmd().env("TRUST_DID_TEST_ORIGIN", &origin).arg("verify").write_stdin(atom.as_str()).output();
    let result: Json = serde_json::from_slice(&output.unwrap().stdout).unwrap();
    assert_eq!(result["valid"], false, "{result}");
    assert!(result["error"].as_str().unwrap().contains("larger than"), "{result}");
}

/// See #246: a did.json that starts with a UTF-8 byte order mark resolves.
#[test]
fn did_json_with_a_bom_resolves() {
    let env = Env::new();
    env.run(&["key", "new", "org"], "");
    let doc = env.file("did.json");
    env.run(&["did", "web", "create", "--key", "org", "--domain", "example.com", "-o", doc.to_str().unwrap()], "");
    let atom = env.run(&["atom", "--key", "org", "-t", "https://sushi.example", "-v", "1", "--sign"], "");
    env.server.publish("/.well-known/did.json", format!("\u{feff}{}", env.read("did.json")));
    let result = &env.verify(&[], &atom)[0];
    assert_eq!(result["valid"], true, "{result}");
}

/// See #246: a fetched did:webvh log (`did.jsonl`) that starts with a UTF-8
/// byte order mark resolves, as a `--log FILE` does.
#[test]
fn did_webvh_log_with_a_bom_resolves() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let args = ["did", "webvh", "create", "--domain", "example.com", "--version-time", "2026-01-01T00:00:00Z", "-o"];
    env.run(&[&args[..], &[log.to_str().unwrap()]].concat(), "");
    let credential = env.sign("https://sushi.example", "2026-01-15T00:00:00Z");
    env.server.publish("/.well-known/did.jsonl", format!("\u{feff}{}", env.read("did.jsonl")));
    let result = &env.verify(&[], &credential)[0];
    assert_eq!(result["valid"], true, "{result}");
}

/// See #276: when `trust did webvh rotate` cannot save the new active key,
/// the committed next key stays on disk and the log is unchanged, and a
/// retry still rotates to that key. The fresh next key it then commits to is
/// kept too, so a later rotation works.
#[cfg(unix)]
#[test]
fn did_webvh_rotate_keeps_the_committed_next_key_when_a_write_fails() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "--version-time"];
    env.run(&[&args[..], &["2026-01-01T00:00:00Z", "-o", log]].concat(), "");
    let committed = env.read("dids/default.next.key.json");
    let identity = env.read("dids/default.json");
    let rotate = |time: &str| env.cmd().args(["did", "webvh", "rotate", "--version-time", time, "-o", log]).assert();

    // `keys/` is read-only: the active-key write fails.
    let keys = env.file("keys");
    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o500)).unwrap();
    let failed = rotate("2026-02-01T00:00:00Z").failure();
    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o700)).unwrap();
    failed.stderr(predicate::str::contains("keys"));
    assert_eq!(env.read("dids/default.next.key.json"), committed, "the committed next key is kept");
    assert_eq!(env.read("dids/default.json"), identity, "the log is unchanged");
    assert!(env.file("dids/default.next.pending.key.json").exists(), "the fresh next key is saved first");

    // A retry rotates to the committed key, and the next rotation works.
    rotate("2026-02-01T00:00:00Z").success();
    let committed_did = serde_json::from_str::<Json>(&committed).unwrap()["did"].clone();
    let active: Json = serde_json::from_str(&env.read("keys/default.json")).unwrap();
    assert_eq!(active["did"], committed_did);
    assert!(!env.file("dids/default.next.pending.key.json").exists());
    rotate("2026-03-01T00:00:00Z").success();
    env.server.publish("/.well-known/did.jsonl", env.read("did.jsonl"));
    let did = env.json(&["did", "show"], "")[0]["did"].as_str().unwrap().to_owned();
    let latest = &env.json(&["did", "resolve", &did], "")[0];
    assert_eq!(latest["didDocumentMetadata"]["versionNumber"], 3);
}

/// See #288: a fetched `did-witness.json` that starts with a UTF-8 byte
/// order mark resolves, as a `--witness FILE` does.
#[test]
fn did_witness_with_a_bom_resolves() {
    // A did:webvh log whose entries need witness proofs (the didwebvh vectors).
    let vectors = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../trustgraph-core/tests/vectors/didwebvh/witness-threshold");
    let log = std::fs::read_to_string(vectors.join("did.jsonl")).unwrap();
    let witness = std::fs::read_to_string(vectors.join("did-witness.json")).unwrap();
    let did = "did:webvh:QmaaKkr6nu7uSTpjSfAr3r7xBezNZGpWu6Gwtgqr6A4ynC:example.com";

    let env = Env::new();
    env.server.publish("/.well-known/did.jsonl", log);
    env.server.publish("/.well-known/did-witness.json", format!("\u{feff}{witness}"));
    let resolved = &env.json(&["did", "resolve", did], "")[0];
    assert_eq!(resolved["didDocument"]["id"], did);
}

/// See #276: a rotation that stopped after saving the committed next key as
/// the active key, and before saving the log, is finished by a retry with
/// the retired key, which is kept. Without that retired key, the retry
/// fails and names the file.
#[test]
fn did_webvh_rotate_finishes_a_rotation_that_stopped_before_the_log() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "--version-time"];
    let did = env.json(&[&args[..], &["2026-01-01T00:00:00Z", "-o", log]].concat(), "")[0]["did"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = env.sign("https://a.example", "2026-01-15T00:00:00Z");
    let old = env.read("keys/default.json");
    let committed = env.read("dids/default.next.key.json");
    let rotate =
        || env.cmd().args(["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log]).assert();

    // The stopped rotation's state: the committed key is active, the log is not rotated.
    std::fs::write(env.file("keys/default.json"), &committed).unwrap();
    rotate().failure().stderr(predicate::str::contains("dids/default.retired-1.key.json"));
    // A retired key that is not an update key of the log is not used.
    std::fs::write(env.file("dids/default.retired-1.key.json"), &committed).unwrap();
    rotate().failure().stderr(predicate::str::contains("dids/default.retired-1.key.json"));

    std::fs::write(env.file("dids/default.retired-1.key.json"), &old).unwrap();
    assert_eq!(
        env.json(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log], "")[0]["version"],
        2
    );
    assert_eq!(env.read("dids/default.retired-1.key.json"), old, "the retired key is kept");
    let did_of = |text: &str| serde_json::from_str::<Json>(text).unwrap()["did"].clone();
    assert_eq!(did_of(&env.read("keys/default.json")), did_of(&committed));

    // The new key signs, and atoms from both keys verify.
    let after = env.sign("https://b.example", "2026-02-15T00:00:00Z");
    assert!(after.contains(&format!("{did}#key-2")), "{after}");
    env.server.publish("/.well-known/did.jsonl", env.read("did.jsonl"));
    let results = env.verify(&[], &format!("{before}{after}"));
    assert!(results.iter().all(|r| r["valid"] == true), "{results:?}");
}

/// See #276: a rotation never replaces a retired key with a different one.
#[test]
fn did_webvh_rotate_keeps_a_different_retired_key() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    env.run(&["key", "new", "other"], "");
    let log = env.file("did.jsonl");
    let args = ["did", "webvh", "create", "--domain", "example.com", "--version-time", "2026-01-01T00:00:00Z", "-o"];
    env.run(&[&args[..], &[log.to_str().unwrap()]].concat(), "");
    let other = env.read("keys/other.json");
    std::fs::write(env.file("dids/default.retired-1.key.json"), &other).unwrap();
    env.cmd()
        .args(["did", "webvh", "rotate", "-o", log.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("dids/default.retired-1.key.json holds a different key"));
    assert_eq!(env.read("dids/default.retired-1.key.json"), other);
}

/// See #276: a rotation that stopped after saving the log, and before
/// replacing the committed next key with the pending one, is finished by the
/// next rotation, which then rotates to the pending key.
#[test]
fn did_webvh_rotate_finishes_a_rotation_that_stopped_after_the_log() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "--version-time"];
    env.run(&[&args[..], &["2026-01-01T00:00:00Z", "-o", log]].concat(), "");
    let rotate = |time: &str| env.json(&["did", "webvh", "rotate", "--version-time", time, "-o", log], "");
    rotate("2026-02-01T00:00:00Z");

    // The stopped rotation's state: the fresh next key is still pending, and
    // the committed next key file still holds the now active key.
    let fresh = env.read("dids/default.next.key.json");
    // A pending key that the log did not commit to is never installed.
    let active = env.read("keys/default.json");
    std::fs::write(env.file("dids/default.next.key.json"), &active).unwrap();
    std::fs::write(env.file("dids/default.next.pending.key.json"), env.read("dids/default.retired-1.key.json"))
        .unwrap();
    env.cmd().args(["did", "webvh", "rotate", "--version-time", "2026-03-01T00:00:00Z", "-o", log]).assert().failure();
    assert_eq!(env.read("dids/default.next.key.json"), active, "an uncommitted pending key is not installed");
    std::fs::write(env.file("dids/default.next.pending.key.json"), &fresh).unwrap();
    std::fs::write(env.file("dids/default.next.key.json"), env.read("keys/default.json")).unwrap();

    assert_eq!(rotate("2026-03-01T00:00:00Z")[0]["version"], 3);
    let did_of = |text: &str| serde_json::from_str::<Json>(text).unwrap()["did"].clone();
    assert_eq!(did_of(&env.read("keys/default.json")), did_of(&fresh));
    assert!(!env.file("dids/default.next.pending.key.json").exists());
    assert_eq!(rotate("2026-04-01T00:00:00Z")[0]["version"], 4);
}

/// #292: when a log that the honest one does not extend was cached first,
/// the refusal names `trust did forget`, which drops the cache entry so the
/// honest log is taken.
#[test]
fn did_forget_drops_a_cached_log_the_honest_one_does_not_extend() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let create = ["did", "webvh", "create", "--domain", "example.com"];
    let did = env.json(&[&create[..], &["--version-time", "2026-01-01T00:00:00Z", "-o", log]].concat(), "")[0]["did"]
        .as_str()
        .unwrap()
        .to_owned();
    // The cache holds a log the honest one does not extend: a fork rotated
    // from the same version 1 at another time. (Not the honest log's
    // prefix: a refused older copy gets no `forget` advice, #344.)
    let (key, identity) = (env.read("keys/default.json"), env.read("dids/default.json"));
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log], "");
    let honest = env.file("honest.jsonl");
    std::fs::write(&honest, env.read("did.jsonl")).unwrap();
    std::fs::write(env.file("keys/default.json"), key).unwrap();
    std::fs::write(env.file("dids/default.json"), identity).unwrap();
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-03-01T00:00:00Z", "-o", log], "");
    env.run(&["--offline", "did", "resolve", &did, "--log", log], "");
    let honest = honest.to_str().unwrap();
    env.cmd()
        .args(["--offline", "did", "resolve", &did, "--log", honest])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"versionNumber\":2"))
        .stdout(predicate::str::contains("2026-03-01T00:00:00Z"))
        .stderr(predicate::str::contains(format!("trust did forget {did}")));

    assert_eq!(env.json(&["did", "forget", &did], ""), [serde_json::json!({ "did": did, "forgotten": true })]);
    assert_eq!(env.json(&["did", "forget", &did], ""), [serde_json::json!({ "did": did, "forgotten": false })]);
    env.cmd()
        .args(["--offline", "did", "resolve", &did])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not in the cache"));
    let resolved = env.json(&["--offline", "did", "resolve", &did, "--log", honest], "");
    assert_eq!(resolved[0]["didDocumentMetadata"]["versionNumber"], 2);
    assert_eq!(resolved[0]["didDocumentMetadata"]["versionTime"], "2026-02-01T00:00:00Z", "the honest log");
    env.cmd().args(["did", "forget", "not-a-did"]).assert().failure();
}

/// The published file is replaced whole, never rewritten in place (#289):
/// another name for the old file (a hard link here; a web server's open
/// copy in practice) keeps the old bytes, and no temporary file is left.
#[cfg(unix)]
#[test]
fn did_publish_replaces_the_output_file_whole() {
    let env = Env::new();
    env.run(&["key", "new", "org"], "");
    let doc = env.file("site").join("did.json");
    std::fs::create_dir_all(doc.parent().unwrap()).unwrap();
    std::fs::write(&doc, "old\n").unwrap();
    let old = env.file("old.json");
    std::fs::hard_link(&doc, &old).unwrap();
    env.run(&["did", "web", "create", "--key", "org", "--domain", "example.com", "-o", doc.to_str().unwrap()], "");
    assert!(env.read("site/did.json").contains("did:web:example.com"));
    assert_eq!(env.read("old.json"), "old\n", "the old file was replaced, not truncated and rewritten");
    let names: Vec<_> = std::fs::read_dir(doc.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["did.json"]);
}

/// `-o` keeps the user's file (#308): through a symbolic link, the file it
/// points to is replaced and the link stays; an existing file keeps the
/// mode the user gave it.
#[cfg(unix)]
#[test]
fn did_publish_writes_through_a_symlink_and_keeps_the_mode() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    env.run(&["key", "new", "org"], "");
    let site = env.file("site");
    std::fs::create_dir_all(&site).unwrap();
    let real = site.join("did.json");
    std::fs::write(&real, "old\n").unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
    let link = env.file("did.json");
    std::os::unix::fs::symlink("site/did.json", &link).unwrap();

    env.run(&["did", "web", "create", "--key", "org", "--domain", "example.com", "-o", link.to_str().unwrap()], "");
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link stays a link");
    assert!(env.read("site/did.json").contains("did:web:example.com"), "the file it points to is replaced");
    assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o7777, 0o640, "and keeps its mode");
    let names: Vec<_> = std::fs::read_dir(&site).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["did.json"], "no temporary file is left");
}

/// Caching a `did:webvh` log takes the DID's cache lock (#320), with the
/// same wait, `TRUST_LOCK_TIMEOUT` and error as the store lock; another
/// run's lock is left alone, and the cache is not touched without it.
#[test]
fn caching_a_webvh_log_waits_for_its_cache_lock() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let create = ["did", "webvh", "create", "--domain", "example.com"];
    let did = env.json(&[&create[..], &["--version-time", "2026-01-01T00:00:00Z", "-o", log]].concat(), "")[0]["did"]
        .as_str()
        .unwrap()
        .to_owned();
    env.run(&["--offline", "did", "resolve", &did, "--log", log], "");
    let cache = env.file("cache/did");
    let entries: Vec<_> = std::fs::read_dir(&cache).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    let mut lock = entries[0].clone().into_os_string();
    lock.push(".lock");
    std::fs::write(&lock, "1\n").unwrap();
    let cached = std::fs::read(&entries[0]).unwrap();

    env.run(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log], "");
    env.cmd()
        .env("TRUST_LOCK_TIMEOUT", "1")
        .args(["--offline", "did", "resolve", &did, "--log", log])
        .assert()
        .failure()
        .stderr(predicate::str::contains("the store is locked").and(predicate::str::contains(".json.lock")));
    assert_eq!(std::fs::read(&entries[0]).unwrap(), cached, "nothing is cached without the lock");
    assert!(std::path::Path::new(&lock).exists(), "another run's lock is left alone");

    std::fs::remove_file(&lock).unwrap();
    let resolved = env.json(&["--offline", "did", "resolve", &did, "--log", log], "");
    assert_eq!(resolved[0]["didDocumentMetadata"]["versionNumber"], 2);
}

/// #344 (S-4): `did webvh create --force` keeps the replaced identity's
/// keys. When the `-o` write fails, the old identity and its committed next
/// key are untouched, so it can still rotate. When it succeeds, the old
/// identity and its kept keys move to `dids/NAME.replaced-N.*`, and the new
/// DID's rotation removes none of them.
#[test]
fn did_webvh_create_force_keeps_the_replaced_identitys_keys() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let create = |domain: &'static str, time: &'static str| {
        let mut args = vec!["did", "webvh", "create", "--domain", domain, "--version-time", time];
        args.extend(["--force", "--prerotate"]);
        args
    };
    let old = env.json(&[&create("example.com", "2026-01-01T00:00:00Z")[..], &["-o", log]].concat(), "")[0]["did"]
        .as_str()
        .unwrap()
        .to_owned();
    // A key file's secret (its `name` follows the file).
    let key = |file: &str| serde_json::from_str::<Json>(&env.read(file)).unwrap()["secretKeyMultibase"].clone();
    let committed = env.read("dids/default.next.key.json");
    let identity = env.read("dids/default.json");

    // The `-o` write fails (a directory).
    let dir = env.file("adir");
    std::fs::create_dir(&dir).unwrap();
    env.cmd()
        .args([&create("example.org", "2026-01-15T00:00:00Z")[..], &["-o", dir.to_str().unwrap()]].concat())
        .assert()
        .failure();
    assert_eq!(env.read("dids/default.next.key.json"), committed, "the committed next key is kept");
    assert_eq!(env.read("dids/default.json"), identity, "the identity is kept");
    assert!(!env.file("dids/default.replaced-1.json").exists());
    let rotate = |time: &str| env.run(&["did", "webvh", "rotate", "--version-time", time, "-o", log], "");
    rotate("2026-02-01T00:00:00Z");

    // A replace that succeeds (here without pre-rotation) moves it aside.
    let rotated = env.read("dids/default.json");
    let next = key("dids/default.next.key.json");
    let retired = key("dids/default.retired-1.key.json");
    let args = ["did", "webvh", "create", "--domain", "example.org", "--force"];
    let new = env.json(&[&args[..], &["--version-time", "2026-03-01T00:00:00Z", "-o", log]].concat(), "")[0]["did"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(new, old);
    assert_eq!(env.read("dids/default.replaced-1.json"), rotated);
    assert_eq!(key("dids/default.replaced-1.next.key.json"), next);
    assert_eq!(key("dids/default.replaced-1.retired-1.key.json"), retired);
    assert!(!env.file("dids/default.next.key.json").exists());
    assert!(!env.file("dids/default.retired-1.key.json").exists());
    rotate("2026-04-01T00:00:00Z");
    assert_eq!(key("dids/default.replaced-1.next.key.json"), next, "the new DID's rotation keeps it");
    assert_eq!(key("dids/default.replaced-1.retired-1.key.json"), retired);

    // The next replace takes the next free number, and installs its next key.
    env.run(&[&create("example.net", "2026-05-01T00:00:00Z")[..], &["-o", log]].concat(), "");
    assert!(env.file("dids/default.replaced-2.json").exists());
    assert!(env.file("dids/default.next.key.json").exists());
    assert!(!env.file("dids/default.next.created.key.json").exists());
    rotate("2026-06-01T00:00:00Z");
}

/// #344 (S-11): `trust verify`'s stdout JSON `error`, for an issuer whose
/// DID it resolves, escapes what the credential put in it: core echoes a
/// property name as it is, and `serde_json` escapes only the C0 controls, so
/// a C1 control (`\u{9b}`, a CSI) or a bidi override would be printed raw.
#[test]
fn control_characters_in_a_credential_never_reach_verify_stdout() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let doc = env.file("did.json");
    env.run(&["did", "web", "create", "--domain", "example.com", "-o", doc.to_str().unwrap()], "");
    env.server.publish("/.well-known/did.json", env.read("did.json"));
    let atom = env.run(&["atom", "-t", "https://sushi.example", "-v", "1", "--sign"], "");
    let mut atom: Json = serde_json::from_str(&atom).unwrap();
    atom["proof"]["\u{9b}2K\u{202e}"] = true.into();
    let output = env.cmd().arg("verify").write_stdin(atom.to_string()).output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let result: Json = serde_json::from_str(stdout.trim()).unwrap();
    assert!(result["error"].as_str().unwrap().contains(r"\u{9b}2K\u{202e}"), "{result}");
    assert!(!stdout.contains('\u{9b}') && !stdout.contains('\u{202e}'), "{stdout:?}");
}

/// Creates the default key and its did:webvh identity, with pre-rotation,
/// writing the log to `did.jsonl`; then leaves the state of a `create` that
/// stopped after saving the identity (#344, S-4): the committed next key is
/// still `dids/default.next.created.key.json`. Returns that file's text.
fn stopped_create(env: &Env) -> String {
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "--version-time"];
    env.run(&[&args[..], &["2026-01-01T00:00:00Z", "-o", log.to_str().unwrap()]].concat(), "");
    std::fs::rename(env.file("dids/default.next.key.json"), env.file("dids/default.next.created.key.json")).unwrap();
    env.read("dids/default.next.created.key.json")
}

/// The `did` of a key file's text.
fn key_did(text: &str) -> Json {
    serde_json::from_str::<Json>(text).unwrap()["did"].clone()
}

/// #344 (S-4): `rotate` finishes a `create` that stopped after saving the
/// identity: it rotates to the key left in `NAME.next.created`.
#[test]
fn did_webvh_rotate_finishes_a_create_that_stopped() {
    let env = Env::new();
    let created = stopped_create(&env);
    let log = env.file("did.jsonl");
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log.to_str().unwrap()], "");
    assert_eq!(key_did(&env.read("keys/default.json")), key_did(&created), "it rotates to the created key");
    assert!(!env.file("dids/default.next.created.key.json").exists());
    assert!(env.file("dids/default.next.key.json").exists(), "the fresh next key is committed");
}

/// #344 (S-4): a `create --force --prerotate` never replaces the next key a
/// stopped `create` left in `NAME.next.created`, even when its own `-o`
/// write then fails: the identity it would replace can still rotate.
#[test]
fn did_webvh_create_force_never_replaces_a_created_next_key() {
    let env = Env::new();
    let created = stopped_create(&env);
    let dir = env.file("adir");
    std::fs::create_dir(&dir).unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.org", "--force", "--prerotate", "-o"];
    env.cmd()
        .args([&args[..], &[dir.to_str().unwrap()]].concat())
        .assert()
        .failure()
        .stderr(predicate::str::contains("default.next.created.key.json"));
    assert_eq!(env.read("dids/default.next.created.key.json"), created, "the created next key is kept");
    let log = env.file("did.jsonl");
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log.to_str().unwrap()], "");
    assert_eq!(key_did(&env.read("keys/default.json")), key_did(&created));
}

/// #344 (S-4): a `create --force` that succeeds moves the next key a
/// stopped `create` left in `NAME.next.created` aside with the identity it
/// replaces. The fresh next key of a `create --force --prerotate` is the
/// new identity's: it is not moved aside with the old one.
#[test]
fn did_webvh_create_force_moves_a_created_next_key_aside() {
    let env = Env::new();
    let created = stopped_create(&env);
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let create = ["did", "webvh", "create", "--force", "--version-time", "2026-02-01T00:00:00Z", "-o", log];
    env.run(&[&create[..], &["--domain", "example.org"]].concat(), "");
    let aside = env.read("dids/default.replaced-1.next.created.key.json");
    assert_eq!(key_did(&aside), key_did(&created), "kept with its identity");
    assert!(!env.file("dids/default.next.created.key.json").exists());

    env.run(&[&create[..], &["--domain", "example.net", "--prerotate"]].concat(), "");
    assert!(env.file("dids/default.replaced-2.json").exists());
    assert!(!env.file("dids/default.replaced-2.next.created.key.json").exists(), "the fresh key stays");
    assert!(!env.file("dids/default.next.created.key.json").exists());
    let next = env.read("dids/default.next.key.json");
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-03-01T00:00:00Z", "-o", log], "");
    assert_eq!(key_did(&env.read("keys/default.json")), key_did(&next), "the new identity rotates to it");
}

/// #344 (S-4): `did web create --force` moves the identity it replaces, and
/// its kept keys, aside to `dids/NAME.replaced-N.*`.
#[test]
fn did_web_create_force_moves_the_old_identity_aside() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "-o"];
    env.run(&[&args[..], &[log.to_str().unwrap()]].concat(), "");
    let identity = env.read("dids/default.json");
    let next = env.read("dids/default.next.key.json");
    let doc = env.file("did.json");
    env.run(&["did", "web", "create", "--domain", "example.org", "--force", "-o", doc.to_str().unwrap()], "");
    assert_eq!(env.read("dids/default.replaced-1.json"), identity);
    assert_eq!(key_did(&env.read("dids/default.replaced-1.next.key.json")), key_did(&next));
    assert!(!env.file("dids/default.next.key.json").exists());
    assert_eq!(env.json(&["did", "show"], "")[0]["did"], "did:web:example.org");
}

/// Unpadded base64url (RFC 4648 §5), as in a JWS.
fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        for i in 0..=chunk.len() {
            text.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    text
}

/// #344 (S-11): `trust verify`'s stdout JSON `error` for a vc+jwt, from an
/// issuer whose DID it resolves, escapes what the JWT put in it: core echoes
/// an unknown `alg` as it is.
#[test]
fn control_characters_in_a_vc_jwt_never_reach_verify_stdout() {
    assert_eq!(base64url(b"{\"a\":1}"), "eyJhIjoxfQ");
    let env = Env::new();
    env.run(&["key", "new"], "");
    let doc = env.file("did.json");
    env.run(&["did", "web", "create", "--domain", "example.com", "-o", doc.to_str().unwrap()], "");
    env.server.publish("/.well-known/did.json", env.read("did.json"));
    let atom = env.run(&["atom", "-t", "https://sushi.example", "-v", "1", "--sign"], "");
    let jwt = env.run(&["convert", "--to", "vc-jwt"], &atom);
    let (_, rest) = jwt.trim().split_once('.').unwrap();
    let header = serde_json::json!({ "alg": "\u{9b}2K\u{202e}", "typ": "vc+jwt", "kid": "did:web:example.com#key-1" });
    let jwt = format!("{}.{rest}", base64url(header.to_string().as_bytes()));
    let output = env.cmd().arg("verify").write_stdin(jwt).output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let result: Json = serde_json::from_str(stdout.trim()).unwrap();
    assert!(result["error"].as_str().unwrap().contains(r"\u{9b}2K\u{202e}"), "{result}");
    assert!(!stdout.contains('\u{9b}') && !stdout.contains('\u{202e}'), "{stdout:?}");
}

/// #363: a `create --prerotate` whose `-o` write fails removes the
/// `NAME.next.created` marker it saved (no log commits to that key), so a
/// later `create --prerotate` of the same key goes through.
#[test]
fn did_webvh_create_that_fails_its_write_leaves_no_created_next_key() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let dir = env.file("adir");
    std::fs::create_dir(&dir).unwrap();
    let create = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "-o"];
    env.cmd().args([&create[..], &[dir.to_str().unwrap()]].concat()).assert().failure();
    assert!(!env.file("dids/default.next.created.key.json").exists(), "the marker of the failed create goes");
    assert!(!env.file("dids/default.json").exists());
    let log = env.file("did.jsonl");
    env.run(&[&create[..], &[log.to_str().unwrap()]].concat(), "");
    assert!(env.file("dids/default.json").exists());
    assert!(env.file("dids/default.next.key.json").exists());
    assert!(!env.file("dids/default.next.created.key.json").exists());
}

/// #363: the error for a `NAME.next.created` marker names what the
/// identity holds: none (a `create` stopped after it wrote its log and
/// before it saved the identity), or one whose log commits to the key.
#[test]
fn did_webvh_create_names_the_state_of_a_created_next_key() {
    let env = Env::new();
    let created = stopped_create(&env);
    let args = ["did", "webvh", "create", "--domain", "example.org", "--force", "--prerotate", "-o", "-"];
    env.cmd()
        .args(args)
        .assert()
        .failure()
        .stderr(predicate::str::contains("commits to"))
        .stderr(predicate::str::contains("Rename it to"))
        .stderr(predicate::str::contains("has no identity").not());

    std::fs::remove_file(env.file("dids/default.json")).unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.org", "--prerotate", "-o", "-"];
    env.cmd()
        .args(args)
        .assert()
        .failure()
        .stderr(predicate::str::contains("key `default` has no identity"))
        .stderr(predicate::str::contains("move it aside"));
    assert_eq!(env.read("dids/default.next.created.key.json"), created, "the marker is kept");
}

/// #364: `create` refuses to overwrite a stray `NAME.next.key.json` (key
/// material, with no identity to replace) without `--force`, as it refuses
/// to replace an identity; `--force` replaces it.
#[test]
fn did_webvh_create_refuses_a_stray_next_key_without_force() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let stray = env.file("dids/default.next.key.json");
    std::fs::create_dir_all(stray.parent().unwrap()).unwrap();
    std::fs::write(&stray, env.read("keys/default.json")).unwrap();
    let stray_text = env.read("dids/default.next.key.json");
    let log = env.file("did.jsonl");
    let create = ["did", "webvh", "create", "--domain", "example.com", "--version-time", "2026-01-01T00:00:00Z", "-o"];
    let create = [&create[..], &[log.to_str().unwrap()]].concat();
    for extra in [&["--prerotate"][..], &[]] {
        env.cmd()
            .args([&create[..], extra].concat())
            .assert()
            .failure()
            .stderr(predicate::str::contains("dids/default.next.key.json holds a next key"));
        assert_eq!(env.read("dids/default.next.key.json"), stray_text, "the stray key is kept");
        assert!(!env.file("dids/default.json").exists());
        assert!(!env.file("dids/default.next.created.key.json").exists());
    }
    env.run(&[&create[..], &["--prerotate", "--force"]].concat(), "");
    assert_ne!(env.read("dids/default.next.key.json"), stray_text, "--force replaces it");
    let rotate = ["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log.to_str().unwrap()];
    env.run(&rotate, "");
}

/// #363: the error for a `NAME.next.created` marker names an identity whose
/// log does not commit to the key (it was made without `--prerotate`), and
/// keeps the marker.
#[test]
fn did_webvh_create_names_an_identity_that_does_not_commit_to_a_created_next_key() {
    let env = Env::new();
    let created = stopped_create(&env);
    std::fs::remove_file(env.file("dids/default.json")).unwrap();
    let log = env.file("other.jsonl");
    env.run(&["did", "webvh", "create", "--domain", "example.org", "-o", log.to_str().unwrap()], "");
    let args = ["did", "webvh", "create", "--domain", "example.org", "--force", "--prerotate", "-o", "-"];
    env.cmd()
        .args(args)
        .assert()
        .failure()
        .stderr(predicate::str::contains("the identity of key `default`, does not commit to it"))
        .stderr(predicate::str::contains("move it aside"))
        .stderr(predicate::str::contains("Rename it to").not());
    assert_eq!(env.read("dids/default.next.created.key.json"), created, "the marker is kept");
}

/// #363: a `create --prerotate` whose `-o` write fails keeps its marker when
/// the read-back of the `-o` file fails (here a mode-0200 file in a
/// directory the write cannot add to), and says so: a file it cannot read
/// may hold the log. Skipped, saying so, where the caller reads it anyway
/// (root).
#[cfg(unix)]
#[test]
fn did_webvh_create_keeps_its_marker_when_the_read_back_fails() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    env.run(&["key", "new"], "");
    let dir = env.file("locked");
    std::fs::create_dir(&dir).unwrap();
    let log = dir.join("did.jsonl");
    std::fs::write(&log, "x").unwrap();
    std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o200)).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let unlock = || std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    if std::fs::read(&log).is_ok() {
        unlock();
        eprintln!("skipped: this caller reads a mode-0200 file");
        return;
    }
    let create = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "-o", log.to_str().unwrap()];
    let assert = env.cmd().args(create).assert();
    unlock();
    assert
        .failure()
        .stderr(predicate::str::contains("dids/default.next.created.key.json, the next key of this log, is kept"))
        .stderr(predicate::str::contains("back failed"));
    assert!(env.file("dids/default.next.created.key.json").exists(), "the marker is kept");
    assert!(!env.file("dids/default.json").exists());
}

/// Writes a stray next key for the default key (`dids/default.next.key.json`
/// with no identity, #364): a copy of another key's file. Returns its bytes.
fn stray_next_key(env: &Env) -> Vec<u8> {
    env.run(&["key", "new"], "");
    env.run(&["key", "new", "other"], "");
    let stray = env.file("dids/default.next.key.json");
    std::fs::create_dir_all(stray.parent().unwrap()).unwrap();
    std::fs::copy(env.file("keys/other.json"), &stray).unwrap();
    std::fs::read(&stray).unwrap()
}

/// #374: `did webvh create --force --prerotate`, for a key with no identity,
/// moves a stray `NAME.next.key.json` aside to
/// `dids/NAME.replaced-N.next.key.json` (its bytes as they were), says so on
/// stderr, and only then installs the new next key. A file of any kind at
/// `NAME.replaced-1.*` takes that number.
#[test]
fn did_webvh_create_force_moves_a_stray_next_key_aside() {
    let env = Env::new();
    let stray = stray_next_key(&env);
    std::fs::write(env.file("dids/default.replaced-1.notes"), "taken").unwrap();
    let log = env.file("did.jsonl");
    let args = ["did", "webvh", "create", "--domain", "example.com", "--force", "--prerotate"];
    let args = [&args[..], &["--version-time", "2026-01-01T00:00:00Z", "-o", log.to_str().unwrap()]].concat();
    env.cmd()
        .args(&args)
        .assert()
        .success()
        .stderr(predicate::str::contains("dids/default.next.key.json held a next key"))
        .stderr(predicate::str::contains("kept as dids/default.replaced-2.next.key.json"));
    assert_eq!(std::fs::read(env.file("dids/default.replaced-2.next.key.json")).unwrap(), stray, "its bytes are kept");
    assert!(!env.file("dids/default.replaced-1.next.key.json").exists());
    assert!(!env.file("dids/default.replaced-2.json").exists(), "no identity is made up for it");
    let next = env.read("dids/default.next.key.json");
    assert_ne!(next.as_bytes(), &stray[..], "the new next key is installed");
    assert!(!env.file("dids/default.next.created.key.json").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(env.file("dids/default.replaced-2.next.key.json")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "the copy is private");
    }
    let rotate = ["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log.to_str().unwrap()];
    env.run(&rotate, "");
    assert_eq!(key_did(&env.read("keys/default.json")), key_did(&next), "the new identity rotates to its own key");
    assert_eq!(
        std::fs::read(env.file("dids/default.replaced-2.next.key.json")).unwrap(),
        stray,
        "the rotation keeps it"
    );

    // A replace of that identity takes the next free number, past the
    // moved stray key (its `N` holds no identity).
    env.run(&args, "");
    assert!(env.file("dids/default.replaced-3.json").exists());
    assert_eq!(std::fs::read(env.file("dids/default.replaced-2.next.key.json")).unwrap(), stray);
}

/// #374: without `--prerotate`, `create --force` for a key with no identity
/// also moves a stray next key aside (it would sit beside an identity that
/// does not commit to it). A failed `-o` write leaves it where it was, with
/// no copy. Without `--force`, the #364 refusal stands.
#[test]
fn did_webvh_create_force_without_prerotate_moves_a_stray_next_key_aside() {
    let env = Env::new();
    let stray = stray_next_key(&env);
    let create = ["did", "webvh", "create", "--domain", "example.com", "-o"];
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    env.cmd()
        .args([&create[..], &[log]].concat())
        .assert()
        .failure()
        .stderr(predicate::str::contains("dids/default.next.key.json holds a next key"))
        .stderr(predicate::str::contains("--force moves it to dids/default.replaced-N.next.key.json"));
    assert_eq!(std::fs::read(env.file("dids/default.next.key.json")).unwrap(), stray);

    let dir = env.file("adir");
    std::fs::create_dir(&dir).unwrap();
    env.cmd().args([&create[..], &[dir.to_str().unwrap(), "--force"]].concat()).assert().failure();
    assert_eq!(std::fs::read(env.file("dids/default.next.key.json")).unwrap(), stray, "a failed write keeps it");
    assert!(!env.file("dids/default.replaced-1.next.key.json").exists());
    assert!(!env.file("dids/default.json").exists());

    env.cmd()
        .args([&create[..], &[log, "--force"]].concat())
        .assert()
        .success()
        .stderr(predicate::str::contains("kept as dids/default.replaced-1.next.key.json"));
    assert_eq!(std::fs::read(env.file("dids/default.replaced-1.next.key.json")).unwrap(), stray);
    assert!(!env.file("dids/default.next.key.json").exists(), "moved, not left beside the new identity");
    assert!(env.file("dids/default.json").exists());
}

/// #374: a stray `NAME.next.key.json` that is not a regular file stops a
/// `create --force` before its `-o` write: nothing is written, and the file
/// is left for the user.
#[cfg(unix)]
#[test]
fn did_webvh_create_force_stops_at_a_stray_next_key_it_cannot_copy() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let stray = env.file("dids/default.next.key.json");
    std::fs::create_dir_all(&stray).unwrap();
    let log = env.file("did.jsonl");
    let args = ["did", "webvh", "create", "--domain", "example.com", "--force", "--prerotate", "-o"];
    env.cmd()
        .args([&args[..], &[log.to_str().unwrap()]].concat())
        .assert()
        .failure()
        .stderr(predicate::str::contains("dids/default.next.key.json is not a key file"));
    assert!(stray.is_dir());
    assert!(!log.exists(), "the log is not written");
    assert!(!env.file("dids/default.json").exists());
    assert!(!env.file("dids/default.next.created.key.json").exists());
    assert!(!env.file("dids/default.replaced-1.next.key.json").exists());
}

/// #374: a `create --force` (no `--prerotate`) whose copy of a stray next
/// key fails keeps the stray where it was: it is never removed before its
/// copy exists. `dids/` is made mode 0300 (write and search, no read), so
/// the copy fails when it lists `dids/` for a free `NAME.replaced-N`, while
/// a removal there would still succeed. Skipped, saying so, where the
/// caller lists it anyway (root).
#[cfg(unix)]
#[test]
fn did_webvh_create_force_keeps_a_stray_next_key_its_copy_failed_for() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    let stray = stray_next_key(&env);
    let log = env.file("did.jsonl");
    let dids = env.file("dids");
    std::fs::set_permissions(&dids, std::fs::Permissions::from_mode(0o300)).unwrap();
    let unlock = || std::fs::set_permissions(&dids, std::fs::Permissions::from_mode(0o700)).unwrap();
    if std::fs::read_dir(&dids).is_ok() {
        unlock();
        eprintln!("skipped: this caller lists a mode-0300 directory");
        return;
    }
    let create = ["did", "webvh", "create", "--domain", "example.com", "--force", "-o", log.to_str().unwrap()];
    let assert = env.cmd().args(create).assert();
    unlock();
    assert.failure().stderr(predicate::str::contains(format!("listing {}", dids.display())));
    assert_eq!(std::fs::read(env.file("dids/default.next.key.json")).unwrap(), stray, "the stray key is kept");
    let replaced = std::fs::read_dir(&dids)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("default.replaced-"));
    assert_eq!(replaced.count(), 0, "no copy is written");
    assert!(!env.file("dids/default.json").exists());
}

/// #386: `did webvh create --force` and `did web create --force` load every
/// key kept for the identity they replace before they write anything. A
/// kept key that will not load (here not a key file) stops the `create`,
/// naming it, with the `-o` file, the identity and its keys as they were,
/// and nothing copied aside.
#[test]
fn create_force_with_a_kept_key_that_will_not_load_writes_nothing() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "--version-time"];
    env.run(&[&args[..], &["2026-01-01T00:00:00Z", "-o", log]].concat(), "");
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log], "");
    std::fs::write(env.file("dids/default.retired-1.key.json"), "not a key file\n").unwrap();
    let dids = || {
        let mut names: Vec<_> = std::fs::read_dir(env.file("dids"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let (before, published, identity) = (dids(), env.read("did.jsonl"), env.read("dids/default.json"));
    for prerotate in [false, true] {
        let mut args = vec!["did", "webvh", "create", "--domain", "example.org", "--force", "-o", log];
        if prerotate {
            args.push("--prerotate");
        }
        env.cmd().args(&args).assert().failure().stderr(predicate::str::contains("default.retired-1.key.json"));
        assert_eq!(env.read("did.jsonl"), published, "the log is not written (prerotate {prerotate})");
        assert_eq!(env.read("dids/default.json"), identity, "the identity is kept (prerotate {prerotate})");
        assert_eq!(dids(), before, "nothing is written in dids/ (prerotate {prerotate})");
    }

    // `did web create --force` over the same identity.
    let doc = env.file("did.json");
    env.cmd()
        .args(["did", "web", "create", "--domain", "example.org", "--force", "-o", doc.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("default.retired-1.key.json"));
    assert!(!doc.exists(), "did.json is not written");
    assert_eq!(env.read("dids/default.json"), identity);
    assert_eq!(dids(), before);
}

/// #389 (S-2): `did webvh rotate`, `did webvh create`, `did web create` and
/// `key new|import --force` each take the identity lock
/// (`dids/NAME.json.lock`) before they read anything. While another run
/// holds it, each waits, then fails naming it, with every file as it was
/// and the lock (another run's) left alone. Once it goes, they run.
#[test]
fn identity_commands_wait_for_the_identity_lock() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    env.run(&["key", "new", "other"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "--version-time"];
    env.run(&[&args[..], &["2026-01-01T00:00:00Z", "-o", log]].concat(), "");
    let lock = env.file("dids/default.json.lock");
    std::fs::write(&lock, "1\n").unwrap();
    let files = ["did.jsonl", "keys/default.json", "dids/default.json", "dids/default.next.key.json"];
    let before: Vec<_> = files.iter().map(|f| env.read(f)).collect();
    let secret = env.run(&["key", "export", "other"], "");
    let doc = env.file("did.json");
    let doc = doc.to_str().unwrap();
    let rotate = ["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log];
    let runs: [(&[&str], &str); 5] = [
        (&rotate, ""),
        (&["did", "webvh", "create", "--domain", "example.org", "--force", "-o", log], ""),
        (&["did", "web", "create", "--domain", "example.org", "--force", "-o", doc], ""),
        (&["key", "new", "--force"], ""),
        (&["key", "import", "--force"], &secret),
    ];
    for (args, stdin) in runs {
        env.cmd()
            .env("TRUST_LOCK_TIMEOUT", "1")
            .args(args)
            .write_stdin(stdin)
            .assert()
            .failure()
            .stderr(predicate::str::contains("is locked").and(predicate::str::contains("default.json.lock")));
        let after: Vec<_> = files.iter().map(|f| env.read(f)).collect();
        assert_eq!(after, before, "nothing is written without the lock: {args:?}");
    }
    assert!(!std::path::Path::new(doc).exists());
    assert!(lock.exists(), "another run's lock is left alone");

    std::fs::remove_file(&lock).unwrap();
    assert_eq!(env.json(&rotate, "")[0]["version"], 2);
    assert!(!lock.exists(), "the rotation released its lock");
}

/// The key a `dids/` or `keys/` key file holds, and its pre-rotation hash.
fn next_key_hash_of(text: &str) -> String {
    let file: Json = serde_json::from_str(text).unwrap();
    let key = trustgraph_core::Keypair::from_secret_multibase(file["secretKeyMultibase"].as_str().unwrap()).unwrap();
    trustgraph_core::did::webvh::next_key_hash(&key.public())
}

/// #389 (S-2): two `did webvh rotate`s of one pre-rotated key started at
/// once never interleave. Both are given the same version time, so the one
/// that takes the lock second reads the first's log and refuses (its entry
/// would not be later), writing nothing: exactly one of each pair rotates.
/// After each pair the log commits to the next key on disk, no pending key
/// is left, and the active key is an update key, so rotations go on.
#[test]
fn racing_rotations_keep_the_committed_next_key() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "--version-time"];
    env.run(&[&args[..], &["2026-01-01T00:00:00Z", "-o", log]].concat(), "");
    for day in 2..10 {
        let time = format!("2026-02-{day:02}T00:00:00Z");
        let rotate =
            || env.cmd().args(["did", "webvh", "rotate", "--version-time", &time, "-o", log]).output().unwrap();
        let outputs = thread::scope(|s| {
            let racing = [s.spawn(rotate), s.spawn(rotate)];
            racing.map(|run| run.join().unwrap())
        });
        let rotated = outputs.iter().filter(|o| o.status.success()).count();
        assert_eq!(rotated, 1, "exactly one rotates (day {day}): {outputs:?}");
        let refused = outputs.iter().find(|o| !o.status.success()).unwrap();
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(stderr.contains("versionTime"), "the other reads the first's log: {stderr}");

        let identity: Json = serde_json::from_str(&env.read("dids/default.json")).unwrap();
        let entries: Vec<Json> =
            identity["didLog"].as_str().unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(entries.len(), day, "the create's entry, and one per rotation (day {day})");
        assert_eq!(env.read("did.jsonl"), identity["didLog"].as_str().unwrap(), "the published log is the saved one");
        let parameters = &entries.last().unwrap()["parameters"];
        let committed = next_key_hash_of(&env.read("dids/default.next.key.json"));
        assert_eq!(parameters["nextKeyHashes"], serde_json::json!([committed]), "day {day}");
        assert!(!env.file("dids/default.next.pending.key.json").exists());
    }
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-03-01T00:00:00Z", "-o", log], "");
}

/// #389 (S-3): `key new NAME --force` and `key import NAME --force` refuse
/// to replace a key that the key's did:webvh log lists in `updateKeys`
/// (here before and after a rotation): it may be the only key that can
/// update the DID. The error says to rotate; the key is kept, and `rotate`
/// still works. A did:web identity's key (the did:web advice), a key with
/// no identity, and a key whose did:webvh identity was moved aside are
/// replaced as before.
#[test]
fn key_force_refuses_to_replace_a_did_webvh_update_key() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    env.run(&["key", "new", "other"], "");
    let secret = env.run(&["key", "export", "other"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "--version-time"];
    env.run(&[&args[..], &["2026-01-01T00:00:00Z", "-o", log]].concat(), "");
    let refuses = |version: &str| {
        let key = env.read("keys/default.json");
        for (args, stdin) in [(&["key", "new", "default", "--force"][..], ""), (&["key", "import", "--force"], &secret)]
        {
            env.cmd()
                .args(args)
                .write_stdin(stdin)
                .assert()
                .failure()
                .stderr(predicate::str::contains("key `default` is an update key of did:webvh:"))
                .stderr(predicate::str::contains("trust did webvh rotate --key default"));
            assert_eq!(env.read("keys/default.json"), key, "the update key is kept ({version}): {args:?}");
        }
    };
    refuses("version 1");
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log], "");
    refuses("version 2");
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-03-01T00:00:00Z", "-o", log], "");

    // A did:web identity's key is replaced, as docs/identity.md says.
    let doc = env.file("did.json");
    env.run(&["did", "web", "create", "--domain", "example.org", "--key", "other", "-o", doc.to_str().unwrap()], "");
    let old = env.read("keys/other.json");
    env.run(&["key", "new", "other", "--force"], "");
    assert_ne!(env.read("keys/other.json"), old);

    // No identity, or one moved aside: replaced.
    env.run(&["key", "new", "third"], "");
    env.run(&["key", "new", "third", "--force"], "");
    std::fs::rename(env.file("dids/default.json"), env.file("aside.json")).unwrap();
    let old = env.read("keys/default.json");
    env.run(&["key", "import", "--force"], &secret);
    assert_ne!(env.read("keys/default.json"), old);
}

/// #394: `create --force` copies aside everything it replaces before it
/// writes `-o`. A copy whose name is taken (here a file in another case,
/// `dids/default.REPLACED-1.json`, which the name scan does not match and a
/// file system that ignores case opens as `default.replaced-1.json`) stops
/// the `create` with the `-o` file byte-identical, the identity and its
/// keys as they were, no next-key marker, the file in the way unchanged and
/// the copies it made removed. So for `did webvh create --force`
/// (`--prerotate` or not, the replaced identity's keys copied first), `did
/// web create --force`, and a stray next key. Skipped, saying so, where the
/// file system keeps case.
#[test]
fn create_force_with_a_taken_copy_name_leaves_the_log_unchanged() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let args = ["did", "webvh", "create", "--domain", "example.com", "--prerotate", "--version-time"];
    env.run(&[&args[..], &["2026-01-01T00:00:00Z", "-o", log]].concat(), "");
    env.run(&["did", "webvh", "rotate", "--version-time", "2026-02-01T00:00:00Z", "-o", log], "");
    let in_the_way = env.file("dids/default.REPLACED-1.json");
    std::fs::write(&in_the_way, "in the way\n").unwrap();
    if !env.file("dids/default.replaced-1.json").exists() {
        eprintln!("skipped: this file system keeps case");
        return;
    }
    let dids = || {
        let mut files: Vec<_> = std::fs::read_dir(env.file("dids"))
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())
            })
            .collect();
        files.sort();
        files
    };
    std::fs::write(env.file("did.json"), "an older did.json\n").unwrap();
    let (before, published, doc) = (dids(), std::fs::read(log).unwrap(), env.read("did.json"));
    let doc_path = env.file("did.json");
    let doc_path = doc_path.to_str().unwrap();
    let webvh = ["did", "webvh", "create", "--domain", "example.org", "--force", "-o", log];
    let runs = [
        [&webvh[..], &[]].concat(),
        [&webvh[..], &["--prerotate"]].concat(),
        vec!["did", "web", "create", "--domain", "example.org", "--force", "-o", doc_path],
    ];
    for args in runs {
        env.cmd()
            .args(&args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("dids/default.replaced-1.json already exists"));
        assert_eq!(std::fs::read(log).unwrap(), published, "did.jsonl is byte-identical: {args:?}");
        assert_eq!(env.read("did.json"), doc, "did.json is unchanged: {args:?}");
        assert_eq!(dids(), before, "dids/ is as it was, copies removed: {args:?}");
    }

    // A stray next key, for a key with no identity.
    env.run(&["key", "new", "k"], "");
    env.run(&["key", "new", "other"], "");
    std::fs::copy(env.file("keys/other.json"), env.file("dids/k.next.key.json")).unwrap();
    std::fs::write(env.file("dids/k.REPLACED-1.next.key.json"), "in the way\n").unwrap();
    let before = dids();
    for prerotate in [false, true] {
        let mut args = vec!["did", "webvh", "create", "--domain", "example.net", "--key", "k", "--force", "-o", log];
        if prerotate {
            args.push("--prerotate");
        }
        env.cmd().args(&args).assert().failure().stderr(predicate::str::contains("k.replaced-1.next.key.json"));
        assert_eq!(std::fs::read(log).unwrap(), published, "did.jsonl is byte-identical (prerotate {prerotate})");
        assert_eq!(dids(), before, "dids/ is as it was (prerotate {prerotate})");
    }
}

/// #411 (S-3): a did:webvh identity made without `--prerotate` has one
/// update key, `keys/NAME.json`. `did web create --force` moves that
/// identity aside to `dids/NAME.replaced-1.json`, and the key stays the only
/// one that can update or deactivate the did:webvh DID, which may still be
/// published. So `key new --force` and `key import --force` refuse to
/// replace it, name the replaced identity, and keep the key. Once that
/// identity is moved out of `dids/`, the key is replaced; a key file that is
/// not there is saved as well.
#[test]
fn key_force_refuses_to_replace_an_update_key_of_a_replaced_identity() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    env.run(&["key", "new", "other"], "");
    let secret = env.run(&["key", "export", "other"], "");
    let log = env.file("did.jsonl");
    env.run(&["did", "webvh", "create", "--domain", "example.com", "-o", log.to_str().unwrap()], "");
    let doc = env.file("did.json");
    env.run(&["did", "web", "create", "--domain", "example.org", "--force", "-o", doc.to_str().unwrap()], "");
    assert!(env.file("dids/default.replaced-1.json").exists());

    let key = env.read("keys/default.json");
    for (args, stdin) in [(&["key", "new", "default", "--force"][..], ""), (&["key", "import", "--force"], &secret)] {
        env.cmd()
            .args(args)
            .write_stdin(stdin)
            .assert()
            .failure()
            .stderr(predicate::str::contains("key `default` is an update key of did:webvh:"))
            .stderr(predicate::str::contains("move dids/default.replaced-1.json aside"));
        assert_eq!(env.read("keys/default.json"), key, "the update key is kept: {args:?}");
    }

    // NAME and the `.replaced-` infix in another case: still read.
    let (replaced, recased) = (env.file("dids/default.replaced-1.json"), env.file("dids/DEFAULT.Replaced-1.json"));
    std::fs::rename(&replaced, &recased).unwrap();
    let refused = env.cmd().args(["key", "new", "default", "--force"]).assert().failure();
    refused.stderr(predicate::str::contains("move dids/DEFAULT.Replaced-1.json aside"));
    assert_eq!(env.read("keys/default.json"), key, "the update key is kept (another case)");
    std::fs::rename(&recased, &replaced).unwrap();

    // The key file not there: saved.
    std::fs::rename(env.file("keys/default.json"), env.file("default.key.json")).unwrap();
    env.run(&["key", "new", "default", "--force"], "");
    std::fs::rename(env.file("default.key.json"), env.file("keys/default.json")).unwrap();

    // The replaced identity moved out of `dids/`: replaced.
    std::fs::rename(env.file("dids/default.replaced-1.json"), env.file("aside.json")).unwrap();
    env.run(&["key", "import", "--force"], &secret);
    assert_ne!(env.read("keys/default.json"), key);
}

/// #411 (S-4): beside a did:webvh identity, a key file that is there but
/// does not load (here unreadable, mode 000) may still hold an update key,
/// so `key new --force` refuses to replace it, says to move it aside, and
/// leaves it as it was.
#[cfg(unix)]
#[test]
fn key_force_refuses_to_replace_a_key_file_that_does_not_load() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    env.run(&["did", "webvh", "create", "--domain", "example.com", "-o", log.to_str().unwrap()], "");
    let path = env.file("keys/default.json");
    let key = env.read("keys/default.json");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let refused = env.cmd().args(["key", "new", "default", "--force"]).assert().failure();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    refused
        .stderr(predicate::str::contains("keys/default.json did not load"))
        .stderr(predicate::str::contains("move it aside first"));
    assert_eq!(env.read("keys/default.json"), key, "the key file is left as it was");
}

/// #411 (review note on did.rs's `logs.is_empty()` return): with no
/// did:webvh log (no identity, or a did:web one), there is no update key to
/// keep, so `key new --force` and `key import --force` still replace a key
/// file that does not load (here its `did` field is not its key's DID).
#[test]
fn key_force_replaces_a_key_file_that_does_not_load_with_no_did_webvh_log() {
    let env = Env::new();
    env.run(&["key", "new", "other"], "");
    let secret = env.run(&["key", "export", "other"], "");
    env.run(&["key", "new"], "");
    let doc = env.file("did.json");
    let corrupt = || {
        let mut file: Json = serde_json::from_str(&env.read("keys/default.json")).unwrap();
        file["did"] = Json::from("did:key:z6MkNotTheDidOfThisSecretKey");
        let text = serde_json::to_string(&file).unwrap();
        std::fs::write(env.file("keys/default.json"), &text).unwrap();
        text
    };
    for web in [false, true] {
        if web {
            env.run(&["did", "web", "create", "--domain", "example.org", "-o", doc.to_str().unwrap()], "");
        }
        for (args, stdin) in [(&["key", "new", "default", "--force"][..], ""), (&["key", "import", "--force"], &secret)]
        {
            let bad = corrupt();
            env.cmd().args(["key", "show", "default"]).assert().failure();
            env.run(args, stdin);
            assert_ne!(env.read("keys/default.json"), bad, "replaced: {args:?} (did:web identity: {web})");
            env.run(&["key", "show", "default"], "");
        }
    }
}

/// #374, #428: a stray `NAME.next.key.json` over the 1 MiB a key file may
/// hold (even a sparse one) stops a `create --force` before its `-o`
/// write, as one that is not a regular file does: nothing is written or
/// copied aside, and the file is left for the user.
#[test]
fn did_webvh_create_force_stops_at_a_stray_next_key_over_the_cap() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let stray = env.file("dids/default.next.key.json");
    std::fs::create_dir_all(stray.parent().unwrap()).unwrap();
    std::fs::File::create(&stray).unwrap().set_len((1 << 20) + 1).unwrap();
    let log = env.file("did.jsonl");
    let args = ["did", "webvh", "create", "--domain", "example.com", "--force", "--prerotate", "-o"];
    env.cmd()
        .args([&args[..], &[log.to_str().unwrap()]].concat())
        .assert()
        .failure()
        .stderr(predicate::str::contains("dids/default.next.key.json is not a key file"));
    assert_eq!(std::fs::metadata(&stray).unwrap().len(), (1 << 20) + 1, "left as it was");
    assert!(!log.exists(), "the log is not written");
    assert!(!env.file("dids/default.json").exists());
    assert!(!env.file("dids/default.replaced-1.next.key.json").exists());
}
