//! End-to-end tests for sharing: `trust publish`, `follow`, `unfollow`,
//! `following` and `pull`, over local paths and a tiny in-process HTTP
//! server. No external network.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::collections::hash_map::DefaultHasher;
use std::fmt::Write as _;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{Value as Json, json};
use tempfile::TempDir;
use trustgraph_core::Keypair;
use trustgraph_core::feed::{self, FeedIndex};

/// One `trust` user, with their own home directory.
struct User {
    home: TempDir,
    did: String,
}

impl User {
    fn new() -> Self {
        let mut user = Self { home: tempfile::tempdir().unwrap(), did: String::new() };
        user.json_lines(&["key", "new"])[0]["did"].as_str().unwrap().clone_into(&mut user.did);
        user
    }

    fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("trust").unwrap();
        // Tests that want offline say `--offline`; an ambient TRUST_OFFLINE
        // would stop every fetch before it reached the test server.
        cmd.env("TRUST_HOME", self.home.path()).env_remove("TRUST_KEY").env_remove("TRUST_OFFLINE");
        // Talk to the local test server directly, never through a proxy.
        for var in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
            cmd.env_remove(var);
        }
        cmd
    }

    fn run(&self, args: &[&str]) -> String {
        let out = self.cmd().args(args).write_stdin("").assert().success().get_output().stdout.clone();
        String::from_utf8(out).unwrap()
    }

    fn json_lines(&self, args: &[&str]) -> Vec<Json> {
        self.run(args).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn rate(&self, target: &str, value: &str) {
        let signed = self.run(&["atom", "-t", target, "-c", "sushi", "-v", value, "--sign"]);
        self.cmd().arg("add").write_stdin(signed).assert().success();
    }

    fn publish(&self, out: &Path, extra: &[&str]) -> Json {
        let mut args = vec!["publish", "--out", out.to_str().unwrap()];
        args.extend_from_slice(extra);
        self.json_lines(&args).remove(0)
    }

    fn targets(&self) -> Vec<String> {
        self.json_lines(&["query"]).iter().map(|a| a["target"].as_str().unwrap().to_owned()).collect()
    }

    fn keypair(&self) -> Keypair {
        Keypair::from_secret_multibase(self.run(&["key", "export"]).trim()).unwrap()
    }
}

#[test]
fn publish_writes_a_verifiable_feed_of_your_own_signed_atoms() {
    let alice = User::new();
    alice.rate("https://sushi.example", "0.9");
    alice.rate("https://ramen.example", "0.5");
    // Unsigned atoms and other people's atoms are not published.
    let unsigned = alice.run(&["atom", "-t", "https://unsigned.example", "-v", "1"]);
    alice.cmd().arg("add").write_stdin(unsigned).assert().success();
    let bob = User::new();
    let bobs = bob.run(&["atom", "-t", "https://bob.example", "-v", "1", "--sign"]);
    alice.cmd().arg("add").write_stdin(bobs).assert().success();

    let site = tempfile::tempdir().unwrap();
    let out = site.path().join("feed");
    let mut cmd = alice.cmd();
    cmd.args(["publish", "--out", out.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("skipped 1 unsigned"));
    let report = alice.publish(&out, &["--as", "default"]);
    assert_eq!(report["owner"], alice.did.as_str());
    assert_eq!(report["count"], 2);

    let index: Json = serde_json::from_str(&fs::read_to_string(out.join("index.json")).unwrap()).unwrap();
    let atoms = fs::read_to_string(out.join("atoms.ndjson")).unwrap();
    assert_eq!(atoms.lines().count(), 2);
    assert_eq!(index["type"], json!(["VerifiableCredential", "TrustFeedCredential"]));
    assert_eq!(index["issuer"], alice.did.as_str());
    assert!(index["validFrom"].is_string());
    assert_eq!(index["credentialSubject"]["atomsDigest"], report["digest"]);
    assert!(report["digest"].as_str().unwrap().starts_with("bafkrei"));
    let verified = feed::verify(&index, &atoms).unwrap();
    assert_eq!(verified.owner.as_str(), alice.did);
    // Every line verifies on its own, too.
    assert_eq!(alice.run(&["verify", out.join("atoms.ndjson").to_str().unwrap()]).lines().count(), 2);

    // --well-known lays the feed out for the root of a site.
    let report = alice.publish(site.path(), &["--well-known"]);
    assert!(report["index"].as_str().unwrap().ends_with("index.json"));
    assert!(site.path().join(".well-known/trust/index.json").is_file());
    assert!(site.path().join(".well-known/trust/atoms.ndjson").is_file());
    assert!(site.path().join(".nojekyll").is_file(), "GitHub Pages serves .well-known only without Jekyll");

    let nobody = tempfile::tempdir().unwrap();
    Command::cargo_bin("trust")
        .unwrap()
        .env("TRUST_HOME", nobody.path())
        .env_remove("TRUST_KEY")
        .args(["publish", "--out", out.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("trust key new"));
}

/// `publish -o DIR` keeps the user's files, as every `-o` output does
/// (#332): through a symbolic link, the file it points to is replaced and
/// the link stays; an existing file keeps its mode.
#[cfg(unix)]
#[test]
fn publish_writes_through_symlinks_and_keeps_the_mode() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let alice = User::new();
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    let (out, real) = (site.path().join("feed"), site.path().join("real"));
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(&real).unwrap();
    for name in ["atoms.ndjson", "index.json"] {
        fs::write(real.join(name), "old\n").unwrap();
        fs::set_permissions(real.join(name), fs::Permissions::from_mode(0o640)).unwrap();
        symlink(Path::new("../real").join(name), out.join(name)).unwrap();
    }

    alice.publish(&out, &[]);
    for name in ["atoms.ndjson", "index.json"] {
        assert!(fs::symlink_metadata(out.join(name)).unwrap().file_type().is_symlink(), "{name} stays a link");
        assert_eq!(
            fs::metadata(real.join(name)).unwrap().permissions().mode() & 0o7777,
            0o640,
            "{name} keeps its mode"
        );
    }
    let index: Json = serde_json::from_str(&fs::read_to_string(real.join("index.json")).unwrap()).unwrap();
    feed::verify(&index, &fs::read_to_string(real.join("atoms.ndjson")).unwrap()).unwrap();
    let mut names: Vec<_> = fs::read_dir(&real).unwrap().map(|e| e.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, ["atoms.ndjson", "index.json"], "no temporary file is left");
}

#[test]
fn follow_pull_and_unfollow_a_local_feed() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate(&bob.did, "1");
    alice.rate("https://sushi.example", "0.9");
    let dir = tempfile::tempdir().unwrap();
    alice.publish(dir.path(), &[]);

    let followed = &bob.json_lines(&["follow", dir.path().to_str().unwrap()])[0];
    assert_eq!(followed["owner"], alice.did.as_str());
    assert_eq!(
        (followed["status"].clone(), followed["atoms"].clone(), followed["added"].clone()),
        (json!("updated"), json!(2), json!(2))
    );
    let feed_name = followed["feed"].as_str().unwrap().to_owned();
    assert!(feed_name.starts_with("file://") && feed_name.ends_with("index.json"), "{feed_name}");
    assert_eq!(bob.targets(), [bob.did.as_str(), "https://sushi.example"]);

    // Bob trusts Alice, so her sushi rating shows up in his lens.
    bob.rate(&alice.did, "1");
    let lens = bob.json_lines(&["lens", "--topic", "sushi"]);
    assert!(lens.iter().any(|e| e["target"] == "https://sushi.example"), "{lens:?}");

    let listed = bob.json_lines(&["following"]);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["owner"], alice.did.as_str());
    assert!(listed[0]["digest"].as_str().unwrap().starts_with("bafkrei"));
    bob.cmd()
        .args(["follow", dir.path().to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already following"));

    // Nothing new: the digest is unchanged, so the atoms are not even re-read.
    assert_eq!(bob.json_lines(&["pull"])[0]["status"], "unchanged");
    // The same holds for a digest remembered in the legacy `Qm…` form.
    let following_path = bob.home.path().join("following.json");
    let mut following: Json = serde_json::from_str(&fs::read_to_string(&following_path).unwrap()).unwrap();
    let digest: trustgraph_core::ContentId = following["feeds"][0]["digest"].as_str().unwrap().parse().unwrap();
    following["feeds"][0]["digest"] = json!(digest.to_legacy_string());
    fs::write(&following_path, following.to_string()).unwrap();
    assert_eq!(bob.json_lines(&["pull"])[0]["status"], "unchanged");

    alice.rate("https://ramen.example", "0.4");
    alice.publish(dir.path(), &[]);
    let pulled = &bob.json_lines(&["pull"])[0];
    assert_eq!((pulled["atoms"].clone(), pulled["added"].clone()), (json!(3), json!(1)));
    assert!(bob.targets().contains(&"https://ramen.example".to_owned()));

    // Unfollow by the path as typed; pulled atoms stay.
    assert_eq!(bob.json_lines(&["unfollow", dir.path().to_str().unwrap()])[0]["following"], false);
    assert_eq!(bob.run(&["following"]), "");
    assert_eq!(bob.run(&["pull"]), "", "nothing to pull");
    assert_eq!(bob.targets().len(), 4);
    bob.cmd().args(["unfollow", &feed_name]).assert().failure().stderr(predicate::str::contains("not following"));
}

#[test]
fn follow_finds_well_known_feeds_and_supports_no_pull() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &["--well-known"]);

    let followed = &bob.json_lines(&["follow", "--no-pull", site.path().to_str().unwrap()])[0];
    assert_eq!(followed["following"], true);
    // Local paths are shown with the platform's separators.
    assert!(followed["feed"].as_str().unwrap().replace('\\', "/").ends_with(".well-known/trust/index.json"));
    assert_eq!(bob.run(&["query"]), "");
    assert_eq!(bob.json_lines(&["pull"])[0]["added"], 1);

    // A one-off pull of a feed you don't follow stores atoms but remembers nothing.
    let carol = User::new();
    assert_eq!(carol.json_lines(&["pull", site.path().to_str().unwrap()])[0]["added"], 1);
    assert_eq!(carol.run(&["following"]), "");
}

