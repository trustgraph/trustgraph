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

/// Writes `following.json` with one entry per feed, as an older `trust`
/// could have saved them.
fn write_following(env: &Env, feeds: &[&str]) {
    let feeds: Vec<_> = feeds.iter().map(|feed| serde_json::json!({ "feed": feed })).collect();
    let following = serde_json::json!({ "feeds": feeds }).to_string();
    std::fs::write(env.home.path().join("following.json"), following).unwrap();
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

#[test]
fn pull_and_following_print_no_password_of_an_old_followed_feed_on_stdout() {
    let env = Env::new();
    // The second password has a raw `/` in it (see #162).
    let stored = ["https://user:s3cret@127.0.0.1:9/a/index.json", "https://user:hun/ter2@127.0.0.1:9/b/index.json"];
    let shown = ["https://***@127.0.0.1:9/a/index.json", "https://***@127.0.0.1:9/b/index.json"];
    write_following(&env, &stored);

    // See #157: each failed feed's JSON names it without its password.
    let pulled = env.cmd().arg("pull").write_stdin("").assert().code(1).get_output().clone();
    let (out, err) = (stdout(&pulled), String::from_utf8(pulled.stderr).unwrap());
    let reports: Vec<serde_json::Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(reports.iter().map(|r| r["feed"].as_str().unwrap()).collect::<Vec<_>>(), shown, "{out}");
    for text in [&out, &err] {
        assert!(!text.contains("s3cret") && !text.contains("hun") && !text.contains("ter2"), "{text}");
    }

    let listed = stdout(env.cmd().arg("following").assert().success().get_output());
    let feeds: Vec<serde_json::Value> = listed.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(feeds.iter().map(|f| f["feed"].as_str().unwrap()).collect::<Vec<_>>(), shown, "{listed}");
    let table = stdout(env.cmd().args(["following", "--format", "table"]).assert().success().get_output());
    assert!(table.contains(shown[0]) && table.contains(shown[1]), "{table}");
    for text in [&listed, &table] {
        assert!(!text.contains("s3cret") && !text.contains("hun") && !text.contains("ter2"), "{text}");
    }
}

#[test]
fn unfollow_finds_an_old_followed_feed_without_its_password() {
    let env = Env::new();
    let unfollow = |feed: &str| {
        let out = stdout(env.cmd().args(["unfollow", feed]).assert().success().get_output());
        assert!(!out.contains("s3cret"), "{out}");
        serde_json::from_str::<serde_json::Value>(&out).unwrap()
    };
    let remaining = || {
        let listed = stdout(env.cmd().arg("following").assert().success().get_output());
        listed
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["feed"].clone())
            .collect::<Vec<_>>()
    };
    let (secret, other) = ("https://user:s3cret@127.0.0.1:9/a/index.json", "https://127.0.0.1:9/b/index.json");

    // See #163: by the URL without its password, as typed or resolved...
    write_following(&env, &[secret, other]);
    assert_eq!(unfollow("https://127.0.0.1:9/a")["feed"], "https://127.0.0.1:9/a/index.json");
    assert_eq!(remaining(), [other]);
    // ...or as `trust following` shows it.
    write_following(&env, &[secret, other]);
    assert_eq!(unfollow("https://***@127.0.0.1:9/a/index.json")["following"], false);
    assert_eq!(remaining(), [other]);

    // Two feeds that differ only in their password: refused, nothing removed.
    let both = [secret, "https://bob:hunter2@127.0.0.1:9/a/index.json"];
    write_following(&env, &both);
    let err = env.stderr(&["unfollow", "https://127.0.0.1:9/a"]);
    assert!(err.contains("matches 2 followed feeds"), "{err}");
    assert!(!err.contains("s3cret") && !err.contains("hunter2"), "{err}");
    assert_eq!(remaining().len(), 2);
    // Given in full, just that one goes.
    unfollow(secret);
    assert_eq!(remaining(), ["https://***@127.0.0.1:9/a/index.json"]);
    // A plain feed and the same one with a password: the plain one goes first.
    write_following(&env, &[secret, "https://127.0.0.1:9/a/index.json"]);
    unfollow("https://127.0.0.1:9/a");
    assert_eq!(remaining(), ["https://***@127.0.0.1:9/a/index.json"]);
}

