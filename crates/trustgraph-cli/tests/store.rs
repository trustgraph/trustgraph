//! End-to-end tests: a damaged local store (see #81) still opens. Bad lines
//! are skipped with a warning, and a crash's partial last line does not
//! corrupt the next append.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

use std::fs;
use std::path::PathBuf;

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value as Json;
use tempfile::TempDir;

struct Env {
    home: TempDir,
}

impl Env {
    fn new() -> Self {
        let env = Self { home: common::tempdir().unwrap() };
        env.run(&["key", "new", "default"], "");
        env
    }

    fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("trust").unwrap();
        cmd.env("TRUST_HOME", self.home.path()).env_remove("TRUST_KEY");
        cmd
    }

    fn run(&self, args: &[&str], stdin: &str) -> String {
        let out = self.cmd().args(args).write_stdin(stdin).assert().success().get_output().stdout.clone();
        String::from_utf8(out).unwrap()
    }

    fn store(&self) -> PathBuf {
        self.home.path().join("atoms.ndjson")
    }

    /// An unsigned atom about `target`, as one NDJSON line.
    fn atom(&self, target: &str) -> String {
        self.run(&["atom", "-t", target, "-v", "0.5"], "")
    }

    /// Runs `trust query`, expecting success; returns the targets found and stderr.
    fn query(&self) -> (Vec<String>, String) {
        let out = self.cmd().arg("query").assert().success().get_output().clone();
        let targets = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Json>(l).unwrap()["target"].as_str().unwrap().to_owned())
            .collect();
        (targets, String::from_utf8(out.stderr).unwrap())
    }
}

#[test]
fn garbage_line_is_skipped_with_a_warning() {
    let env = Env::new();
    env.run(&["add"], &env.atom("https://a.example"));
    fs::write(env.store(), format!("{}{{garbage\n", fs::read_to_string(env.store()).unwrap())).unwrap();
    env.run(&["add"], &env.atom("https://b.example"));

    let (targets, stderr) = env.query();
    assert_eq!(targets, ["https://a.example", "https://b.example"], "good lines before and after the bad one load");
    assert!(stderr.contains("warning:") && stderr.contains("atoms.ndjson:2"), "{stderr}");
    assert!(stderr.contains("not a valid record"), "{stderr}");
    env.cmd().args(["lens"]).assert().success();
}

#[test]
fn invalid_utf8_line_is_skipped_with_a_warning() {
    let env = Env::new();
    env.run(&["add"], &env.atom("https://a.example"));
    let mut bytes = fs::read(env.store()).unwrap();
    bytes.extend_from_slice(b"\xff\xfe\n");
    fs::write(env.store(), bytes).unwrap();
    env.run(&["add"], &env.atom("https://b.example"));

    let (targets, stderr) = env.query();
    assert_eq!(targets, ["https://a.example", "https://b.example"]);
    assert!(stderr.contains("atoms.ndjson:2: not valid UTF-8"), "{stderr}");
}

#[test]
fn truncated_last_line_is_recovered_and_the_next_add_starts_a_fresh_line() {
    let env = Env::new();
    env.run(&["add"], &env.atom("https://a.example"));
    let partial = env.atom("https://lost.example");
    let mut text = fs::read_to_string(env.store()).unwrap();
    text.push_str(&partial[..partial.len() / 2]); // A crash mid-append: no newline.
    fs::write(env.store(), &text).unwrap();

    let (targets, stderr) = env.query();
    assert_eq!(targets, ["https://a.example"]);
    assert!(stderr.contains("atoms.ndjson:2") && stderr.contains("incomplete final line"), "{stderr}");

    env.cmd().arg("add").write_stdin(env.atom("https://b.example")).assert().success();
    let written = fs::read_to_string(env.store()).unwrap();
    assert!(written.ends_with('\n'));
    let lines: Vec<&str> = written.lines().collect();
    assert_eq!(lines.len(), 3, "the partial line stays; the new record gets its own line");
    assert!(serde_json::from_str::<Json>(lines[2]).is_ok(), "{}", lines[2]);

    let (targets, stderr) = env.query();
    assert_eq!(targets, ["https://a.example", "https://b.example"]);
    // The partial line is now newline-terminated, but still skipped and named.
    assert!(stderr.contains("atoms.ndjson:2"), "{stderr}");
    assert!(!stderr.contains("incomplete final line"), "{stderr}");
}

#[test]
fn a_valid_last_line_without_newline_still_gets_a_fresh_line_after_it() {
    let env = Env::new();
    env.run(&["add"], &env.atom("https://a.example"));
    let text = fs::read_to_string(env.store()).unwrap();
    fs::write(env.store(), text.trim_end()).unwrap();

    env.cmd()
        .arg("add")
        .write_stdin(env.atom("https://b.example"))
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    let (targets, stderr) = env.query();
    assert_eq!(targets, ["https://a.example", "https://b.example"]);
    assert_eq!(stderr, "");
}
