//! End-to-end tests: parallel `trust add` processes on one store (see #84).
//! The same atom lands once; different atoms all land.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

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
    let home = tempfile::tempdir().unwrap();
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
