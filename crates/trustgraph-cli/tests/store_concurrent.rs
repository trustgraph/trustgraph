//! End-to-end tests: parallel `trust add` processes on one store (see #84).
//! The same atom lands once; different atoms all land.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

use std::fs;
use std::process::{Child, Command, Stdio};

use tempfile::TempDir;

/// Processes started at once in each test.
const N: usize = 10;

/// Runs `trust` in `home`, expecting success, and returns its output.
fn trust(home: &TempDir, args: &[&str]) -> std::process::Output {
    let out = Command::new(assert_cmd::cargo::cargo_bin("trust"))
        .env("TRUST_HOME", home.path())
        .env_remove("TRUST_KEY")
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    out
}

/// A home with a default key, so `trust atom` has a source.
fn home() -> TempDir {
    let home = common::tempdir().unwrap();
    trust(&home, &["key", "new", "default"]);
    home
}

/// Writes an unsigned atom about `target` to a file in `home` and returns its path.
fn atom_file(home: &TempDir, target: &str, name: &str) -> String {
    let out = trust(home, &["atom", "-t", target, "-v", "0.5"]);
    let path = home.path().join(name);
    fs::write(&path, out.stdout).unwrap();
    path.to_str().unwrap().to_owned()
}

/// Starts `trust add FILE` for each file at once, then waits for all of them.
fn add_in_parallel(home: &TempDir, files: &[String]) {
    let children: Vec<Child> = files
        .iter()
        .map(|file| {
            Command::new(assert_cmd::cargo::cargo_bin("trust"))
                .env("TRUST_HOME", home.path())
                .env_remove("TRUST_KEY")
                .args(["add", file])
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
}

fn store_lines(home: &TempDir) -> usize {
    fs::read_to_string(home.path().join("atoms.ndjson")).unwrap().lines().count()
}

#[test]
fn parallel_adds_of_one_atom_store_it_once() {
    let home = home();
    let file = atom_file(&home, "urn:same", "a1.json");
    add_in_parallel(&home, &vec![file; N]);
    assert_eq!(store_lines(&home), 1);
    assert!(!home.path().join("atoms.ndjson.lock").exists());
}

#[test]
fn parallel_adds_of_different_atoms_store_them_all() {
    let home = home();
    let files: Vec<String> = (0..N).map(|i| atom_file(&home, &format!("urn:t{i}"), &format!("a{i}.json"))).collect();
    add_in_parallel(&home, &files);
    assert_eq!(store_lines(&home), N);
    assert!(!home.path().join("atoms.ndjson.lock").exists());
}

/// Runs `trust` in `home` with `TRUST_LOCK_TIMEOUT` set, whatever the outcome.
fn trust_with_lock_timeout(home: &TempDir, timeout: &str, args: &[&str]) -> std::process::Output {
    Command::new(assert_cmd::cargo::cargo_bin("trust"))
        .env("TRUST_HOME", home.path())
        .env_remove("TRUST_KEY")
        .env("TRUST_LOCK_TIMEOUT", timeout)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn trust_lock_timeout_sets_how_long_add_waits() {
    let home = home();
    let file = atom_file(&home, "urn:a", "a.json");
    let lock = home.path().join("atoms.ndjson.lock");
    fs::write(&lock, "1\n").unwrap();
    let start = std::time::Instant::now();
    let out = trust_with_lock_timeout(&home, "1", &["add", &file]);
    let waited = start.elapsed();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(stderr.contains("the store is locked") && stderr.contains("after waiting 1s"), "{stderr}");
    // Well under the default of 10 s.
    assert!(waited < std::time::Duration::from_secs(6), "waited {waited:?}");
    assert!(lock.exists(), "another process's lock is left alone");
}

#[test]
fn a_bad_trust_lock_timeout_fails_clearly() {
    let home = home();
    let file = atom_file(&home, "urn:a", "a.json");
    for value in ["0", "abc", "1.5"] {
        for args in [&["add", file.as_str()][..], &["query"][..]] {
            let out = trust_with_lock_timeout(&home, value, args);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "{value} {args:?}");
            assert!(stderr.contains("TRUST_LOCK_TIMEOUT must be a whole number of seconds, at least 1"), "{stderr}");
        }
    }
    assert!(!home.path().join("atoms.ndjson").exists(), "nothing is added");
}
