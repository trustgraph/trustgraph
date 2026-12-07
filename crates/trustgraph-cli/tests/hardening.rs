//! End-to-end tests for input and secret hardening: no password from a
//! feed URL reaches a message, plain http feeds warn, names cannot pass for
//! flags, and the keys directory is private.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

struct Env {
    home: TempDir,
}

impl Env {
    fn new() -> Self {
        Self { home: tempfile::tempdir().unwrap() }
    }

    fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("trust").unwrap();
        cmd.env("TRUST_HOME", self.home.path()).env_remove("TRUST_KEY");
        // Talk to loopback directly, never through a proxy.
        for var in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
            cmd.env_remove(var);
        }
        cmd
    }

    fn stderr(&self, args: &[&str]) -> String {
        let out = self.cmd().args(args).write_stdin("").assert().failure().get_output().stderr.clone();
        String::from_utf8(out).unwrap()
    }
}

#[test]
fn feed_urls_with_a_password_are_refused_without_printing_it() {
    let env = Env::new();
    for url in [
        "https://user:pw@127.0.0.1:9/",
        "http://user:pw@127.0.0.1:9/feed",
        "https://pw@127.0.0.1:9/",
        "file://user:pw@host/feed",
        "ftp://user:pw@127.0.0.1:9/",
    ] {
        for args in [&["follow", url][..], &["follow", "--no-pull", url], &["pull", url]] {
            let err = env.stderr(args);
            assert!(!err.contains("pw"), "{args:?}: {err}");
            assert!(err.contains("***@"), "{args:?}: {err}");
        }
    }
    // Nothing was followed, so no password was stored either.
    assert!(!env.home.path().join("following.json").exists());
}

#[test]
fn unfollow_does_not_print_a_password() {
    let env = Env::new();
    let err = env.stderr(&["unfollow", "https://user:pw@127.0.0.1:9/"]);
    assert!(err.contains("not following https://***@127.0.0.1:9/"), "{err}");
    assert!(!err.contains("pw"), "{err}");
}

#[test]
fn pull_does_not_print_the_password_of_an_old_followed_feed() {
    let env = Env::new();
    // An entry with a password, as an older `trust` could have saved it.
    let following = r#"{"feeds":[{"feed":"https://user:pw@127.0.0.1:9/.well-known/trust/index.json"}]}"#;
    std::fs::write(env.home.path().join("following.json"), following).unwrap();
    let out = env.cmd().arg("pull").write_stdin("").assert().code(1).get_output().stderr.clone();
    let err = String::from_utf8(out).unwrap();
    assert!(err.contains("error: https://***@127.0.0.1:9/"), "{err}");
    assert!(!err.contains("pw"), "{err}");
}

#[test]
fn plain_http_feeds_warn_on_stderr() {
    let env = Env::new();
    // Nothing listens on the discard port: the fetch fails, after the warning.
    let err = env.stderr(&["follow", "http://127.0.0.1:9/feed"]);
    assert!(err.contains("warning: http://127.0.0.1:9/feed/index.json is plain http"), "{err}");
    let err = env.stderr(&["pull", "http://127.0.0.1:9/feed"]);
    assert!(err.contains("is plain http"), "{err}");

    let err = env.stderr(&["follow", "https://127.0.0.1:9/feed"]);
    assert!(!err.contains("plain http"), "{err}");
}

/// Serves `/a/index.json` as a redirect to `/b/index.json`, and 404 for
/// everything else, until the test process ends. Returns its origin.
fn serve_a_redirect() -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let target = format!("{origin}/b/index.json");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request_line = String::new();
            let mut reader = BufReader::new(&stream);
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            // Skip the headers.
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let response = if request_line.starts_with("GET /a/index.json ") {
                format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            } else {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
            };
            let _ = stream.write_all(response.as_bytes());
        }
    });
    origin
}

#[test]
fn a_redirect_to_plain_http_warns_with_where_it_landed() {
    let env = Env::new();
    let origin = serve_a_redirect();
    let err = env.stderr(&["follow", &format!("{origin}/a/")]);
    let landed = format!("redirected to plain http ({origin}/b/index.json)");
    assert!(err.contains(&landed), "{err}");
    assert!(err.contains("HTTP 404"), "{err}");
}