#[test]
fn following_table_names_owners_and_contacts_are_not_feeds() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let dir = tempfile::tempdir().unwrap();
    alice.publish(dir.path(), &[]);
    bob.run(&["follow", dir.path().to_str().unwrap()]);

    let table = bob.run(&["following", "--format", "table"]);
    let lines: Vec<&str> = table.lines().collect();
    assert_eq!(lines.len(), 2, "{table}");
    assert!(lines[0].starts_with("FEED") && lines[0].contains("OWNER") && lines[0].ends_with("PULLED"), "{table}");
    assert!(!lines[1].contains(&alice.did), "DIDs are shortened: {table}");

    bob.run(&["contact", "add", "alice", &alice.did]);
    let table = bob.run(&["following", "--format", "table"]);
    assert!(table.lines().nth(1).unwrap().contains("  @alice  "), "{table}");

    // Contacts name people, not feeds.
    for cmd in ["follow", "pull"] {
        bob.cmd().args([cmd, "@alice"]).assert().failure().stderr(predicate::str::contains("contacts name people"));
    }
}

#[test]
fn pulled_feed_atoms_export_as_reputons() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    alice.rate("https://ramen.example", "-0.5");
    let dir = tempfile::tempdir().unwrap();
    alice.publish(dir.path(), &[]);
    bob.rate("https://bob.example", "1");
    bob.run(&["follow", dir.path().to_str().unwrap()]);

    // Only Alice's pulled atoms, piped from `trust query` into `trust convert`.
    let pulled = bob.run(&["query", "--source", &alice.did]);
    assert_eq!(pulled.lines().count(), 2);
    let out = bob.cmd().args(["convert", "--to", "reputon"]).write_stdin(pulled).assert().success();
    let response: Json = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(response["application"], "trustgraph");
    let mut ratings: Vec<(String, f64)> = response["reputons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            assert_eq!((&r["rater"], &r["assertion"]), (&json!(alice.did), &json!("sushi")));
            (r["rated"].as_str().unwrap().to_owned(), r["rating"].as_f64().unwrap())
        })
        .collect();
    ratings.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(ratings, [("https://ramen.example".to_owned(), 0.25), ("https://sushi.example".to_owned(), 0.95)]);

    // The published feed file converts the same way, proofs dropped.
    let published = fs::read_to_string(dir.path().join("atoms.ndjson")).unwrap();
    let direct = bob.cmd().args(["convert", "--to", "reputon"]).write_stdin(published).assert().success();
    let direct: Json = serde_json::from_slice(&direct.get_output().stdout).unwrap();
    assert_eq!(direct["reputons"].as_array().unwrap().len(), 2);
}