#[test]
fn unfollow_by_a_path_that_only_looks_like_it_has_a_password() {
    // A local feed's path is matched as given, not with a `…:…@` stripped
    // as if it were a user name and password (every Windows path has a `:`).
    // Windows allows no `:` in a file name: there, the drive's `:` comes
    // before the `@` (`C:\…\x@z`).
    let env = Env::new();
    let dir = tempfile::tempdir().unwrap();
    let feed = dir.path().join(if cfg!(windows) { "x@z" } else { "x:y@z" });
    std::fs::create_dir(&feed).unwrap();
    let feed = feed.to_str().unwrap();
    env.cmd().args(["follow", "--no-pull", feed]).assert().success();
    let out = stdout(env.cmd().args(["unfollow", feed]).assert().success().get_output());
    assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap()["following"], false, "{out}");
    let listed = stdout(env.cmd().arg("following").assert().success().get_output());
    assert!(listed.is_empty(), "{listed}");
}

#[test]
fn unfollow_by_a_missing_path_shaped_like_a_password_removes_nothing() {
    // A path is never stripped of a `…:…@` as if it were a user name and
    // password: the missing `…/me:x@example.com` (or, on Windows,
    // `C:\…\me@example.com`) is not example.com.
    let env = Env::new();
    let feeds = ["https://example.com/.well-known/trust/index.json", "file:///old/feeds/me:x@example.com/index.json"];
    for missing in ["/old/feeds/me:x@example.com", r"C:\old\feeds\me@example.com"] {
        write_following(&env, &feeds);
        let err = env.stderr(&["unfollow", missing]);
        assert!(err.contains("not following"), "{missing}: {err}");
        let listed = stdout(env.cmd().arg("following").assert().success().get_output());
        let listed: Vec<_> = listed.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()).collect();
        assert_eq!(listed.iter().map(|f| f["feed"].as_str().unwrap()).collect::<Vec<_>>(), feeds, "{missing}");
    }
}

#[test]
fn a_password_with_a_raw_at_then_a_raw_slash_is_hidden_in_errors() {
    let env = Env::new();
    for args in [
        &["follow", "--no-pull", "https://user:p@ss/word@127.0.0.1:9/feed"][..],
        &["pull", "https://user:p@ss/word@127.0.0.1:9/feed"],
        &["unfollow", "https://user:p@ss/word@127.0.0.1:9/feed"],
    ] {
        let err = env.stderr(args);
        assert!(!err.contains("ss/word") && !err.contains("user:"), "{args:?}: {err}");
        assert!(err.contains("***@127.0.0.1:9/feed"), "{args:?}: {err}");
    }
}