#[test]
fn key_and_contact_names_cannot_start_with_a_dash() {
    let env = Env::new();
    let refused = || predicate::str::contains("error:").and(predicate::str::contains("may not start with `-`"));
    env.cmd().args(["key", "new", "--", "-x"]).assert().code(2).stderr(refused());
    env.cmd().args(["key", "import", "--", "-x"]).write_stdin("").assert().code(2).stderr(refused());
    env.cmd().args(["sign", "--key=-x"]).write_stdin("").assert().code(2).stderr(refused());
    env.cmd().args(["sign"]).env("TRUST_KEY", "-x").write_stdin("").assert().code(2).stderr(refused());
    env.cmd().args(["contact", "add", "--", "-bob", "did:key:z6MkBob"]).assert().code(2).stderr(refused());
    env.cmd().args(["contact", "rm", "--", "-bob"]).assert().code(2).stderr(refused());
    assert!(!env.home.path().join("keys").join("-x.json").exists());
    assert!(!env.home.path().join("contacts.json").exists());

    // A dash anywhere else is still fine.
    env.cmd().args(["key", "new", "work-2"]).assert().success();
}

#[cfg(unix)]
#[test]
fn the_keys_directory_is_private() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let env = Env::new();
    let keys = env.home.path().join("keys");
    let mode = || fs::metadata(&keys).unwrap().permissions().mode() & 0o777;
    env.cmd().args(["key", "new"]).assert().success();
    assert_eq!(mode(), 0o700);

    // A directory left world-readable by an older `trust` is tightened.
    fs::set_permissions(&keys, fs::Permissions::from_mode(0o755)).unwrap();
    env.cmd().args(["key", "new", "second"]).assert().success();
    assert_eq!(mode(), 0o700);
}

// An older `trust` let a key or contact be named `-x`. It stays refused, but
// every command that reads an existing name says how to rename or remove it.
#[test]
fn a_legacy_dash_name_is_told_how_to_rename_it() {
    let env = Env::new();
    env.cmd().args(["key", "new", "legacy"]).assert().success();
    let keys = env.home.path().join("keys");
    std::fs::rename(keys.join("legacy.json"), keys.join("-x.json")).unwrap();

    let rename = || {
        predicate::str::contains("may not start with `-`")
            .and(predicate::str::contains("rename `keys/-x.json`"))
            .and(predicate::str::contains("trust info"))
    };
    for args in [
        &["key", "show", "--", "-x"][..],
        &["key", "export", "--", "-x"],
        &["did", "show", "--", "-x"],
        &["sign", "--key=-x"],
        &["publish", "--key=-x", "--out", "feed"],
        &["did", "webvh", "rotate", "--key=-x"],
    ] {
        env.cmd().args(args).write_stdin("").assert().code(2).stderr(rename());
    }
    env.cmd().args(["sign"]).env("TRUST_KEY", "-x").write_stdin("").assert().code(2).stderr(rename());
    env.cmd()
        .args(["contact", "rm", "--", "-bob"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("may not start with `-`").and(predicate::str::contains("contacts.json")));

    // A new name gets only the rule: there is nothing to rename.
    env.cmd()
        .args(["key", "new", "--", "-y"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("may not start with `-`").and(predicate::str::contains("rename").not()));
}

// An older `trust` also accepted names made only of dashes (`trust key new -`).
// They get the same rename hint, wherever the name reaches the parser.
#[test]
fn a_legacy_name_of_only_dashes_is_told_how_to_rename_it() {
    let env = Env::new();
    env.cmd().args(["key", "new", "legacy"]).assert().success();
    let keys = env.home.path().join("keys");
    std::fs::copy(keys.join("legacy.json"), keys.join("-.json")).unwrap();
    std::fs::copy(keys.join("legacy.json"), keys.join("--.json")).unwrap();

    let rename = |name: &str| {
        predicate::str::contains("may not start with `-`")
            .and(predicate::str::contains(format!("rename `keys/{name}.json`")))
            .and(predicate::str::contains("trust info"))
    };
    for (args, name) in [
        (&["key", "show", "-"][..], "-"),
        (&["key", "export", "-"], "-"),
        (&["key", "show", "--", "--"], "--"),
        (&["did", "show", "--", "--"], "--"),
        (&["sign", "--key=-"], "-"),
        (&["sign", "--key=--"], "--"),
    ] {
        env.cmd().args(args).write_stdin("").assert().code(2).stderr(rename(name));
    }
    env.cmd().args(["sign"]).env("TRUST_KEY", "--").write_stdin("").assert().code(2).stderr(rename("--"));
    env.cmd()
        .args(["contact", "rm", "-"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("may not start with `-`").and(predicate::str::contains("contacts.json")));
}
