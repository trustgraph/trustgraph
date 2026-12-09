//! End-to-end tests for stored credentials that are verified again before
//! they are trusted without `--signed-only`: a `replaces` in `trust lens`,
//! and every credential `trust publish` ships. An edit to
//! `$TRUST_HOME/atoms.ndjson` must not hide another atom or reach a feed.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

use std::fs;
use std::path::PathBuf;

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value as Json;
use tempfile::TempDir;

const TYPO: &str = "https://sushi.exmaple";
const FIXED: &str = "https://sushi.example";

struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        let home = Self { dir: common::tempdir().unwrap() };
        home.run(&["key", "new"], "");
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

    /// The lens's targets, and stderr.
    fn lens(&self) -> (Vec<String>, String) {
        let output = self.cmd(&["lens", "--topic", "sushi"], "").assert().success().get_output().clone();
        let targets = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Json>(l).unwrap()["target"].as_str().unwrap().to_owned())
            .collect();
        (targets, String::from_utf8(output.stderr).unwrap())
    }

    fn store(&self) -> PathBuf {
        self.dir.path().join("atoms.ndjson")
    }

    /// Rewrites the stored record about `target` with `edit`.
    fn tamper(&self, target: &str, edit: impl Fn(&mut Json)) {
        let text = fs::read_to_string(self.store()).unwrap();
        let mut found = false;
        let lines: Vec<String> = text
            .lines()
            .map(|line| {
                let mut record: Json = serde_json::from_str(line).unwrap();
                if record["atom"]["target"] == target {
                    edit(&mut record);
                    found = true;
                }
                serde_json::to_string(&record).unwrap()
            })
            .collect();
        assert!(found, "no stored record about {target}");
        fs::write(self.store(), lines.join("\n") + "\n").unwrap();
    }
}

/// A home with a signed rating of `TYPO`, and a signed rating of `FIXED`
/// that replaces it.
fn replaced() -> Home {
    let home = Home::new();
    let typo = home.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
    let typo_id = home.run(&["id", "--credential"], &typo);
    let fixed =
        home.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", typo_id.trim(), "--sign"], "");
    home.run(&["add"], &format!("{typo}{fixed}"));
    home
}

#[test]
fn an_intact_replaces_hides_the_replaced_atom() {
    let home = replaced();
    let (targets, stderr) = home.lens();
    assert_eq!(targets, [FIXED]);
    assert!(!stderr.contains("warning"), "{stderr}");
}

#[test]
fn an_edited_stored_credential_cannot_replace() {
    let home = replaced();
    // Both copies edited alike: only the signature can tell.
    home.tamper(FIXED, |record| {
        record["atom"]["value"] = "1".into();
        record["credential"]["credentialSubject"]["value"] = "1".into();
    });
    let (targets, stderr) = home.lens();
    assert_eq!(targets, [FIXED, TYPO], "both count: {stderr}");
    assert!(stderr.contains("warning: ignored the replaces of stored atom"), "{stderr}");
    assert!(stderr.contains("its credential does not verify"), "{stderr}");
}

#[test]
fn a_replaces_added_to_a_stored_atom_is_ignored() {
    let home = Home::new();
    let typo = home.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
    let typo_id = home.run(&["id", "--credential"], &typo);
    let fixed = home.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--sign"], "");
    home.run(&["add"], &format!("{typo}{fixed}"));
    // The credential (intact) replaces nothing; the stored atom now says it does.
    home.tamper(FIXED, |record| record["atom"]["replaces"] = format!("ipfs://{}", typo_id.trim()).into());
    let (targets, stderr) = home.lens();
    assert_eq!(targets, [FIXED, TYPO], "both count: {stderr}");
    assert!(stderr.contains("does not match its credential"), "{stderr}");
}

#[test]
fn publish_refuses_an_edited_stored_value() {
    let home = replaced();
    let out = home.dir.path().join("feed");
    home.tamper(TYPO, |record| record["atom"]["value"] = "-1".into());
    home.cmd(&["publish", "--out", out.to_str().unwrap()], "")
        .assert()
        .code(1)
        .stderr(predicate::str::starts_with("error: stored atom "))
        .stderr(predicate::str::contains("does not match its credential"));
    assert!(!out.join("index.json").exists() && !out.join("atoms.ndjson").exists());

    // Both copies edited alike: the signature check catches it.
    home.tamper(TYPO, |record| {
        record["atom"]["value"] = "-1".into();
        record["credential"]["credentialSubject"]["value"] = "-1".into();
    });
    home.cmd(&["publish", "--out", out.to_str().unwrap()], "")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("its credential does not verify"));
    assert!(!out.exists(), "no feed directory is written");
}

#[test]
fn publish_ships_intact_stored_credentials() {
    let home = replaced();
    let out = home.dir.path().join("feed");
    home.run(&["publish", "--out", out.to_str().unwrap()], "");
    assert_eq!(fs::read_to_string(out.join("atoms.ndjson")).unwrap().lines().count(), 2);
}

#[test]
fn with_no_replaces_query_lists_every_stored_atom_in_order() {
    let home = Home::new();
    let first = home.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
    let second = home.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.5"], "");
    let third = home.run(&["atom", "-t", "https://ramen.example", "-c", "ramen", "-v", "0.7", "--sign"], "");
    home.run(&["add"], &format!("{first}{second}{third}"));
    let output = home.cmd(&["query"], "").assert().success().get_output().clone();
    let targets: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| {
            let record: Json = serde_json::from_str(l).unwrap();
            let atom = record.get("atom").unwrap_or(&record);
            atom["target"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(targets, [TYPO, FIXED, "https://ramen.example"]);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn with_no_replaces_lens_counts_every_stored_atom() {
    let home = Home::new();
    let first = home.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
    let second = home.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.5"], "");
    home.run(&["add"], &format!("{first}{second}"));
    let (mut targets, stderr) = home.lens();
    // The lens sorts by score, so compare as a set.
    targets.sort();
    let mut expected = [TYPO, FIXED];
    expected.sort_unstable();
    assert_eq!(targets, expected);
    assert!(stderr.is_empty(), "{stderr}");
}
