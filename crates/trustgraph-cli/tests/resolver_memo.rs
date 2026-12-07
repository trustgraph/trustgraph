//! End-to-end tests for the resolver's per-run memo: each `did:web` issuer
//! is looked up once per run, whether the lookup fails or succeeds, and
//! whether or not its document can be cached; and a lookup of your own,
//! unpublished DID says so.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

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
    let home = tempfile::tempdir().unwrap();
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
    tempfile::tempdir().unwrap()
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