/// Re-signs a feed's index with `key` after changing its atoms, so only
/// the atoms' own signatures can catch the change.
fn resign(dir: &Path, key: &Keypair, atoms: &str) {
    let index: Json = serde_json::from_str(&fs::read_to_string(dir.join("index.json")).unwrap()).unwrap();
    let mut index = FeedIndex::from_credential(&index).unwrap();
    index.atoms_digest = feed::digest(atoms);
    // The true count, as a forger who re-signs the index would sign: the
    // count is checked before any line (#313), so a stale one would stop
    // the feed before the check a test is aimed at.
    index.atom_count = atoms.lines().filter(|l| !l.trim().is_empty()).count();
    let signed = feed::sign_index(&index, key).unwrap();
    fs::write(dir.join("index.json"), signed.to_string()).unwrap();
    fs::write(dir.join("atoms.ndjson"), atoms).unwrap();
}

#[test]
fn rejects_tampered_feeds_and_stores_nothing() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    alice.rate("https://ramen.example", "0.5");
    let dir = tempfile::tempdir().unwrap();
    alice.publish(dir.path(), &[]);
    let path = dir.path().to_str().unwrap();
    let original = fs::read_to_string(dir.path().join("atoms.ndjson")).unwrap();

    // atoms.ndjson changed after the index was signed: the digest no longer matches.
    let tampered = original.replace("\"value\":\"0.5\"", "\"value\":\"-1\"");
    assert_ne!(tampered, original);
    fs::write(dir.path().join("atoms.ndjson"), &tampered).unwrap();
    bob.cmd().args(["follow", path]).assert().failure().stderr(predicate::str::contains("digest"));

    // A tampered atom under a correctly signed index: the atom's own proof fails.
    resign(dir.path(), &alice.keypair(), &tampered);
    bob.cmd()
        .args(["follow", path])
        .assert()
        .failure()
        .stderr(predicate::str::contains("verification failed").and(predicate::str::contains("line 2")));

    // Someone else's atom slipped into Alice's feed.
    let mallory = User::new();
    let theirs = mallory.run(&["atom", "-t", "https://evil.example", "-v", "1", "--sign"]);
    resign(dir.path(), &alice.keypair(), &format!("{original}{theirs}"));
    bob.cmd().args(["follow", path]).assert().failure().stderr(predicate::str::contains("not the feed owner"));

    // All or nothing: no atoms stored, nothing followed.
    assert_eq!(bob.run(&["query"]), "");
    assert_eq!(bob.run(&["following"]), "");
}

/// See #155: pull, like follow, verifies the whole feed before it stores
/// any of it, so one bad atom among good ones stores nothing.
#[test]
fn pull_of_a_feed_with_one_bad_atom_stores_nothing() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    alice.rate("https://ramen.example", "0.5");
    let dir = tempfile::tempdir().unwrap();
    alice.publish(dir.path(), &[]);
    let path = dir.path().to_str().unwrap();
    let original = fs::read_to_string(dir.path().join("atoms.ndjson")).unwrap();
    // Line 1 stays good; line 2's value changes under a re-signed index.
    let tampered = original.replace("\"value\":\"0.5\"", "\"value\":\"-1\"");
    assert_ne!(tampered, original);
    assert!(tampered.lines().next() == original.lines().next(), "the first atom is untouched");
    resign(dir.path(), &alice.keypair(), &tampered);

    // A one-off pull of a feed Bob does not follow.
    bob.cmd()
        .args(["pull", path])
        .assert()
        .failure()
        .stderr(predicate::str::contains("verification failed").and(predicate::str::contains("line 2")));
    assert_eq!(bob.run(&["query"]), "");

    // A followed feed that goes bad later: its pull stores nothing new.
    let carol = User::new();
    alice.publish(dir.path(), &[]);
    carol.run(&["follow", "--no-pull", path]);
    resign(dir.path(), &alice.keypair(), &tampered);
    carol.cmd().args(["pull"]).assert().failure().stderr(predicate::str::contains("verification failed"));
    carol.cmd().args(["pull", path]).assert().failure();
    assert_eq!(carol.run(&["query"]), "");
}

#[test]
fn pins_the_owner_and_refuses_rollbacks() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    alice.publish(dir.path(), &[]);
    let old = (fs::read(dir.path().join("index.json")).unwrap(), fs::read(dir.path().join("atoms.ndjson")).unwrap());
    bob.run(&["follow", path]);

    // The newer feed is pulled; the older one can't be replayed.
    thread::sleep(std::time::Duration::from_millis(1100)); // `updated` has one-second resolution
    alice.rate("https://ramen.example", "0.5");
    alice.publish(dir.path(), &[]);
    bob.run(&["pull"]);
    fs::write(dir.path().join("index.json"), &old.0).unwrap();
    fs::write(dir.path().join("atoms.ndjson"), &old.1).unwrap();
    bob.cmd().arg("pull").assert().code(1).stderr(predicate::str::contains("before the copy already pulled"));

    // Someone else publishing at the same place is not Alice.
    let mallory = User::new();
    mallory.rate("https://evil.example", "1");
    mallory.publish(dir.path(), &[]);
    let out = bob
        .cmd()
        .arg("pull")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("belonged to"))
        .get_output()
        .stdout
        .clone();
    let report: Json = serde_json::from_slice(&out).unwrap();
    assert!(report["error"].as_str().unwrap().contains(&alice.did));
    assert!(!bob.targets().contains(&"https://evil.example".to_owned()));
}

#[test]
fn follow_rejects_unknown_locations() {
    let bob = User::new();
    for (feed, message) in [
        ("ftp://example.com", "only https://"),
        ("./no/such/dir", "not a URL"),
        ("file:///no/such/trust/feed", "no such file"),
    ] {
        bob.cmd().args(["follow", feed]).assert().failure().stderr(predicate::str::contains(message));
    }
}

/// A request the test server saw.
#[derive(Debug, Clone)]
struct Seen {
    path: String,
    if_none_match: Option<String>,
    status: u16,
}

