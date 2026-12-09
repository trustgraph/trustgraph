//! End-to-end tests for the resolver's per-run memo: each `did:web` issuer
//! is looked up once per run, whether the lookup fails or succeeds, and
//! whether or not its document can be cached; a refetch after a failed
//! signature replaces the memo only when it succeeds; and a lookup of your
//! own, unpublished DID says so (online, for a key that signs as it).

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Output;
use std::sync::{Arc, Mutex};
use std::thread;

use assert_cmd::Command;
use serde_json::Value as Json;
use tempfile::TempDir;

const WEB_DID: &str = "did:web:example.com:org";
const CREDENTIALS: usize = 5;

/// A tiny static web server: path → body, 404 otherwise. Counts requests.
#[derive(Clone)]
struct Server {
    origin: String,
    files: Arc<Mutex<HashMap<String, String>>>,
    hits: Arc<Mutex<usize>>,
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
                let mut header = String::new();
                while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                    header.clear();
                }
                let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                *state.hits.lock().unwrap() += 1;
                let response = match state.files.lock().unwrap().get(&path) {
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

    fn hits(&self) -> usize {
        *self.hits.lock().unwrap()
    }
}

/// `trust ARGS` in `home`, online, against `server`.
fn trust(home: &Path, server: &Server, args: &[&str], stdin: &str) -> Output {
    let mut cmd = Command::cargo_bin("trust").unwrap();
    cmd.env("TRUST_HOME", home)
        .env("TRUST_DID_TEST_ORIGIN", &server.origin)
        .env_remove("TRUST_KEY")
        .env_remove("TRUST_OFFLINE")
        .args(args)
        .write_stdin(stdin.to_owned());
    cmd.output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

fn lines(output: &Output) -> Vec<Json> {
    stdout(output).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// A home whose key `org` signs as `WEB_DID`; returns it and its did.json.
fn issuer_home(server: &Server) -> (TempDir, String) {
    let home = common::tempdir().unwrap();
    let doc = home.path().join("did.json");
    let ok = |args: &[&str]| assert!(trust(home.path(), server, args, "").status.success(), "{args:?}");
    ok(&["key", "new", "org"]);
    let path = doc.to_str().unwrap();
    ok(&["did", "web", "create", "--key", "org", "--domain", "example.com", "--path", "org", "-o", path]);
    let document = fs::read_to_string(&doc).unwrap();
    (home, document)
}

/// `CREDENTIALS` credentials signed as `WEB_DID`, as NDJSON.
fn signed_by_web_did(issuer: &Path, server: &Server) -> String {
    (0..CREDENTIALS)
        .map(|n| {
            let target = format!("https://{n}.example");
            let args = ["atom", "--key", "org", "-t", &target, "-c", "sushi", "-v", "0.5", "--sign"];
            let output = trust(issuer, server, &args, "");
            assert!(output.status.success(), "{}", stderr(&output));
            stdout(&output)
        })
        .collect()
}

/// A home that holds no key for `WEB_DID`: its issuer is someone else.
fn reader_home() -> TempDir {
    common::tempdir().unwrap()
}

#[test]
fn verify_looks_up_a_failing_issuer_once() {
    let server = Server::start();
    let (issuer, _) = issuer_home(&server);
    let credentials = signed_by_web_did(issuer.path(), &server);
    // The did.json is not served: every lookup fails.
    let reader = reader_home();
    let output = trust(reader.path(), &server, &["verify"], &credentials);
    assert!(!output.status.success());
    let results = lines(&output);
    assert_eq!(results.len(), CREDENTIALS);
    assert!(results.iter().all(|r| r["valid"] == false && r["error"].as_str().unwrap().contains("not found")));
    assert!(!stdout(&output).contains("your own DID"), "not the reader's DID");
    assert_eq!(server.hits(), 1, "requests for {CREDENTIALS} credentials from one failing issuer");
}

#[test]
fn an_issuer_that_cannot_be_cached_is_fetched_once_per_run() {
    let server = Server::start();
    let (issuer, document) = issuer_home(&server);
    let credentials = signed_by_web_did(issuer.path(), &server);
    server.files.lock().unwrap().insert("/org/did.json".into(), document);
    // The DID cache can't be written: `cache` is a file.
    let reader = reader_home();
    fs::write(reader.path().join("cache"), "").unwrap();

    let output = trust(reader.path(), &server, &["add"], &credentials);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(lines(&output).len(), CREDENTIALS);
    assert_eq!(server.hits(), 1, "trust add: requests for {CREDENTIALS} credentials");

    let output = trust(reader.path(), &server, &["verify"], &credentials);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(lines(&output).iter().all(|r| r["valid"] == true));
    assert_eq!(server.hits(), 2, "trust verify: requests for {CREDENTIALS} credentials");

    for args in [&["lens", WEB_DID, "--signed-only"][..], &["query", "--signed-only"]] {
        let before = server.hits();
        let output = trust(reader.path(), &server, args, "");
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(lines(&output).len(), CREDENTIALS, "{args:?}: {}", stderr(&output));
        assert!(!stderr(&output).contains("skipped"), "{}", stderr(&output));
        assert_eq!(server.hits() - before, 1, "{args:?}: requests for {CREDENTIALS} records");
    }
}

#[test]
fn your_own_unpublished_did_web_is_named_as_the_cause() {
    let server = Server::start();
    let (home, _) = issuer_home(&server);
    let output =
        trust(home.path(), &server, &["rate", "--key", "org", "--target", "https://sushi.example", "--value", "1"], "");
    assert!(output.status.success(), "{}", stderr(&output));

    // Not published: the rating is skipped, and the warning says why.
    let output = trust(home.path(), &server, &["lens", WEB_DID, "--signed-only"], "");
    assert!(output.status.success(), "{}", stderr(&output));
    let warning = stderr(&output);
    assert!(warning.contains("its issuer does not resolve"), "{warning}");
    assert!(warning.contains(&format!("{WEB_DID} is your own DID (key `org`): it is not published yet")), "{warning}");
}

/// `count` credentials signed with `key` of `issuer`, as NDJSON.
fn signed_with(issuer: &Path, server: &Server, key: &str, count: usize) -> String {
    (0..count)
        .map(|n| {
            let target = format!("https://{key}-{n}.example");
            let args = ["atom", "--key", key, "-t", &target, "-c", "sushi", "-v", "0.5", "--sign"];
            let output = trust(issuer, server, &args, "");
            assert!(output.status.success(), "{}", stderr(&output));
            stdout(&output)
        })
        .collect()
}

/// Gives `WEB_DID` a new key, `org2`, in `issuer`; returns its new did.json
/// (which names only the new key).
fn rotate_web_did(issuer: &Path, server: &Server) -> String {
    let doc = issuer.join("did2.json");
    let ok = |args: &[&str]| assert!(trust(issuer, server, args, "").status.success(), "{args:?}");
    ok(&["key", "new", "org2"]);
    let path = doc.to_str().unwrap();
    ok(&["did", "web", "create", "--key", "org2", "--domain", "example.com", "--path", "org", "-o", path]);
    fs::read_to_string(&doc).unwrap()
}

/// A reader home that has `document` (an old copy of `WEB_DID`) in its DID
/// cache, fetched just now: `trust verify` of one credential `issuer`'s key
/// `org` signed.
fn reader_with_cached(issuer: &Path, server: &Server, document: &str) -> TempDir {
    let reader = reader_home();
    let credential = signed_with(issuer, server, "org", 1);
    server.files.lock().unwrap().insert("/org/did.json".into(), document.to_owned());
    let output = trust(reader.path(), server, &["verify"], &credential);
    assert!(output.status.success(), "{}", stderr(&output));
    server.files.lock().unwrap().remove("/org/did.json");
    reader
}

#[test]
fn after_a_key_rotation_every_credential_signed_by_the_new_key_verifies() {
    let server = Server::start();
    let (issuer, old_document) = issuer_home(&server);
    let reader = reader_with_cached(issuer.path(), &server, &old_document);
    // The issuer rotates its key: the server now serves only the new key.
    let new_document = rotate_web_did(issuer.path(), &server);
    server.files.lock().unwrap().insert("/org/did.json".into(), new_document);
    let credentials = signed_with(issuer.path(), &server, "org2", 2);

    let before = server.hits();
    let output = trust(reader.path(), &server, &["verify"], &credentials);
    let results = lines(&output);
    assert_eq!(results.len(), 2);
    // The first credential fails against the cached copy, so the DID is
    // fetched again; the second must use that new copy, not the old one.
    assert!(results.iter().all(|r| r["valid"] == true), "{}", stdout(&output));
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(server.hits() - before, 1, "one refetch for the rotated key");
}

#[test]
fn a_failed_refetch_keeps_the_earlier_copy() {
    let server = Server::start();
    let (issuer, old_document) = issuer_home(&server);
    let reader = reader_with_cached(issuer.path(), &server, &old_document);
    // A credential from a key the cached copy does not name, and then one
    // from the key it does. The server now serves nothing.
    rotate_web_did(issuer.path(), &server);
    let new_key = signed_with(issuer.path(), &server, "org2", 1);
    let old_key = signed_with(issuer.path(), &server, "org", 1);

    let output = trust(reader.path(), &server, &["verify"], &format!("{new_key}{old_key}"));
    let results = lines(&output);
    assert_eq!(results.len(), 2);
    // The new-key credential fails, and so does its refetch: the earlier
    // copy stands, and the old-key credential verifies against it.
    assert_eq!(results[0]["valid"], false, "{}", stdout(&output));
    assert_eq!(results[1]["valid"], true, "{}", stdout(&output));
}

#[test]
fn offline_your_own_did_is_not_named_as_the_cause() {
    let server = Server::start();
    let (home, _) = issuer_home(&server);
    let output =
        trust(home.path(), &server, &["rate", "--key", "org", "--target", "https://sushi.example", "--value", "1"], "");
    assert!(output.status.success(), "{}", stderr(&output));

    // Offline, the DID was never looked up on the network: not publishing
    // it is not the cause, so the warning does not say so.
    let output = trust(home.path(), &server, &["lens", WEB_DID, "--signed-only", "--offline"], "");
    assert!(output.status.success(), "{}", stderr(&output));
    let warning = stderr(&output);
    assert!(warning.contains("its issuer does not resolve"), "{warning}");
    assert!(warning.contains("offline"), "{warning}");
    assert!(!warning.contains("your own DID"), "{warning}");
    assert_eq!(server.hits(), 0, "offline");
}

#[test]
fn a_key_that_no_longer_signs_for_the_did_is_not_named_as_the_cause() {
    let server = Server::start();
    let (issuer, _) = issuer_home(&server);
    let credentials = signed_by_web_did(issuer.path(), &server);
    // The reader's key `org` claims `WEB_DID`, but the identity document it
    // holds names another key (the issuer's): it does not sign as that DID.
    let reader = reader_home();
    assert!(trust(reader.path(), &server, &["key", "new", "org"], "").status.success());
    fs::create_dir_all(reader.path().join("dids")).unwrap();
    fs::copy(issuer.path().join("dids/org.json"), reader.path().join("dids/org.json")).unwrap();

    // The did.json is not served: every lookup fails.
    let output = trust(reader.path(), &server, &["verify"], &credentials);
    assert!(!output.status.success());
    let results = lines(&output);
    assert_eq!(results.len(), CREDENTIALS);
    assert!(results.iter().all(|r| r["valid"] == false && r["error"].as_str().unwrap().contains("not found")));
    assert!(!stdout(&output).contains("your own DID"), "{}", stdout(&output));
    assert!(!stderr(&output).contains("your own DID"), "{}", stderr(&output));
}
