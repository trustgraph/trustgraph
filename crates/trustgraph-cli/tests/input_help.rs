//! End-to-end tests for input that starts with a UTF-8 byte order mark, and
//! for the directions `trust convert --help` names for each format.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

use assert_cmd::Command;
use serde_json::Value as Json;
use tempfile::TempDir;

/// The UTF-8 byte order mark that Windows editors and PowerShell write.
const BOM: &str = "\u{feff}";

struct Env {
    home: TempDir,
}

impl Env {
    fn new() -> Self {
        Self { home: common::tempdir().unwrap() }
    }

    fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("trust").unwrap();
        cmd.env("TRUST_HOME", self.home.path()).env_remove("TRUST_KEY").env_remove("TRUST_OFFLINE");
        cmd
    }

    /// Runs `trust ARGS` with `stdin`, expecting success; returns stdout.
    fn run(&self, args: &[&str], stdin: &str) -> String {
        let out = self.cmd().args(args).write_stdin(stdin).assert().success().get_output().stdout.clone();
        String::from_utf8(out).unwrap()
    }

    /// Signs an atom about `target` by the default key; one line of NDJSON.
    fn signed(&self, target: &str) -> String {
        let atom = self.run(&["atom", "-t", target, "-v", "0.8", "--no-timestamp"], "");
        self.run(&["sign"], &atom)
    }

    /// Writes `text` to a file in the home; returns its path.
    fn file(&self, name: &str, text: &str) -> String {
        let path = self.home.path().join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    }
}

/// Asserts `trust verify` output says every item is valid, and counts them.
fn all_valid(stdout: &str) -> usize {
    let results: Vec<Json> = stdout.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(results.iter().all(|r| r["valid"] == true), "{stdout}");
    results.len()
}

#[test]
fn bom_prefixed_json_and_ndjson_on_stdin_verify() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let one = env.signed("https://sushi.example");
    let two = format!("{one}{}", env.signed("https://ramen.example"));

    assert_eq!(all_valid(&env.run(&["verify"], &format!("{BOM}{one}"))), 1);
    assert_eq!(all_valid(&env.run(&["verify"], &format!("{BOM}{two}"))), 2);
    // CRLF line ends, as Windows writes them, with the BOM.
    assert_eq!(all_valid(&env.run(&["verify"], &format!("{BOM}{}", two.replace('\n', "\r\n")))), 2);
    // `-` is stdin too.
    assert_eq!(all_valid(&env.run(&["verify", "-"], &format!("{BOM}{two}"))), 2);
}

#[test]
fn bom_prefixed_json_and_ndjson_files_verify() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let one = env.signed("https://sushi.example");
    let two = format!("{one}{}", env.signed("https://ramen.example"));

    let json = env.file("one.json", &format!("{BOM}{one}"));
    let ndjson = env.file("two.ndjson", &format!("{BOM}{two}"));
    assert_eq!(all_valid(&env.run(&["verify", &json], "")), 1);
    assert_eq!(all_valid(&env.run(&["verify", &ndjson], "")), 2);
    // Every command that reads input goes through the same reader.
    assert_eq!(env.run(&["id", &ndjson], "").lines().count(), 2);
    env.run(&["add", &ndjson], "");
    assert_eq!(env.run(&["query"], "").lines().count(), 2);
}

#[test]
fn bom_prefixed_vc_jwt_tokens_verify() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let atom = env.run(&["atom", "-t", "https://sushi.example", "-v", "0.9", "--no-timestamp"], "");
    let jwt = env.run(&["convert", "--to", "vc-jwt"], &atom);
    assert!(jwt.starts_with("eyJ"), "{jwt}");
    assert_eq!(all_valid(&env.run(&["verify"], &format!("{BOM}{jwt}"))), 1);
}

#[test]
fn bom_alone_is_no_input() {
    let env = Env::new();
    env.cmd().arg("id").write_stdin(BOM).assert().failure().stderr(predicates::str::contains("no input"));
    // A BOM anywhere but the start is still an error.
    env.cmd()
        .arg("id")
        .write_stdin(format!(
            "{{\"source\":\"urn:a\",\"target\":\"urn:b\"}}\n{BOM}{{\"source\":\"urn:a\",\"target\":\"urn:c\"}}"
        ))
        .assert()
        .failure()
        .stderr(predicates::str::contains("item 2 is not valid JSON"));
}