#[test]
fn every_message_hides_a_password_with_a_raw_at_then_a_raw_slash() {
    // See #188: once input has a user name or password, each error and
    // stderr line hides all of it up to its last `@`.
    let env = Env::new();
    let hidden = |text: &str| !text.contains("b/c") && !text.contains("u:a") && !text.contains("a@b");
    // Refused as a URL with a password, and as no URL at all.
    for (args, shown) in [
        (&["follow", "--no-pull", "https://u:a@b/c@127.0.0.1:9/feed"][..], "https://***@127.0.0.1:9/feed"),
        (&["pull", "http://u:a@b/c@127.0.0.1:9/feed"], "http://***@127.0.0.1:9/feed"),
        (&["follow", "--no-pull", "u:a@b/c@127.0.0.1"], "***@127.0.0.1"),
        (&["unfollow", "https://u:a@b/c@127.0.0.1:9/feed"], "not following https://***@127.0.0.1:9/feed"),
    ] {
        let err = env.stderr(args);
        assert!(hidden(&err) && err.contains(shown), "{args:?}: {err}");
    }

    // Two stored feeds that differ only in a password.
    write_following(&env, &["https://x:1@b/c@127.0.0.1:9/a/index.json", "https://y:2@b/c@127.0.0.1:9/a/index.json"]);
    let err = env.stderr(&["unfollow", "https://u:a@b/c@127.0.0.1:9/a/index.json"]);
    assert!(hidden(&err) && err.contains("https://***@127.0.0.1:9/a/index.json matches 2"), "{err}");

    // A stored feed that fails to pull: its stderr line and its JSON.
    write_following(&env, &["https://u:a@b/c@127.0.0.1:9/a/index.json"]);
    let pulled = env.cmd().arg("pull").write_stdin("").assert().code(1).get_output().clone();
    let (out, err) = (stdout(&pulled), String::from_utf8(pulled.stderr).unwrap());
    assert!(hidden(&err) && err.contains("error: https://***@127.0.0.1:9/a/index.json: "), "{err}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(hidden(report["error"].as_str().unwrap()), "{out}");
}

#[test]
fn a_feed_with_an_empty_port_is_followed_without_it() {
    // See #189: `host:` has the default port, so `/@alice` is a path.
    let env = Env::new();
    let out =
        stdout(env.cmd().args(["follow", "--no-pull", "https://example.com:/@alice"]).assert().success().get_output());
    let followed: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(followed["feed"], "https://example.com/@alice/index.json", "{out}");
    let listed = stdout(env.cmd().arg("following").assert().success().get_output());
    assert_eq!(serde_json::from_str::<serde_json::Value>(&listed).unwrap()["feed"], followed["feed"], "{listed}");
    let out = stdout(env.cmd().args(["unfollow", "https://example.com:/@alice"]).assert().success().get_output());
    assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap()["following"], false, "{out}");
}

#[test]
fn an_old_followed_feed_shows_no_password_byte_on_stdout() {
    // See #190: an older `trust` stored these. The first could be user
    // `user:hun/ter2` and host 127.0.0.1:9, or password `hun/ter2@127.0.0.1:9/`
    // and host `alice`, so all of it up to the last `@` is hidden; the
    // second has one reading, and its host shows.
    let env = Env::new();
    let stored =
        ["https://user:hun/ter2@127.0.0.1:9/@alice/index.json", "https://user:p@ss/word@127.0.0.1:9/feed/index.json"];
    let shown = ["https://***@alice/index.json", "https://***@127.0.0.1:9/feed/index.json"];
    let hidden = |text: &str| !["hun", "ter2", "p@ss", "ss/word", "user:"].iter().any(|secret| text.contains(secret));
    let feeds = |out: &str| {
        out.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["feed"].clone()).collect::<Vec<_>>()
    };
    write_following(&env, &stored);

    let listed = stdout(env.cmd().arg("following").assert().success().get_output());
    assert!(hidden(&listed) && feeds(&listed) == shown, "{listed}");
    let table = stdout(env.cmd().args(["following", "--format", "table"]).assert().success().get_output());
    assert!(hidden(&table) && table.contains(shown[0]) && table.contains(shown[1]), "{table}");
    let pulled = env.cmd().arg("pull").write_stdin("").assert().code(1).get_output().clone();
    let (out, err) = (stdout(&pulled), String::from_utf8(pulled.stderr).unwrap());
    assert!(hidden(&out) && hidden(&err) && feeds(&out) == shown, "{out}{err}");

    // `trust unfollow` takes each as `trust following` shows it, or in full,
    // and shows it the same way.
    for (feed, typed) in stored.iter().zip(shown).chain(stored.iter().zip(stored)) {
        write_following(&env, &stored);
        let out = stdout(env.cmd().args(["unfollow", typed]).assert().success().get_output());
        assert!(hidden(&out) && shown.contains(&feeds(&out)[0].as_str().unwrap()), "{typed}: {out}");
        let left = stdout(env.cmd().arg("following").assert().success().get_output());
        assert_eq!(feeds(&left).len(), 1, "{typed}: {left}");
        assert!(!left.contains(&feeds(&out)[0].to_string()), "{feed}: {left}");
    }
}