/// A minimal static HTTP server with `ETag` support, on a random local port.
struct Server {
    url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    fn serve(root: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let mut if_none_match = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("if-none-match") {
                            if_none_match = Some(value.trim().to_owned());
                        }
                    }
                }
                let (status, etag, body) = match fs::read(root.join(path.trim_start_matches('/'))) {
                    Ok(body) => {
                        let mut hasher = DefaultHasher::new();
                        body.hash(&mut hasher);
                        // `<file>.etag`, when present, is the ETag to send instead.
                        let etag = fs::read_to_string(root.join(format!("{}.etag", path.trim_start_matches('/'))))
                            .unwrap_or_else(|_| format!("\"{:x}\"", hasher.finish()));
                        // `If-None-Match: *` matches any current version (RFC 9110).
                        if if_none_match.as_deref().is_some_and(|tag| tag == etag || tag == "*") {
                            (304, Some(etag), Vec::new())
                        } else {
                            (200, Some(etag), body)
                        }
                    }
                    Err(_) => (404, None, b"not found".to_vec()),
                };
                log.lock().unwrap().push(Seen { path, if_none_match, status });
                let reason = match status {
                    200 => "OK",
                    304 => "Not Modified",
                    _ => "Not Found",
                };
                let mut head = format!("HTTP/1.1 {status} {reason}\r\nConnection: close\r\n");
                if let Some(etag) = etag {
                    write!(head, "ETag: {etag}\r\n").unwrap();
                }
                if status != 304 {
                    write!(head, "Content-Length: {}\r\n", body.len()).unwrap();
                }
                head.push_str("\r\n");
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        Self { url, seen }
    }

    fn take(&self) -> Vec<Seen> {
        std::mem::take(&mut *self.seen.lock().unwrap())
    }
}

#[test]
fn follows_feeds_over_http_with_etags() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &["--well-known"]);
    let server = Server::serve(site.path().to_path_buf());

    // A bare origin means the well-known location.
    let followed = &bob.json_lines(&["follow", &server.url])[0];
    assert_eq!(followed["feed"], format!("{}/.well-known/trust/index.json", server.url));
    assert_eq!(followed["added"], 1);
    let seen = server.take();
    assert_eq!(
        seen.iter().map(|s| (s.path.as_str(), s.status)).collect::<Vec<_>>(),
        [("/.well-known/trust/index.json", 200), ("/.well-known/trust/atoms.ndjson", 200)]
    );
    assert!(seen[0].if_none_match.is_none());
    let etag = bob.json_lines(&["following"])[0]["etag"].as_str().unwrap().to_owned();

    // Unchanged: one conditional request, answered 304.
    assert_eq!(bob.json_lines(&["pull"])[0]["status"], "unchanged");
    let seen = server.take();
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].if_none_match.as_deref(), seen[0].status), (Some(etag.as_str()), 304));

    // Republished: a new ETag, and the new atom.
    alice.rate("https://ramen.example", "0.5");
    alice.publish(site.path(), &["--well-known"]);
    let pulled = &bob.json_lines(&["pull", &server.url])[0];
    assert_eq!((pulled["status"].clone(), pulled["added"].clone()), (json!("updated"), json!(1)));
    assert_eq!(server.take().iter().map(|s| s.status).collect::<Vec<_>>(), [200, 200]);
    let state = bob.json_lines(&["following"]).remove(0);
    assert_ne!(state["etag"], etag.as_str());
    assert_eq!(bob.targets().len(), 2);

    // A new index whose atoms were tampered with in transit or on the host:
    // rejected, nothing stored, and the cached state (ETag, digest) is kept.
    alice.rate("https://udon.example", "0.7");
    alice.publish(site.path(), &["--well-known"]);
    let atoms = site.path().join(".well-known/trust/atoms.ndjson");
    fs::write(&atoms, fs::read_to_string(&atoms).unwrap().replace("\"0.9\"", "\"0.1\"")).unwrap();
    bob.cmd().arg("pull").assert().code(1).stderr(predicate::str::contains("digest"));
    assert_eq!(bob.json_lines(&["following"])[0], state);
    assert_eq!(bob.targets().len(), 2);

    // Missing feeds are an HTTP error.
    bob.cmd()
        .args(["follow", &format!("{}/nobody/", server.url)])
        .assert()
        .failure()
        .stderr(predicate::str::contains("HTTP 404"));
}

/// An unverified index takes nothing into `following.json`: a stub with the
/// last digest and `ETag: *` would otherwise pin the old copy, as every later
/// `If-None-Match: *` is answered 304 (#272).
#[test]
fn an_unverified_index_never_sets_the_etag() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &["--well-known"]);
    let server = Server::serve(site.path().to_path_buf());
    bob.json_lines(&["follow", &server.url]);
    let state = bob.json_lines(&["following"]).remove(0);
    let etag = state["etag"].as_str().unwrap().to_owned();
    server.take();

    // A forged, unsigned index with the last digest, served with `ETag: *`.
    let index_path = site.path().join(".well-known/trust/index.json");
    let index: Json = serde_json::from_str(&fs::read_to_string(&index_path).unwrap()).unwrap();
    let stub = json!({ "credentialSubject": { "atomsDigest": index["credentialSubject"]["atomsDigest"] } });
    fs::write(&index_path, stub.to_string()).unwrap();
    fs::write(site.path().join(".well-known/trust/index.json.etag"), "*").unwrap();
    assert_eq!(bob.json_lines(&["pull"])[0]["status"], "unchanged");
    assert_eq!(bob.json_lines(&["following"])[0], state, "nothing from the stub is kept, its ETag included");

    // The host is honest again, with new atoms: the next pull fetches them.
    fs::remove_file(site.path().join(".well-known/trust/index.json.etag")).unwrap();
    alice.rate("https://ramen.example", "0.5");
    alice.publish(site.path(), &["--well-known"]);
    server.take();
    let pulled = &bob.json_lines(&["pull"])[0];
    assert_eq!((pulled["status"].clone(), pulled["added"].clone()), (json!("updated"), json!(1)));
    let seen = server.take();
    assert_eq!(seen[0].if_none_match.as_deref(), Some(etag.as_str()), "the last verified ETag is sent");
    assert_eq!(bob.targets().len(), 2);

    // A `*` (or any other non entity-tag) from a verified index is not kept either.
    fs::write(site.path().join(".well-known/trust/index.json.etag"), "*").unwrap();
    alice.rate("https://udon.example", "0.7");
    alice.publish(site.path(), &["--well-known"]);
    assert_eq!(bob.json_lines(&["pull"])[0]["status"], "updated");
    assert_eq!(bob.json_lines(&["following"])[0]["etag"], Json::Null);
}

