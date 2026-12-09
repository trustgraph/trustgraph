//! End-to-end tests: `trust add` is all or nothing (see #83). Every item is
//! verified before the first is written, so one bad item leaves the store
//! unchanged and the error names it.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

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

    /// A signed credential about `target` with value 1, as one NDJSON line.
    fn signed(&self, target: &str) -> String {
        let atom = self.run(&["atom", "-t", target, "-v", "1"], "");
        self.run(&["sign"], &atom)
    }

    /// The targets in the store, in the order they were added.
    fn targets(&self) -> Vec<String> {
        self.run(&["query"], "")
            .lines()
            .map(|l| serde_json::from_str::<Json>(l).unwrap()["target"].as_str().unwrap().to_owned())
            .collect()
    }
}

#[test]
fn a_forged_item_stores_nothing() {
    let env = Env::new();
    let good = env.signed("https://good.example");
    let good2 = env.signed("https://good2.example");
    let forged = env.signed("https://forged.example").replace("\"value\":\"1\"", "\"value\":\"0.1\"");
    assert!(forged.contains("\"value\":\"0.1\""));

    env.cmd()
        .arg("add")
        .write_stdin(format!("{good}{forged}{good2}"))
        .assert()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains("item 2").and(predicate::str::contains("verification failed")));
    let targets = env.targets();
    assert!(targets.is_empty(), "{targets:?}");
}

#[test]
fn good_items_are_all_stored() {
    let env = Env::new();
    let good = env.signed("https://good.example");
    let good2 = env.signed("https://good2.example");

    let out = env.run(&["add"], &format!("{good}{good2}"));
    assert_eq!(out.lines().count(), 2);
    assert_eq!(env.targets(), ["https://good.example", "https://good2.example"]);
}

#[test]
fn a_bad_last_item_keeps_the_store_as_it_was() {
    let env = Env::new();
    let first = env.signed("https://first.example");
    env.run(&["add"], &first);

    let good = env.signed("https://good.example");
    let invalid = env.run(&["atom", "-t", "https://bad.example", "-v", "0.5"], "").replace("0.5", "7");
    env.cmd()
        .arg("add")
        .write_stdin(format!("{good}{invalid}"))
        .assert()
        .code(1)
        .stderr(predicate::str::contains("item 2"));
    assert_eq!(env.targets(), ["https://first.example"]);
}
