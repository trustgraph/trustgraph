//! End-to-end tests for `--signed-only` on `trust query` and `trust lens`:
//! a stored credential is verified again, not trusted, so an edit to
//! `$TRUST_HOME/atoms.ndjson` cannot make a forged rating count.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::fs;
use std::path::PathBuf;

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
        let home = Self { dir: tempfile::tempdir().unwrap() };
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