#[test]
fn unfollow_takes_a_path_with_a_scheme_like_part_as_typed() {
    // See #191: `./w://d/me:x@example.com` is a path, not a URL, so it is
    // not example.com; nor is a feed stored as a path (see 7734937).
    let env = Env::new();
    for (stored, typed) in [
        ("https://example.com/.well-known/trust/index.json", "./w://d/me:x@example.com"),
        ("./w://d/me:x@example.com", "example.com"),
        ("/old/feeds/me:x@example.com", "example.com"),
    ] {
        write_following(&env, &[stored]);
        let err = env.stderr(&["unfollow", typed]);
        assert!(err.contains("not following"), "{stored} by {typed}: {err}");
        let listed = std::fs::read_to_string(env.home.path().join("following.json")).unwrap();
        assert!(listed.contains(&serde_json::json!(stored).to_string()), "{stored} by {typed}: {listed}");
    }
}

#[test]
fn unfollow_without_a_password_never_takes_a_feed_by_how_it_is_shown() {
    // `trust following` shows `https://u:pw@evil.example/@alice/index.json`
    // as `https://***@alice/index.json`, but that is no feed on host `alice`:
    // only input typed with a user name or password (`***` too) is matched
    // as shown.
    let env = Env::new();
    let stored = "https://u:pw@evil.example/@alice/index.json";
    for typed in ["https://alice/index.json", "https://alice"] {
        write_following(&env, &[stored]);
        let err = env.stderr(&["unfollow", typed]);
        assert!(err.contains("not following") && !err.contains("pw"), "{typed}: {err}");
        let listed = std::fs::read_to_string(env.home.path().join("following.json")).unwrap();
        assert!(listed.contains(&serde_json::json!(stored).to_string()), "{typed}: {listed}");
    }
    // As shown, it still goes.
    let out = stdout(env.cmd().args(["unfollow", "https://***@alice/index.json"]).assert().success().get_output());
    assert!(!out.contains("pw") && !out.contains("evil"), "{out}");
    let listed = stdout(env.cmd().arg("following").assert().success().get_output());
    assert!(listed.is_empty(), "{listed}");
}

#[test]
fn an_empty_port_or_a_drive_then_a_slash_ended_password_is_hidden_on_stderr() {
    // See #189: an empty port counts only before exactly `/@`, and a drive
    // only on Windows, so these are a user name and password: refused, and
    // shown without them.
    let env = Env::new();
    let mut cases = vec![
        ("https://first.last:/pw/@host.example/", "https://***@host.example/"),
        ("https://first.last:#pw/@host.example/", "https://***@host.example/"),
    ];
    if !cfg!(windows) {
        cases.push(("file://u:/pw/@host/x", "file://***@host/x"));
    }
    for (input, shown) in cases {
        let err = env.stderr(&["follow", "--no-pull", input]);
        assert!(err.contains(shown) && !err.contains("pw") && !err.contains("first.last"), "{input}: {err}");
        assert!(!err.contains("u:/"), "{input}: {err}");
    }
    let listed = stdout(env.cmd().arg("following").assert().success().get_output());
    assert!(listed.trim().is_empty(), "{listed}");
}

