//! End-to-end tests for `--signed-only` on `trust query` and `trust lens`:
//! a stored credential is verified again, not trusted, so an edit to
//! `$TRUST_HOME/atoms.ndjson` cannot make a forged rating count.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use assert_cmd::Command;
use serde_json::Value as Json;
use tempfile::TempDir;

const TARGET: &str = "https://sushi.example";
const OTHER: &str = "https://ramen.example";

/// A home with two signed ratings in the store: 0.2 for `TARGET` and 0.9
/// for `OTHER`.
struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        let home = Self { dir: common::tempdir().unwrap() };
        home.run(&["key", "new"], "");
        for (target, value) in [(TARGET, "0.2"), (OTHER, "0.9")] {
            let signed = home.run(&["atom", "-t", target, "-c", "sushi", "-v", value, "--sign"], "");
            home.run(&["add"], &signed);
        }
        home
    }

    fn cmd(&self, args: &[&str], stdin: &str) -> Command {
        let mut cmd = Command::cargo_bin("trust").unwrap();
        cmd.env("TRUST_HOME", self.dir.path()).env_remove("TRUST_KEY").args(args).write_stdin(stdin.to_owned());
        cmd
    }

    fn run(&self, args: &[&str], stdin: &str) -> String {
        String::from_utf8(self.cmd(args, stdin).assert().success().get_output().stdout.clone()).unwrap()
    }

    /// Stdout as JSON lines, and stderr.
    fn json(&self, args: &[&str]) -> (Vec<Json>, String) {
        let output = self.cmd(args, "").assert().success().get_output().clone();
        let lines =
            String::from_utf8(output.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        (lines, String::from_utf8(output.stderr).unwrap())
    }

    fn store(&self) -> PathBuf {
        self.dir.path().join("atoms.ndjson")
    }

    /// Rewrites the stored record about `TARGET` with `edit`.
    fn tamper(&self, edit: impl Fn(&mut Json)) {
        let text = fs::read_to_string(self.store()).unwrap();
        let mut found = false;
        let lines: Vec<String> = text
            .lines()
            .map(|line| {
                let mut record: Json = serde_json::from_str(line).unwrap();
                if record["atom"]["target"] == TARGET {
                    edit(&mut record);
                    found = true;
                }
                serde_json::to_string(&record).unwrap()
            })
            .collect();
        assert!(found, "no stored record about {TARGET}");
        fs::write(self.store(), lines.join("\n") + "\n").unwrap();
    }

    fn targets(lines: &[Json]) -> Vec<&str> {
        lines.iter().map(|l| l["target"].as_str().unwrap()).collect()
    }
}

#[test]
fn untampered_signed_atoms_pass() {
    let home = Home::new();
    let (atoms, stderr) = home.json(&["query", "--signed-only"]);
    assert_eq!(Home::targets(&atoms), [TARGET, OTHER]);
    assert!(!stderr.contains("warning"), "{stderr}");
    let (entries, stderr) = home.json(&["lens", "--signed-only"]);
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert!(!stderr.contains("warning"), "{stderr}");
}

#[test]
fn an_edited_stored_atom_is_excluded() {
    let home = Home::new();
    // The atom no longer matches the (intact) credential it claims to be from.
    home.tamper(|record| record["atom"]["value"] = 1.0.into());

    let (atoms, stderr) = home.json(&["query", "--signed-only"]);
    assert_eq!(Home::targets(&atoms), [OTHER]);
    assert!(
        stderr.contains("warning: skipped stored atom") && stderr.contains("does not match its credential"),
        "{stderr}"
    );

    let (entries, stderr) = home.json(&["lens", "--signed-only"]);
    assert_eq!(Home::targets(&entries), [OTHER]);
    assert!(stderr.contains("does not match its credential"), "{stderr}");
}

#[test]
fn an_edited_stored_credential_is_excluded() {
    let home = Home::new();
    // Both copies edited alike: only the signature can tell.
    home.tamper(|record| {
        record["atom"]["value"] = 1.0.into();
        record["credential"]["credentialSubject"]["value"] = "1".into();
    });

    let (atoms, stderr) = home.json(&["query", "--signed-only", "--full"]);
    assert_eq!(atoms.len(), 1, "{atoms:?}");
    assert_eq!(atoms[0]["atom"]["target"], OTHER);
    assert!(stderr.contains("its credential does not verify"), "{stderr}");

    let (entries, stderr) = home.json(&["lens", "--signed-only"]);
    assert_eq!(Home::targets(&entries), [OTHER]);
    assert!(stderr.contains("its credential does not verify"), "{stderr}");

    let table = home.run(&["query", "--signed-only", "--format", "table"], "");
    assert!(table.contains("ramen") && !table.contains("sushi.example"), "{table}");
}