/// A `*` already in `following.json` (stored by an older `trust`) is never
/// sent as `If-None-Match`, where it would match any version and pin the
/// old copy: the next pull fetches the index and its new atoms (#272).
#[test]
fn a_stored_star_etag_is_never_sent() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &["--well-known"]);
    let server = Server::serve(site.path().to_path_buf());
    bob.json_lines(&["follow", &server.url]);
    let following_path = bob.home.path().join("following.json");
    let mut following: Json = serde_json::from_str(&fs::read_to_string(&following_path).unwrap()).unwrap();
    following["feeds"][0]["etag"] = json!("*");
    fs::write(&following_path, following.to_string()).unwrap();

    alice.rate("https://ramen.example", "0.5");
    alice.publish(site.path(), &["--well-known"]);
    server.take();
    let pulled = &bob.json_lines(&["pull"])[0];
    assert_eq!((pulled["status"].clone(), pulled["added"].clone()), (json!("updated"), json!(1)));
    let seen = server.take();
    assert_eq!((seen[0].if_none_match.as_deref(), seen[0].status), (None, 200), "no `If-None-Match: *` sent");
    assert_eq!(bob.targets().len(), 2);
    assert!(bob.json_lines(&["following"])[0]["etag"].as_str().is_some_and(|etag| etag.starts_with('"')));
}

/// Runs `trust ARGS` as `user`, resolving did:web and did:webvh DIDs from
/// `origin` (the test server) instead of their real domains.
fn json_via(user: &User, origin: &str, args: &[&str]) -> Vec<Json> {
    let out = user.cmd().env("TRUST_DID_TEST_ORIGIN", origin).args(args).assert().success().get_output().stdout.clone();
    String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// `User::rate`, resolving DIDs from `origin`.
fn rate_via(user: &User, origin: &str, target: &str, value: &str) {
    let signed = user.run(&["atom", "-t", target, "-c", "sushi", "-v", value, "--sign"]);
    user.cmd().env("TRUST_DID_TEST_ORIGIN", origin).arg("add").write_stdin(signed).assert().success();
}

#[test]
fn follows_a_did_webvh_feed_across_key_rotations() {
    let (alice, bob) = (User::new(), User::new());
    let site = tempfile::tempdir().unwrap();
    // The site serves both the feed and the did:webvh log, as on GitHub Pages.
    let server = Server::serve(site.path().to_path_buf());
    let log = site.path().join(".well-known/did.jsonl");
    let log = log.to_str().unwrap();
    let created = &alice.json_lines(&["did", "webvh", "create", "--domain", "alice.example", "-o", log])[0];
    let did = created["did"].as_str().unwrap().to_owned();
    rate_via(&alice, &server.url, "https://sushi.example", "0.9");
    let report = alice.publish(site.path(), &["--well-known"]);
    assert_eq!(report["owner"], did.as_str(), "the feed is the did:webvh's, not the key's");
    let index: Json =
        serde_json::from_str(&fs::read_to_string(site.path().join(".well-known/trust/index.json")).unwrap()).unwrap();
    assert_eq!(index["proof"]["verificationMethod"], format!("{did}#key-1"));
    server.take();

    // Bob resolves the owner's did:webvh from the same site, and verifies everything against it.
    let followed = &json_via(&bob, &server.url, &["follow", &server.url])[0];
    assert_eq!((followed["owner"].clone(), followed["added"].clone()), (json!(did), json!(1)));
    assert!(server.take().iter().any(|s| s.path == "/.well-known/did.jsonl"));

    // Alice rotates her key: her old atom stays valid, the new one is signed by the new key,
    // and Bob's cached copy of her log is refreshed when the new index doesn't verify against it.
    thread::sleep(std::time::Duration::from_millis(1100)); // log entries and `updated` have one-second resolution
    alice.run(&["did", "webvh", "rotate", "-o", log]);
    rate_via(&alice, &server.url, "https://ramen.example", "0.5");
    let report = alice.publish(site.path(), &["--well-known"]);
    assert_eq!((report["owner"].clone(), report["count"].clone()), (json!(did), json!(2)));
    server.take();
    let pulled = &json_via(&bob, &server.url, &["pull"])[0];
    assert_eq!((pulled["owner"].clone(), pulled["added"].clone()), (json!(did), json!(1)));
    let refetched = server.take().iter().filter(|s| s.path == "/.well-known/did.jsonl").count();
    assert_eq!(refetched, 1, "the cached log is still fresh, so it is fetched again once, on the failed signature");
    assert_eq!(bob.json_lines(&["following"])[0]["owner"], did.as_str(), "a rotation keeps the pinned owner");
    assert_eq!(bob.targets().len(), 2);

    // Contacts name did:webvh DIDs like any other: Bob trusts @alice, so her ratings count.
    bob.run(&["contact", "add", "alice", &did]);
    bob.rate("@alice", "1");
    let lens = bob.json_lines(&["lens", "--topic", "sushi"]);
    assert!(lens.iter().any(|e| e["target"] == "https://ramen.example"), "{lens:?}");
    assert_eq!(bob.json_lines(&["lens", "@alice", "--topic", "sushi"]).len(), 2);

    // Offline, web feeds are not fetched; a local copy verifies from the cached log.
    bob.cmd().args(["--offline", "pull"]).assert().code(1).stderr(predicate::str::contains("offline"));
    let carol = User::new();
    carol.cmd().args(["--offline", "pull", site.path().to_str().unwrap()]).assert().failure();
    assert_eq!(bob.json_lines(&["--offline", "pull", site.path().to_str().unwrap()])[0]["atoms"], 2);

    // A tampered log is refused, and nothing is stored.
    let dave = User::new();
    fs::write(log, fs::read_to_string(log).unwrap().replace("Multikey", "MultiKey")).unwrap();
    dave.cmd()
        .env("TRUST_DID_TEST_ORIGIN", &server.url)
        .args(["follow", &server.url])
        .assert()
        .failure()
        .stderr(predicate::str::contains(did.as_str()));
    assert_eq!(dave.run(&["query"]), "");
}

/// A server that misbehaves on purpose, one thread per connection:
///
/// - `/hang/…`: reads the request, then never answers;
/// - `/stall/…`: sends the headers of a 100 000-byte body and 10 bytes of it, then goes quiet;
/// - `/slow/<file>`: serves `<file>` from `root`, a few bytes at a time, 300 ms apart.
fn serve_badly(root: PathBuf) -> String {
    serve_badly_reporting(root).0
}

/// [`serve_badly`], also sending each request's path on the returned
/// channel once its headers have arrived, before the server answers (or
/// hangs): a test can wait on it instead of a fixed sleep (#307).
fn serve_badly_reporting(root: PathBuf) -> (String, std::sync::mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (arrived, arrivals) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let root = root.clone();
            let arrived = arrived.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                // No one may be listening (see `serve_badly`).
                let _ = arrived.send(path.clone());
                let quiet = std::time::Duration::from_secs(120);
                if path.starts_with("/hang/") {
                    thread::sleep(quiet);
                } else if path.starts_with("/stall/") {
                    let head = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 100000\r\n\r\n";
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(b"{\"partial\"").unwrap();
                    stream.flush().unwrap();
                    thread::sleep(quiet);
                } else if let Some(file) = path.strip_prefix("/slow/") {
                    let body = fs::read(root.join(file)).unwrap();
                    let head =
                        format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len());
                    stream.write_all(head.as_bytes()).unwrap();
                    for chunk in body.chunks(body.len().div_ceil(6)) {
                        thread::sleep(std::time::Duration::from_millis(300));
                        stream.write_all(chunk).unwrap();
                        stream.flush().unwrap();
                    }
                }
            });
        }
    });
    (url, arrivals)
}