/// A feed host cannot reach the terminal with control characters (#277):
/// an `issuer` holding an OSC title sequence is refused, and the error is
/// printed with the sequence escaped, from `pull` of one feed and of all.
#[test]
fn control_characters_from_a_feed_never_reach_the_terminal() {
    let env = Env::new();
    let site = tempfile::tempdir().unwrap();
    let issuer = "did:web:\u{1b}]0;owned\u{7}\u{1b}[2Kexample.com";
    let digest = trustgraph_core::feed::digest("").to_string();
    let index = serde_json::json!({
        "@context": ["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"],
        "type": ["VerifiableCredential", "TrustFeedCredential"],
        "issuer": issuer,
        "validFrom": "2026-01-01T00:00:00Z",
        "credentialSubject": { "id": issuer, "atomCount": 0, "atomsDigest": digest },
        "proof": {},
    });
    std::fs::write(site.path().join("index.json"), index.to_string()).unwrap();
    std::fs::write(site.path().join("atoms.ndjson"), "").unwrap();
    let feed = site.path().to_str().unwrap();
    // Pinned to another owner, as `next` printed the new one raw.
    let following = serde_json::json!({ "feeds": [{ "feed": feed, "owner": "did:key:z6MkPinned" }] });
    std::fs::write(env.home.path().join("following.json"), following.to_string()).unwrap();
    for args in [&["pull", feed][..], &["pull"]] {
        let err = env.stderr(args);
        assert!(err.contains("owned"), "{args:?}: {err}");
        assert!(err.contains(r"\u{1b}]0;owned\u{7}"), "{args:?}: {err}");
        assert!(!err.contains('\u{1b}') && !err.contains('\u{7}'), "{args:?}: {err:?}");
    }
}

// #277, review of #298: core echoes a feed's property names as they are,
// so the CLI's own error print must escape them, for one pull and for all.
#[test]
fn control_characters_in_a_feed_index_never_reach_the_terminal() {
    let env = Env::new();
    let site = tempfile::tempdir().unwrap();
    let issuer = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
    let digest = trustgraph_core::feed::digest("").to_string();
    let index = serde_json::json!({
        "@context": ["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"],
        "type": ["VerifiableCredential", "TrustFeedCredential"],
        "issuer": issuer,
        "validFrom": "2026-01-01T00:00:00Z",
        "credentialSubject": { "id": issuer, "atomCount": 0, "atomsDigest": digest },
        "proof": {},
        "\u{1b}]0;owned\u{7}": true,
    });
    std::fs::write(site.path().join("index.json"), index.to_string()).unwrap();
    std::fs::write(site.path().join("atoms.ndjson"), "").unwrap();
    let feed = site.path().to_str().unwrap();
    let following = serde_json::json!({ "feeds": [{ "feed": feed }] });
    std::fs::write(env.home.path().join("following.json"), following.to_string()).unwrap();
    for args in [&["pull", feed][..], &["pull"]] {
        let err = env.stderr(args);
        assert!(err.contains(r"\u{1b}]0;owned\u{7}"), "{args:?}: {err}");
        assert!(!err.contains('\u{1b}') && !err.contains('\u{7}'), "{args:?}: {err:?}");
    }
}

// #277, review of #298: a stored credential's error can echo a property
// name; both stored-check warnings escape it.
#[test]
fn control_characters_in_a_stored_credential_never_reach_the_terminal() {
    let env = Env::new();
    let run = |args: &[&str], stdin: &str| {
        let out = env.cmd().args(args).write_stdin(stdin.to_owned()).assert().success().get_output().clone();
        (String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
    };
    run(&["key", "new"], "");
    let (old, _) = run(&["atom", "-t", "https://a.example", "-v", "0.2", "--sign"], "");
    run(&["add"], &old);
    let (old_id, _) = run(&["id"], &old);
    let (new, _) = run(&["atom", "-t", "https://a.example", "-v", "0.9", "--replaces", old_id.trim(), "--sign"], "");
    run(&["add"], &new);
    // Give the replacing record's proof a property named with controls.
    let store = env.home.path().join("atoms.ndjson");
    let text = std::fs::read_to_string(&store).unwrap();
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let mut record: serde_json::Value = serde_json::from_str(line).unwrap();
            if record["atom"].get("replaces").is_some() {
                record["credential"]["proof"]["\u{1b}]0;owned\u{7}"] = true.into();
            }
            record.to_string()
        })
        .collect();
    std::fs::write(&store, lines.join("\n") + "\n").unwrap();
    for (args, warning) in [
        (&["query", "--signed-only"][..], "warning: skipped stored atom"),
        (&["lens"], "warning: ignored the replaces of stored atom"),
    ] {
        let (_, err) = run(args, "");
        assert!(err.contains(warning), "{args:?}: {err}");
        assert!(err.contains(r"\u{1b}]0;owned\u{7}"), "{args:?}: {err}");
        assert!(!err.contains('\u{1b}') && !err.contains('\u{7}'), "{args:?}: {err:?}");
    }
}