#[test]
fn bom_prefixed_did_log_resolves() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.home.path().join("did.jsonl");
    let created = env.run(
        &[
            "did",
            "webvh",
            "create",
            "--domain",
            "example.com",
            "--version-time",
            "2026-01-01T00:00:00Z",
            "-o",
            log.to_str().unwrap(),
        ],
        "",
    );
    let did =
        serde_json::from_str::<Json>(created.lines().next().unwrap()).unwrap()["did"].as_str().unwrap().to_owned();
    let text = std::fs::read_to_string(&log).unwrap();
    let bom_log = env.file("bom-did.jsonl", &format!("{BOM}{text}"));

    // A fresh home, offline: the log given by hand resolves.
    let offline = Env::new();
    let resolved = offline.run(&["--offline", "did", "resolve", &did, "--log", &bom_log], "");
    assert!(resolved.contains(&did), "{resolved}");
}

#[test]
fn bom_prefixed_did_witness_file_resolves() {
    // A did:webvh log whose entries need witness proofs (the didwebvh vectors).
    let vectors = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../trustgraph-core/tests/vectors/didwebvh/witness-threshold");
    let log = vectors.join("did.jsonl");
    let witness = std::fs::read_to_string(vectors.join("did-witness.json")).unwrap();
    let did = "did:webvh:QmaaKkr6nu7uSTpjSfAr3r7xBezNZGpWu6Gwtgqr6A4ynC:example.com";

    let env = Env::new();
    let bom_witness = env.file("bom-did-witness.json", &format!("{BOM}{witness}"));
    let resolved =
        env.run(&["--offline", "did", "resolve", did, "--log", log.to_str().unwrap(), "--witness", &bom_witness], "");
    assert!(resolved.contains(did), "{resolved}");
}

/// The `- <name>: <doc>` entry for `name` in `trust convert --help`, with its
/// wrapped lines joined.
fn help_entry(help: &str, name: &str) -> String {
    let joined = help.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    let start = joined.find(&format!("- {name}: ")).unwrap_or_else(|| panic!("no entry for {name}"));
    let rest = &joined[start + 2..];
    // The last `--to` entry ends where `--from` starts, whose doc also says "[export only]".
    let end = [" - ", " --from <FROM>"].iter().filter_map(|sep| rest.find(sep)).min().unwrap_or(rest.len());
    rest[..end].to_owned()
}

#[test]
fn convert_help_names_each_formats_direction() {
    let env = Env::new();
    let help = env.run(&["convert", "--help"], "");

    for name in ["atom", "credential", "canonical", "reputon", "vc-jwt", "caip-261"] {
        assert!(help_entry(&help, name).contains("[both ways"), "{name}: {}", help_entry(&help, name));
    }
    for name in ["ijv-csv", "atproto-label", "nostr-label", "schema-org"] {
        assert!(help_entry(&help, name).contains("[export only]"), "{name}: {}", help_entry(&help, name));
    }
    // The one-line summary says which are one way.
    let summary = help.lines().take_while(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    assert!(summary.contains("export them (one way)"), "{summary}");
    assert!(!summary.contains("to and from other formats"), "{summary}");

    // And `--from` really refuses the export-only formats.
    for name in ["ijv-csv", "atproto-label", "nostr-label", "schema-org"] {
        env.cmd().args(["convert", "--from", name]).write_stdin("{}").assert().code(2);
    }
}

#[test]
fn bom_prefixed_secret_key_imports() {
    let env = Env::new();
    let created: Json = serde_json::from_str(env.run(&["key", "new"], "").lines().next().unwrap()).unwrap();
    let secret = env.run(&["key", "export"], "");

    // As PowerShell's `Out-File` or Notepad saves it: a BOM, and CRLF.
    for (name, stdin) in [("bom", format!("{BOM}{secret}")), ("bom-crlf", format!("{BOM}{}\r\n", secret.trim()))] {
        let imported: Json = serde_json::from_str(env.run(&["key", "import", name], &stdin).trim()).unwrap();
        assert_eq!(imported["did"], created["did"], "{name}");
    }
}

#[test]
fn bom_prefixed_local_feed_index_follows_and_pulls() {
    let alice = Env::new();
    alice.run(&["key", "new"], "");
    alice.run(&["add"], &alice.signed("https://sushi.example"));
    let site = common::tempdir().unwrap();
    alice.run(&["publish", "--out", site.path().to_str().unwrap()], "");

    // Only the index gets a BOM: the atoms file must stay byte-exact.
    let index = site.path().join("index.json");
    let text = std::fs::read_to_string(&index).unwrap();
    std::fs::write(&index, format!("{BOM}{text}")).unwrap();

    let bob = Env::new();
    let followed: Json =
        serde_json::from_str(bob.run(&["follow", site.path().to_str().unwrap()], "").lines().next().unwrap()).unwrap();
    assert_eq!((followed["status"].as_str(), followed["added"].as_u64()), (Some("updated"), Some(1)), "{followed}");
    let pulled: Json = serde_json::from_str(bob.run(&["pull"], "").lines().next().unwrap()).unwrap();
    assert_eq!(pulled["status"], "unchanged", "{pulled}");
}