/// Waits until the hung request to `arrivals`' server has arrived: by
/// then the `pull` that sent it has read `following.json` (#307).
fn wait_for_hang(arrivals: &std::sync::mpsc::Receiver<String>) {
    loop {
        let path = arrivals.recv_timeout(std::time::Duration::from_secs(60)).expect("the pull reaches the hung feed");
        if path.starts_with("/hang/") {
            return;
        }
    }
}

#[test]
fn stalled_feeds_time_out_and_pull_goes_on() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &[]);
    let good = Server::serve(site.path().to_path_buf());
    let bad = serve_badly(site.path().to_path_buf());

    // A host that accepts and never answers, and one that stalls mid-body:
    // each fails as timed out once the stall timeout passes, not the 300 s total.
    for path in ["hang", "stall"] {
        let started = std::time::Instant::now();
        bob.cmd()
            .env("TRUST_HTTP_TIMEOUT", "1")
            .args(["follow", &format!("{bad}/{path}/")])
            .assert()
            .code(1)
            .stderr(predicate::str::contains(format!("{bad}/{path}/index.json")))
            .stderr(predicate::str::contains("timed out (the server stalled for 1 s)"));
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "{path}: {:?}", started.elapsed());
    }

    // `pull` reports the stalled feed and goes on to the next one.
    bob.run(&["follow", "--no-pull", &format!("{bad}/hang/")]);
    bob.run(&["follow", "--no-pull", &format!("{}/index.json", good.url)]);
    let out = bob.cmd().env("TRUST_HTTP_TIMEOUT", "1").arg("pull").assert().code(1).get_output().clone();
    let reports: Vec<Json> =
        String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(reports[0]["error"].as_str().unwrap().contains("timed out (the server stalled for 1 s)"), "{reports:?}");
    assert_eq!(reports[1]["added"], 1, "{reports:?}");
    assert_eq!(bob.targets(), ["https://sushi.example"]);

    // The override must be a whole number of seconds (read when a fetch starts).
    for value in ["0", "soon", "1.5"] {
        bob.cmd()
            .env("TRUST_HTTP_TIMEOUT", value)
            .args(["pull", &format!("{}/index.json", good.url)])
            .assert()
            .code(1)
            .stderr(predicate::str::contains("TRUST_HTTP_TIMEOUT must be a whole number of seconds"));
    }
}

#[test]
fn a_slow_but_steady_feed_is_not_a_stall() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &[]);
    let bad = serve_badly(site.path().to_path_buf());

    // Each file takes about 1.8 s to arrive, longer than the 1 s stall
    // timeout, but no single wait for the next bytes is that long.
    let followed =
        &bob.cmd().env("TRUST_HTTP_TIMEOUT", "1").args(["follow", &format!("{bad}/slow/")]).assert().success();
    let report: Json = serde_json::from_slice(&followed.get_output().stdout).unwrap();
    assert_eq!(report["added"], 1, "{report:?}");
}

#[test]
fn a_bad_http_timeout_only_matters_when_fetching() {
    let (alice, bob) = (User::new(), User::new());
    let signed = alice.run(&["atom", "-t", "https://sushi.example", "-c", "sushi", "-v", "0.9", "--sign"]);
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &[]);
    let local = site.path().to_str().unwrap();

    // Nothing here makes an HTTP request, so the setting is never read.
    for args in [&["verify"][..], &["--offline", "verify"]] {
        bob.cmd().env("TRUST_HTTP_TIMEOUT", "0").args(args).write_stdin(signed.clone()).assert().success();
    }
    bob.cmd().env("TRUST_HTTP_TIMEOUT", "0").args(["--offline", "pull", local]).assert().success();
    bob.cmd().env("TRUST_HTTP_TIMEOUT", "").args(["follow", local]).assert().success();

    // A fetch reads it, and refuses it.
    let bad = serve_badly(site.path().to_path_buf());
    bob.cmd()
        .env("TRUST_HTTP_TIMEOUT", "0")
        .args(["pull", &format!("{bad}/slow/index.json")])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("TRUST_HTTP_TIMEOUT must be a whole number of seconds"));
}