// #316: table output on stdout escapes what an atom carries. Core refuses
// control characters in an atom, but not a bidi override, which would
// reorder the row on a terminal: `query` and `lens` tables print it escaped.
#[test]
fn a_bidi_override_in_an_atom_is_escaped_in_tables() {
    let env = Env::new();
    let run = |args: &[&str], stdin: &str| {
        let out = env.cmd().args(args).write_stdin(stdin.to_owned()).assert().success().get_output().clone();
        String::from_utf8(out.stdout).unwrap()
    };
    let key: serde_json::Value = serde_json::from_str(&run(&["key", "new"], "")).unwrap();
    let did = key["did"].as_str().unwrap();
    let atom = serde_json::json!({
        "source": did,
        "target": "https://a.example/\u{202e}gpj.exe",
        "content": "sushi\u{202e}reversed",
        "value": 0.5,
    });
    run(&["add"], &format!("{atom}\n"));
    for args in [&["query", "--format", "table"][..], &["lens", "--format", "table"]] {
        let table = run(args, "");
        assert!(table.contains(r"https://a.example/\u{202e}gpj.exe"), "{args:?}: {table}");
        assert!(!table.contains('\u{202e}'), "{args:?}: {table:?}");
    }
    let table = run(&["query", "--format", "table"], "");
    assert!(table.contains(r"sushi\u{202e}reversed"), "{table}");
}

// #317: a name in `contacts.json` over the name rule's 64 bytes is warned
// about on load, as `contact rm` refuses it.
#[test]
fn a_contact_name_over_64_bytes_warns_on_load() {
    let env = Env::new();
    let long = "a".repeat(65);
    let contacts = serde_json::json!({ long.clone(): "did:key:z6MkLong" });
    std::fs::write(env.home.path().join("contacts.json"), contacts.to_string()).unwrap();
    let out = env.cmd().args(["contact", "list"]).write_stdin("").assert().success().get_output().clone();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains(&format!("`{long}` is not a valid contact name")), "{err}");
    assert!(env.stderr(&["contact", "rm", &long]).contains("names may contain only"));
}

/// #344 (S-11): `trust pull`'s stdout JSON `error` escapes what a feed host
/// put in it, as its stderr line does. Core echoes a feed's property names
/// as they are, and `serde_json` escapes only the C0 controls, so a C1
/// control (`\u{9b}`, a CSI) or a bidi override would be printed raw.
#[test]
fn control_characters_from_a_feed_never_reach_stdout() {
    let env = Env::new();
    let site = tempfile::tempdir().unwrap();
    let issuer = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
    let digest = trustgraph_core::feed::digest("").to_string();
    let index = serde_json::json!({
        "@context": ["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"],
        "type": ["VerifiableCredential", "TrustFeedCredential"],
        "issuer": issuer,
        "validFrom": "2026-01-01T00:00:00Z",
        "credentialSubject": { "id": issuer, "atomCount": 0, "atomsDigest": digest },
        "proof": {},
        "\u{9b}2K\u{202e}": true,
    });
    std::fs::write(site.path().join("index.json"), index.to_string()).unwrap();
    std::fs::write(site.path().join("atoms.ndjson"), "").unwrap();
    let feed = site.path().to_str().unwrap();
    let following = serde_json::json!({ "feeds": [{ "feed": feed }] });
    std::fs::write(env.home.path().join("following.json"), following.to_string()).unwrap();
    let out = env.cmd().arg("pull").write_stdin("").assert().failure().get_output().clone();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let error = serde_json::from_str::<serde_json::Value>(stdout.trim()).unwrap()["error"].as_str().unwrap().to_owned();
    assert!(error.contains(r"\u{9b}2K\u{202e}"), "{error}");
    assert!(!stdout.contains('\u{9b}') && !stdout.contains('\u{202e}'), "{stdout:?}");
}