#[test]
fn a_plain_atom_in_the_credential_slot_is_excluded() {
    let home = Home::new();
    // The "credential" is just the atom: nothing is signed.
    home.tamper(|record| record["credential"] = record["atom"].clone());
    let (atoms, stderr) = home.json(&["query", "--signed-only"]);
    assert_eq!(Home::targets(&atoms), [OTHER]);
    assert!(stderr.contains("warning: skipped stored atom"), "{stderr}");
    assert!(stderr.contains("its credential is not signed"), "{stderr}");
    let (entries, _) = home.json(&["lens", "--signed-only"]);
    assert_eq!(Home::targets(&entries), [OTHER]);
}

#[test]
fn a_stored_id_that_does_not_match_the_credential_is_excluded() {
    let home = Home::new();
    // Atom and credential intact; only the stored ID is another atom's.
    let other = home.run(&["id"], r#"{"source":"did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK","target":"https://x.example","value":"0.5"}"#);
    let other = other.trim().to_owned();
    assert!(other.starts_with("bafkrei"), "{other}");
    home.tamper(|record| record["id"] = other.clone().into());
    let (atoms, stderr) = home.json(&["query", "--signed-only"]);
    assert_eq!(Home::targets(&atoms), [OTHER]);
    assert!(stderr.contains(&format!("skipped stored atom {other}: it does not match its credential")), "{stderr}");
    let (entries, _) = home.json(&["lens", "--signed-only"]);
    assert_eq!(Home::targets(&entries), [OTHER]);
}

#[test]
fn without_signed_only_the_store_is_read_as_is() {
    let home = Home::new();
    home.tamper(|record| record["atom"]["value"] = 1.0.into());
    let (atoms, stderr) = home.json(&["query"]);
    assert_eq!(Home::targets(&atoms), [TARGET, OTHER]);
    assert!(!stderr.contains("warning"), "{stderr}");
}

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

const WEB_DID: &str = "did:web:example.com:org";
const WEB_RATINGS: usize = 6;

/// A home whose store holds `WEB_RATINGS` atoms signed as `WEB_DID`, its
/// did.json served by `server` (and cached by `trust add`).
fn web_home(server: &Server) -> Home {
    let home = Home { dir: common::tempdir().unwrap() };
    let cmd = |args: &[&str], stdin: &str| {
        let mut cmd = home.cmd(args, stdin);
        cmd.env("TRUST_DID_TEST_ORIGIN", &server.origin).env_remove("TRUST_OFFLINE");
        String::from_utf8(cmd.assert().success().get_output().stdout.clone()).unwrap()
    };
    cmd(&["key", "new", "org"], "");
    let doc = home.dir.path().join("did.json");
    cmd(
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
    );
    server.files.lock().unwrap().insert("/org/did.json".into(), fs::read_to_string(&doc).unwrap());
    for n in 0..WEB_RATINGS {
        let target = format!("https://{n}.example");
        let signed = cmd(&["atom", "--key", "org", "-t", &target, "-c", "sushi", "-v", "0.5", "--sign"], "");
        cmd(&["add"], &signed);
    }
    home
}

/// `trust [--offline] ARGS` against `server`: stdout as JSON lines, and stderr.
fn web_json(home: &Home, server: &Server, offline: bool, args: &[&str]) -> (Vec<Json>, String) {
    let mut cmd = Command::cargo_bin("trust").unwrap();
    cmd.env("TRUST_HOME", home.dir.path())
        .env("TRUST_DID_TEST_ORIGIN", &server.origin)
        .env_remove("TRUST_KEY")
        .env_remove("TRUST_OFFLINE");
    if offline {
        cmd.arg("--offline");
    }
    let output = cmd.args(args).write_stdin("").assert().success().get_output().clone();
    let lines = String::from_utf8(output.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (lines, String::from_utf8(output.stderr).unwrap())
}

#[test]
fn a_served_did_web_issuer_is_kept_online_and_offline() {
    let server = Server::start();
    let home = web_home(&server);
    for offline in [false, true] {
        let (atoms, stderr) = web_json(&home, &server, offline, &["query", "--signed-only"]);
        assert_eq!(atoms.len(), WEB_RATINGS, "offline={offline}: {stderr}");
        assert!(atoms.iter().all(|a| a["source"] == WEB_DID));
        assert!(!stderr.contains("warning"), "{stderr}");
        let (entries, stderr) = web_json(&home, &server, offline, &["lens", WEB_DID, "--signed-only"]);
        assert_eq!(entries.len(), WEB_RATINGS, "offline={offline}: {stderr}");
    }
    // An edit is still caught for a did:web issuer.
    home.tamper_web();
    let (atoms, stderr) = web_json(&home, &server, true, &["query", "--signed-only"]);
    assert_eq!(atoms.len(), WEB_RATINGS - 1, "{stderr}");
    assert!(stderr.contains("does not match its credential"), "{stderr}");
}

#[test]
fn an_unresolvable_issuer_is_looked_up_once_per_run() {
    let server = Server::start();
    let home = web_home(&server);
    // The issuer's did.json is gone, and so is the cached copy.
    server.files.lock().unwrap().clear();
    fs::remove_dir_all(home.dir.path().join("cache")).unwrap();
    for args in [&["query", "--signed-only"][..], &["lens", WEB_DID, "--signed-only"]] {
        let before = server.hits();
        let (lines, stderr) = web_json(&home, &server, false, args);
        assert!(lines.is_empty(), "{args:?}: {lines:?}");
        assert_eq!(stderr.matches("its issuer does not resolve").count(), WEB_RATINGS, "{stderr}");
        assert!(server.hits() - before <= 1, "{args:?}: {} requests for {WEB_RATINGS} records", server.hits() - before);
    }
    // Offline with nothing cached: no requests at all, and still skipped.
    let before = server.hits();
    let (lines, stderr) = web_json(&home, &server, true, &["query", "--signed-only"]);
    assert!(lines.is_empty() && stderr.contains("offline"), "{stderr}");
    assert_eq!(server.hits(), before);
}

#[test]
fn without_signed_only_a_did_web_replaces_is_checked_from_the_cache_only() {
    let server = Server::start();
    let home = web_home(&server);
    // One more rating as WEB_DID, replacing the first stored one.
    let first: Json = serde_json::from_str(fs::read_to_string(home.store()).unwrap().lines().next().unwrap()).unwrap();
    let replaced = home.run(&["id", "--credential"], &first["credential"].to_string());
    let fixed = home.run(
        &[
            "atom",
            "--key",
            "org",
            "-t",
            "https://fixed.example",
            "-c",
            "sushi",
            "-v",
            "0.5",
            "--replaces",
            replaced.trim(),
            "--sign",
        ],
        "",
    );
    home.cmd(&["add"], &fixed)
        .env("TRUST_DID_TEST_ORIGIN", &server.origin)
        .env_remove("TRUST_OFFLINE")
        .assert()
        .success();

    // Cached by `trust add`: the replaces counts, with no request.
    let before = server.hits();
    let (entries, stderr) = web_json(&home, &server, false, &["lens", WEB_DID]);
    assert_eq!(entries.len(), WEB_RATINGS, "{stderr}");
    assert!(!stderr.contains("warning"), "{stderr}");
    assert_eq!(server.hits(), before, "a plain lens fetched the issuer");

    // Not cached: the replaces is ignored with the cause, still with no request.
    fs::remove_dir_all(home.dir.path().join("cache")).unwrap();
    let (entries, stderr) = web_json(&home, &server, false, &["lens", WEB_DID]);
    assert_eq!(entries.len(), WEB_RATINGS + 1, "{stderr}");
    assert!(stderr.contains("warning: ignored the replaces of stored atom"), "{stderr}");
    assert!(stderr.contains("not in the cache"), "{stderr}");
    assert_eq!(server.hits(), before, "a plain lens fetched the issuer");
}

impl Home {
    /// Edits the value of the first stored atom (its credential intact).
    fn tamper_web(&self) {
        let text = fs::read_to_string(self.store()).unwrap();
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let mut record: Json = serde_json::from_str(&lines[0]).unwrap();
        record["atom"]["value"] = 1.0.into();
        lines[0] = serde_json::to_string(&record).unwrap();
        fs::write(self.store(), lines.join("\n") + "\n").unwrap();
    }
}