#[test]
fn stalled_did_hosts_time_out() {
    let bob = User::new();
    let site = tempfile::tempdir().unwrap();
    let bad = serve_badly(site.path().to_path_buf());

    // DID resolution shares the HTTP client: a did:web host that never
    // answers, or stalls mid-document, fails once the stall timeout passes.
    for (path, step) in [("hang", "fetching"), ("stall", "reading")] {
        let started = std::time::Instant::now();
        bob.cmd()
            .env("TRUST_DID_TEST_ORIGIN", &bad)
            .env("TRUST_HTTP_TIMEOUT", "1")
            .args(["did", "resolve", &format!("did:web:example.com:{path}")])
            .assert()
            .code(1)
            .stderr(predicate::str::contains(format!("{step} https://example.com/{path}/did.json")))
            .stderr(predicate::str::contains("timed out (the server stalled for 1 s)"));
        assert!(started.elapsed() < std::time::Duration::from_secs(15), "{path}: {:?}", started.elapsed());
    }
}

/// See #176: a duplicate key in `index.json` or in an `atoms.ndjson` line is
/// an error, even where the signature checks out for the last value (which
/// plain `serde_json` keeps), and nothing is stored.
#[test]
fn follow_rejects_duplicate_keys_in_the_index_and_atoms() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.5");
    let dir = tempfile::tempdir().unwrap();
    alice.publish(dir.path(), &[]);
    let path = dir.path().to_str().unwrap();
    let index_path = dir.path().join("index.json");
    let index = fs::read_to_string(&index_path).unwrap();

    let twice = index.replacen("\"atomCount\":", "\"atomCount\":99,\"atomCount\":", 1);
    assert_ne!(twice, index);
    fs::write(&index_path, twice).unwrap();
    bob.cmd().args(["follow", path]).assert().failure().stderr(predicate::str::contains("duplicate key `atomCount`"));

    fs::write(&index_path, &index).unwrap();
    let atoms = fs::read_to_string(dir.path().join("atoms.ndjson")).unwrap();
    let twice = atoms.replacen("\"value\":\"0.5\"", "\"value\":\"-1\",\"value\":\"0.5\"", 1);
    assert_ne!(twice, atoms);
    resign(dir.path(), &alice.keypair(), &twice);
    bob.cmd()
        .args(["follow", path])
        .assert()
        .failure()
        .stderr(predicate::str::contains("line 1").and(predicate::str::contains("duplicate key `value`")));

    assert_eq!(bob.run(&["query"]), "");
    assert_eq!(bob.run(&["following"]), "");
}

/// `body` gzipped, at the best compression.
fn gzip(body: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(body).unwrap();
    encoder.finish().unwrap()
}

/// A static HTTP server on a random local port that sends every file under
/// `root` with `Content-Encoding: gzip`, whatever the request asked for.
fn serve_gzip(root: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_owned();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 && !line.trim().is_empty() {
                line.clear();
            }
            let response = match fs::read(root.join(path.trim_start_matches('/'))) {
                Ok(body) => {
                    let body = gzip(&body);
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    [head.into_bytes(), body].concat()
                }
                Err(_) => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
            };
            let _ = stream.write_all(&response);
        }
    });
    url
}

/// The index cap (`INDEX_LIMIT`, 1 MiB) bounds the decoded body, not the
/// gzip bytes on the wire (#269).
#[test]
fn a_gzip_index_is_capped_after_decoding() {
    let alice = User::new();
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &["--well-known"]);
    let url = serve_gzip(site.path().to_path_buf());

    // A gzip index under the cap is accepted.
    let bob = User::new();
    assert_eq!(bob.json_lines(&["follow", &url])[0]["added"], 1);

    // The same index with 2 MiB of JSON whitespace: a few KiB of gzip, but
    // past the cap once decoded.
    let index = site.path().join(".well-known/trust/index.json");
    let mut padded = fs::read(&index).unwrap();
    padded.extend(std::iter::repeat_n(b' ', 2 * 1024 * 1024));
    assert!(gzip(&padded).len() < 64 * 1024);
    fs::write(&index, padded).unwrap();
    let carol = User::new();
    carol.cmd().args(["follow", &url]).assert().failure().stderr(predicate::str::contains("larger than"));
    assert_eq!(carol.targets(), Vec::<String>::new());
}

/// Re-signs the feed in `dir` with its `validFrom` moved to `updated`.
fn redate(dir: &Path, key: &Keypair, updated: jiff::Timestamp) {
    let index: Json = serde_json::from_str(&fs::read_to_string(dir.join("index.json")).unwrap()).unwrap();
    let mut index = FeedIndex::from_credential(&index).unwrap();
    index.updated = updated.round(jiff::Unit::Second).unwrap();
    fs::write(dir.join("index.json"), feed::sign_index(&index, key).unwrap().to_string()).unwrap();
}

#[test]
fn refuses_a_feed_index_dated_in_the_future_and_stores_nothing() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    alice.publish(dir.path(), &[]);
    bob.run(&["follow", path]);
    let following_path = bob.home.path().join("following.json");
    let before = fs::read(&following_path).unwrap();

    // A signed index dated far ahead would become the rollback floor.
    alice.rate("https://ramen.example", "0.5");
    alice.publish(dir.path(), &[]);
    let future: jiff::Timestamp = "2099-01-01T00:00:00Z".parse().unwrap();
    redate(dir.path(), &alice.keypair(), future);
    bob.cmd()
        .arg("pull")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("2099-01-01T00:00:00Z").and(predicate::str::contains("in the future")));
    bob.cmd().args(["pull", path]).assert().failure().stderr(predicate::str::contains("in the future"));
    assert_eq!(fs::read(&following_path).unwrap(), before, "following.json is unchanged");
    assert_eq!(bob.targets(), ["https://sushi.example"]);

    // Following it fresh is refused too, and records nothing.
    let carol = User::new();
    carol.cmd().args(["follow", path]).assert().failure().stderr(predicate::str::contains("in the future"));
    assert_eq!(carol.run(&["following"]), "");

    // The next honest index is still accepted.
    alice.publish(dir.path(), &[]);
    bob.run(&["pull"]);
    let mut targets = bob.targets();
    targets.sort();
    assert_eq!(targets, ["https://ramen.example", "https://sushi.example"]);
}

#[test]
fn accepts_a_feed_index_dated_within_the_clock_skew() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let dir = tempfile::tempdir().unwrap();
    alice.publish(dir.path(), &[]);
    let ahead = jiff::Timestamp::now().checked_add(jiff::SignedDuration::from_secs(60)).unwrap();
    redate(dir.path(), &alice.keypair(), ahead);
    bob.run(&["follow", dir.path().to_str().unwrap()]);
    assert_eq!(bob.targets(), ["https://sushi.example"]);
}

/// #291: a future `updated` stored before the forward-date check existed
/// must not lock a follower out of newer honest indexes.
#[test]
fn a_future_date_already_stored_does_not_lock_out_the_next_honest_index() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    alice.publish(dir.path(), &[]);
    bob.run(&["follow", path]);

    // What an older `trust` could have stored from a forward-dated index.
    let following_path = bob.home.path().join("following.json");
    let mut following: Json = serde_json::from_str(&fs::read_to_string(&following_path).unwrap()).unwrap();
    following["feeds"][0]["updated"] = json!("2099-01-01T00:00:00Z");
    fs::write(&following_path, following.to_string()).unwrap();

    alice.rate("https://ramen.example", "0.5");
    alice.publish(dir.path(), &[]);
    bob.cmd().arg("pull").assert().success().stderr(predicate::str::contains("2099-01-01T00:00:00Z"));
    let mut targets = bob.targets();
    targets.sort();
    assert_eq!(targets, ["https://ramen.example", "https://sushi.example"]);
    let following: Json = serde_json::from_str(&fs::read_to_string(&following_path).unwrap()).unwrap();
    assert_ne!(following["feeds"][0]["updated"], "2099-01-01T00:00:00Z", "the honest date replaces it");
}

/// A `pull` waiting on a slow feed never undoes an `unfollow` or a
/// `follow` made meanwhile (#275): it writes back only the entries it
/// pulled, and only where the list still holds them as it found them.
#[test]
fn a_slow_pull_keeps_an_unfollow_and_a_follow_made_meanwhile() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &[]);
    let good = Server::serve(site.path().to_path_buf());
    let (bad, arrivals) = serve_badly_reporting(site.path().to_path_buf());
    let (hang, kept, later) = (
        format!("{bad}/hang/index.json"),
        format!("{}/index.json", good.url),
        format!("{}/later/index.json", good.url),
    );
    bob.run(&["follow", "--no-pull", &hang]);
    bob.run(&["follow", "--no-pull", &kept]);

    // The pull waits on the hung feed first; meanwhile the good one is
    // unfollowed and another feed followed.
    let pull = std::process::Command::new(assert_cmd::cargo::cargo_bin("trust"))
        .env("TRUST_HOME", bob.home.path())
        .env("TRUST_HTTP_TIMEOUT", "4")
        .env_remove("TRUST_OFFLINE")
        .env_remove("HTTP_PROXY")
        .env_remove("http_proxy")
        .arg("pull")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    wait_for_hang(&arrivals);
    bob.run(&["unfollow", &kept]);
    bob.run(&["follow", "--no-pull", &later]);
    let status = pull.wait_with_output().unwrap().status;
    assert_eq!(status.code(), Some(1), "the hung feed fails");

    let following: Vec<_> =
        bob.json_lines(&["following"]).iter().map(|f| f["feed"].as_str().unwrap().to_owned()).collect();
    assert_eq!(following, [hang, later]);
}

/// A slow `pull` writes an entry back only if it is still exactly as the
/// pull read it (#275): a feed unfollowed and followed again meanwhile
/// keeps its fresh entry, with no owner pin or pulled mark from the pull.
#[test]
fn a_slow_pull_keeps_a_refollow_made_meanwhile() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let site = tempfile::tempdir().unwrap();
    alice.publish(site.path(), &[]);
    let good = Server::serve(site.path().to_path_buf());
    let (bad, arrivals) = serve_badly_reporting(site.path().to_path_buf());
    let (hang, kept) = (format!("{bad}/hang/index.json"), format!("{}/index.json", good.url));
    bob.run(&["follow", "--no-pull", &hang]);
    bob.run(&["follow", &kept]);
    // The feed changes, so the next pull really updates `kept`.
    thread::sleep(std::time::Duration::from_millis(1100)); // `updated` has one-second resolution
    alice.rate("https://ramen.example", "0.8");
    alice.publish(site.path(), &[]);

    let pull = std::process::Command::new(assert_cmd::cargo::cargo_bin("trust"))
        .env("TRUST_HOME", bob.home.path())
        .env("TRUST_HTTP_TIMEOUT", "4")
        .env_remove("TRUST_OFFLINE")
        .env_remove("HTTP_PROXY")
        .env_remove("http_proxy")
        .arg("pull")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    wait_for_hang(&arrivals);
    bob.run(&["unfollow", &kept]);
    bob.run(&["follow", "--no-pull", &kept]);
    assert_eq!(pull.wait_with_output().unwrap().status.code(), Some(1), "the hung feed fails");

    let following = bob.json_lines(&["following"]);
    assert_eq!(following.len(), 2, "{following:?}");
    assert_eq!(following[1]["feed"], kept.as_str());
    assert!(following[1].get("owner").is_none() && following[1].get("pulled").is_none(), "{following:?}");
}

/// `follow`, `unfollow` and `pull` each take `following.json.lock` to
/// update the list (#305): while another run holds it, each waits
/// `TRUST_LOCK_TIMEOUT`, fails naming the lock, leaves the list as it
/// was, and leaves the other run's lock alone.
#[test]
fn follow_unfollow_and_pull_wait_for_the_following_lock() {
    let (alice, bob) = (User::new(), User::new());
    alice.rate("https://sushi.example", "0.9");
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    alice.publish(one.path(), &[]);
    alice.publish(two.path(), &[]);
    let (one, two) = (one.path().to_str().unwrap(), two.path().to_str().unwrap());
    bob.run(&["follow", "--no-pull", one]);
    let following = bob.home.path().join("following.json");
    let lock = bob.home.path().join("following.json.lock");
    let before = fs::read(&following).unwrap();
    fs::write(&lock, "1\n").unwrap();

    for args in [&["follow", "--no-pull", two][..], &["unfollow", one], &["pull"]] {
        bob.cmd().env("TRUST_LOCK_TIMEOUT", "1").args(args).assert().failure().stderr(
            predicate::str::contains("the store is locked").and(predicate::str::contains("following.json.lock")),
        );
        assert_eq!(fs::read(&following).unwrap(), before, "{args:?}: following.json is unchanged");
        assert!(lock.exists(), "{args:?}: another run's lock is left alone");
    }
    fs::remove_file(&lock).unwrap();
    bob.run(&["unfollow", one]);
    assert_eq!(bob.run(&["following"]), "");
}
