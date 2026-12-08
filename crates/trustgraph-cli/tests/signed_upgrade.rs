//! End-to-end tests for #273: a signed record and an unsigned copy of the
//! same atom share one ID. An unsigned copy stored first must not shut out
//! the signed record: a later `add`, `follow` or `pull` of the signed one
//! upgrades it, and an unsigned copy never shadows a signed one, whatever
//! the order of the store's lines.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::fs;
use std::path::PathBuf;

use assert_cmd::Command;
use serde_json::{Value as Json, json};
use tempfile::TempDir;

const TYPO: &str = "https://sushi.exmaple";
const FIXED: &str = "https://sushi.example";

/// One `trust` user, with their own home directory and key.
struct User {
    home: TempDir,
    did: String,
}

impl User {
    fn new() -> Self {
        let mut user = Self { home: tempfile::tempdir().unwrap(), did: String::new() };
        user.json_lines(&["key", "new"], "")[0]["did"].as_str().unwrap().clone_into(&mut user.did);
        user
    }

    fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("trust").unwrap();
        cmd.env("TRUST_HOME", self.home.path()).env_remove("TRUST_KEY").env_remove("TRUST_OFFLINE");
        cmd
    }

    fn run(&self, args: &[&str], stdin: &str) -> String {
        let out = self.cmd().args(args).write_stdin(stdin).assert().success().get_output().stdout.clone();
        String::from_utf8(out).unwrap()
    }

    fn json_lines(&self, args: &[&str], stdin: &str) -> Vec<Json> {
        self.run(args, stdin).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn store(&self) -> PathBuf {
        self.home.path().join("atoms.ndjson")
    }

    fn targets(&self, args: &[&str]) -> Vec<String> {
        self.json_lines(args, "").iter().map(|a| a["target"].as_str().unwrap().to_owned()).collect()
    }
}

/// Alice signs a sushi rating with a typo in its target, then a correction
/// that replaces it. Returns the correction, signed, and an unsigned copy of
/// its atom (what an attacker gets by stripping the proof).
fn alice_corrects_a_typo(alice: &User) -> (String, String) {
    let typo = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
    let typo_id = alice.run(&["id", "--credential"], &typo);
    let fixed =
        alice.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", typo_id.trim(), "--sign"], "");
    alice.run(&["add"], &format!("{typo}{fixed}"));
    // The atom the credential holds, as Alice's store keeps it.
    let stored = fs::read_to_string(alice.store()).unwrap();
    let record: Json = stored
        .lines()
        .map(|l| serde_json::from_str::<Json>(l).unwrap())
        .find(|r| r["atom"]["target"] == FIXED)
        .unwrap();
    let unsigned = record["atom"].to_string();
    // The stripped copy is a valid atom with the same ID as the credential.
    let unsigned_id = alice.run(&["id"], &unsigned);
    let signed_id = alice.json_lines(&["verify"], &fixed)[0]["id"].clone();
    assert_eq!(json!(unsigned_id.trim()), signed_id, "same atom, same id");
    (fixed, format!("{unsigned}\n"))
}

#[test]
fn follow_upgrades_an_unsigned_copy_already_stored() {
    let (alice, bob) = (User::new(), User::new());
    let (_, unsigned) = alice_corrects_a_typo(&alice);
    let dir = tempfile::tempdir().unwrap();
    alice.run(&["publish", "--out", dir.path().to_str().unwrap()], "");

    // Bob trusts Alice on sushi, and holds an unsigned copy of her correction.
    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    let added = bob.json_lines(&["add"], &unsigned);
    assert_eq!((added[0]["added"].clone(), added[0]["signed"].clone()), (json!(true), json!(false)));

    // The feed's signed correction is added over the unsigned copy.
    let followed = &bob.json_lines(&["follow", dir.path().to_str().unwrap()], "")[0];
    assert_eq!((followed["atoms"].clone(), followed["added"].clone()), (json!(2), json!(2)), "{followed}");
    let signed = bob.targets(&["query", "--signed-only", "--source", &alice.did]);
    assert!(signed.contains(&FIXED.to_owned()), "{signed:?}");
    // One record per atom, the signed one.
    assert_eq!(bob.targets(&["query", "--source", &alice.did]).iter().filter(|t| *t == FIXED).count(), 1);

    // The correction counts, so the rating Alice withdrew is gone.
    let lens = bob.targets(&["lens", "--topic", "sushi"]);
    assert!(lens.contains(&FIXED.to_owned()), "{lens:?}");
    assert!(!lens.contains(&TYPO.to_owned()), "the withdrawn rating is still current: {lens:?}");

    // The store only grew: the unsigned line is still there, before the signed one.
    let lines = fs::read_to_string(bob.store()).unwrap();
    assert_eq!(lines.lines().count(), 4, "{lines}");
    // Reopened, the signed record still wins, and nothing more is added.
    assert_eq!(bob.json_lines(&["add"], &unsigned)[0]["added"], false);
    assert!(bob.targets(&["query", "--signed-only"]).contains(&FIXED.to_owned()));
}

#[test]
fn add_of_the_signed_record_upgrades_and_an_unsigned_copy_never_shadows_it() {
    let (alice, bob) = (User::new(), User::new());
    let (fixed, unsigned) = alice_corrects_a_typo(&alice);

    bob.run(&["add"], &unsigned);
    let added = bob.json_lines(&["add"], &fixed);
    assert_eq!((added[0]["added"].clone(), added[0]["signed"].clone()), (json!(true), json!(true)));
    // A second signed copy and another unsigned one add nothing.
    assert_eq!(bob.json_lines(&["add"], &fixed)[0]["added"], false);
    assert_eq!(bob.json_lines(&["add"], &unsigned)[0]["added"], false);
    assert_eq!(fs::read_to_string(bob.store()).unwrap().lines().count(), 2);
    assert_eq!(bob.targets(&["query", "--signed-only"]), [FIXED]);

    // Both in one batch, unsigned first, in a fresh home: both lines are
    // written and the signed one wins.
    let carol = User::new();
    let added = carol.json_lines(&["add"], &format!("{unsigned}{fixed}"));
    assert_eq!(added.iter().map(|a| a["added"].clone()).collect::<Vec<_>>(), [json!(true), json!(true)]);
    assert_eq!(carol.targets(&["query", "--signed-only"]), [FIXED]);
    assert_eq!(carol.targets(&["query"]), [FIXED]);
}

#[test]
fn an_unsigned_line_after_the_signed_one_does_not_shadow_it() {
    let (alice, bob) = (User::new(), User::new());
    let (fixed, _) = alice_corrects_a_typo(&alice);
    bob.run(&["add"], &fixed);

    // Another process (or a hand edit) appends the unsigned copy after it.
    let signed_line = fs::read_to_string(bob.store()).unwrap();
    let mut record: Json = serde_json::from_str(signed_line.trim()).unwrap();
    record.as_object_mut().unwrap().remove("credential").unwrap();
    fs::write(bob.store(), format!("{signed_line}{record}\n")).unwrap();

    assert_eq!(bob.targets(&["query", "--signed-only"]), [FIXED]);
    assert_eq!(bob.targets(&["query"]), [FIXED]);
    // An unsigned line before the signed one: the signed one still wins.
    fs::write(bob.store(), format!("{record}\n{signed_line}")).unwrap();
    assert_eq!(bob.targets(&["query", "--signed-only"]), [FIXED]);
    assert_eq!(bob.targets(&["query"]), [FIXED]);
}

#[test]
fn a_batch_adds_one_signed_copy_and_no_unsigned_copy_after_it() {
    let alice = User::new();
    let (fixed, unsigned) = alice_corrects_a_typo(&alice);

    // Signed first, then an unsigned copy and a second signed copy: only the
    // first is added, and the store holds one line.
    let dave = User::new();
    let added = dave.json_lines(&["add"], &format!("{fixed}{unsigned}{fixed}"));
    assert_eq!(added.iter().map(|a| a["added"].clone()).collect::<Vec<_>>(), [json!(true), json!(false), json!(false)]);
    assert_eq!(fs::read_to_string(dave.store()).unwrap().lines().count(), 1);
    assert_eq!(dave.targets(&["query", "--signed-only"]), [FIXED]);
}

/// #296: Alice signs one atom twice (two credentials, one atom ID). Under
/// protocol §6 a `replaces` withdraws only the credential it names, so the
/// atom stays current while either credential is live, and is withdrawn once
/// both are replaced, whichever one Bob's store holds as the atom's record.
#[test]
fn a_signed_twice_atom_stays_until_every_credential_is_replaced() {
    let (alice, bob) = (User::new(), User::new());
    let atom = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9"], "");
    let first = alice.run(&["sign", "--created", "2026-01-01T00:00:00Z"], &atom);
    let second = alice.run(&["sign", "--created", "2026-01-02T00:00:00Z"], &atom);
    assert_ne!(first, second);
    let replacing = |target: &str, credential: &str| {
        let id = alice.run(&["id", "--credential"], credential);
        alice.run(&["atom", "-t", target, "-c", "sushi", "-v", "0.9", "--replaces", id.trim(), "--sign"], "")
    };
    let (drops_first, drops_second) = (replacing(FIXED, &first), replacing("https://sushi.example/2", &second));
    let lenses: [&[&str]; 2] = [&["lens", "--topic", "sushi"], &["lens", "--topic", "sushi", "--signed-only"]];
    let typo_current = |user: &User| {
        lenses.map(|args| {
            let lens = user.targets(args);
            assert!(lens.contains(&FIXED.to_owned()), "{lens:?}");
            lens.contains(&TYPO.to_owned())
        })
    };

    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    assert_eq!(bob.json_lines(&["add"], &first)[0]["added"], true);
    assert_eq!(bob.json_lines(&["add"], &second)[0]["added"], true, "a second signed credential is stored");
    assert_eq!(bob.json_lines(&["add"], &second)[0]["added"], false, "once");
    // Still one record per atom: the first credential's.
    assert_eq!(bob.targets(&["query", "--source", &alice.did]), [TYPO]);

    // Withdrawing the record's own credential leaves the second one live.
    bob.run(&["add"], &drops_first);
    assert_eq!(typo_current(&bob), [true, true], "the second credential is still live");
    bob.run(&["add"], &drops_second);
    assert_eq!(typo_current(&bob), [false, false], "every credential is replaced");

    // The other way round, with both copies in one batch.
    let carol = User::new();
    carol.run(&["add"], &carol.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    let added = carol.json_lines(&["add"], &format!("{first}{second}{second}{drops_second}"));
    assert_eq!(added.iter().map(|a| a["added"].clone()).collect::<Vec<_>>(), [true, true, false, true]);
    for args in lenses {
        assert!(carol.targets(args).contains(&TYPO.to_owned()), "the first credential is still live");
    }
    carol.run(&["add"], &drops_first);
    assert_eq!(typo_current(&carol), [false, false], "every credential is replaced");
}

/// Alice signs one atom twice and adds both credentials; returns the two
/// credentials and a signed correction that replaces the first.
fn alice_signs_twice_and_replaces_the_first(alice: &User) -> (String, String, String) {
    let atom = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9"], "");
    let first = alice.run(&["sign", "--created", "2026-01-01T00:00:00Z"], &atom);
    let second = alice.run(&["sign", "--created", "2026-01-02T00:00:00Z"], &atom);
    let id = alice.run(&["id", "--credential"], &first);
    let drops_first =
        alice.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", id.trim(), "--sign"], "");
    (first, second, drops_first)
}

/// #296: `publish` ships a live credential for each atom (the record's own,
/// else another one not replaced), so a follower's lens matches the
/// owner's: an atom the owner still sees through its second credential is
/// not withdrawn for the follower.
#[test]
fn a_follower_sees_an_atom_the_owner_still_sees_through_another_credential() {
    let (alice, bob) = (User::new(), User::new());
    let (first, second, drops_first) = alice_signs_twice_and_replaces_the_first(&alice);
    for credential in [&first, &second, &drops_first] {
        assert_eq!(alice.json_lines(&["add"], credential)[0]["added"], true);
    }
    let mut owner = alice.targets(&["lens", "--topic", "sushi"]);
    owner.sort();
    assert_eq!(owner, [FIXED, TYPO], "the second credential keeps the atom for Alice");

    let dir = tempfile::tempdir().unwrap();
    alice.run(&["publish", "--out", dir.path().to_str().unwrap()], "");
    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    bob.run(&["follow", dir.path().to_str().unwrap()], "");
    for args in [&["lens", "--topic", "sushi"][..], &["lens", "--topic", "sushi", "--signed-only"]] {
        let mut follower: Vec<String> = bob.targets(args).into_iter().filter(|t| t != &alice.did).collect();
        follower.sort();
        assert_eq!(follower, owner, "{args:?}");
    }
}

/// #296: under `--signed-only` another stored credential keeps an atom
/// current only when it verifies; a tampered one is ignored with a warning.
#[test]
fn signed_only_ignores_another_credential_that_does_not_verify() {
    let (alice, bob) = (User::new(), User::new());
    let (first, second, drops_first) = alice_signs_twice_and_replaces_the_first(&alice);
    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    for credential in [&first, &second, &drops_first] {
        assert_eq!(bob.json_lines(&["add"], credential)[0]["added"], true);
    }
    let lens = ["lens", "--topic", "sushi", "--signed-only"];
    assert!(bob.targets(&lens).contains(&TYPO.to_owned()), "the second credential is live");

    // Tamper with the second credential's proof in Bob's store.
    let second: Json = serde_json::from_str(&second).unwrap();
    let lines: Vec<String> = fs::read_to_string(bob.store())
        .unwrap()
        .lines()
        .map(|line| {
            let mut stored: Json = serde_json::from_str(line).unwrap();
            if stored["credential"] == second {
                let proof = stored["credential"]["proof"]["proofValue"].as_str().unwrap().to_owned();
                let last = if proof.ends_with('2') { '3' } else { '2' };
                stored["credential"]["proof"]["proofValue"] = json!(format!("{}{last}", &proof[..proof.len() - 1]));
            }
            stored.to_string()
        })
        .collect();
    fs::write(bob.store(), lines.join("\n") + "\n").unwrap();

    let out = bob.cmd().args(lens).assert().success().get_output().clone();
    let targets: Vec<String> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Json>(l).unwrap()["target"].as_str().unwrap().to_owned())
        .collect();
    assert!(!targets.contains(&TYPO.to_owned()), "{targets:?}");
    assert!(targets.contains(&FIXED.to_owned()), "{targets:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("warning: ignored another credential of stored atom"), "{stderr}");
}

/// #341: Alice withdraws her typo rating, then an attacker hands out a copy
/// of the withdrawn credential with a junk member added to its proof set.
/// Returns the typo credential, Alice's correction, and the copy.
fn a_junk_copy_of_a_withdrawn_rating(alice: &User) -> (String, String, String) {
    let typo = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
    let typo_id = alice.run(&["id", "--credential"], &typo);
    let fixed =
        alice.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", typo_id.trim(), "--sign"], "");
    let mut copy: Json = serde_json::from_str(&typo).unwrap();
    copy["proof"] = json!([copy["proof"], { "type": "Junk" }]);
    let copy = format!("{copy}\n");
    // The copy verifies, holds the same atom, and has another credential ID.
    let (verified, original) = (&alice.json_lines(&["verify"], &copy)[0], &alice.json_lines(&["verify"], &typo)[0]);
    assert_eq!((verified["valid"].clone(), verified["id"].clone()), (json!(true), original["id"].clone()));
    assert_ne!(alice.run(&["id", "--credential"], &copy), typo_id);
    (typo, fixed, copy)
}

/// Bob trusts Alice on sushi; true for each lens mode (all, `--signed-only`)
/// whose output still holds the withdrawn rating. The correction is always there.
fn typo_in_lens(user: &User) -> [bool; 2] {
    [&["lens", "--topic", "sushi"][..], &["lens", "--topic", "sushi", "--signed-only"]].map(|args| {
        let lens = user.targets(args);
        assert!(lens.contains(&FIXED.to_owned()), "{args:?}: {lens:?}");
        lens.contains(&TYPO.to_owned())
    })
}

/// #341: a copy with a junk proof-set member is the withdrawn credential's
/// signature, so `add` stores nothing and the lens, with and without
/// `--signed-only`, still shows only the correction, in any order.
#[test]
fn a_junk_proof_set_member_does_not_revive_a_withdrawn_credential() {
    let alice = User::new();
    let (typo, fixed, copy) = a_junk_copy_of_a_withdrawn_rating(&alice);
    let trusting = |user: &User| {
        user.run(&["add"], &user.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    };

    let bob = User::new();
    trusting(&bob);
    bob.run(&["add"], &format!("{typo}{fixed}"));
    assert_eq!(typo_in_lens(&bob), [false, false]);
    let lines = fs::read_to_string(bob.store()).unwrap().lines().count();
    let added = bob.json_lines(&["add"], &copy);
    assert_eq!(added[0]["added"], false, "the same signature is stored: {added:?}");
    assert_eq!(fs::read_to_string(bob.store()).unwrap().lines().count(), lines, "nothing written");
    assert_eq!(typo_in_lens(&bob), [false, false], "the withdrawn rating stays withdrawn");

    // The copy first, in one batch: stored once, and still withdrawn.
    let carol = User::new();
    trusting(&carol);
    let added = carol.json_lines(&["add"], &format!("{copy}{typo}{copy}{fixed}"));
    assert_eq!(added.iter().map(|a| a["added"].clone()).collect::<Vec<_>>(), [true, false, false, true]);
    assert_eq!(typo_in_lens(&carol), [false, false]);
    // In separate runs, and without the credential Alice named at all.
    let dave = User::new();
    trusting(&dave);
    assert_eq!(dave.json_lines(&["add"], &copy)[0]["added"], true);
    assert_eq!(dave.json_lines(&["add"], &typo)[0]["added"], false);
    dave.run(&["add"], &fixed);
    assert_eq!(typo_in_lens(&dave), [false, false]);
    let erin = User::new();
    trusting(&erin);
    erin.run(&["add"], &format!("{copy}{fixed}"));
    assert_eq!(typo_in_lens(&erin), [false, false]);

    // A store that already holds the copy beside the credential (written
    // before #341) reads as one signature.
    let copy_line = fs::read_to_string(dave.store()).unwrap().lines().nth(1).unwrap().to_owned();
    assert!(copy_line.contains("Junk"), "{copy_line}");
    let held = fs::read_to_string(bob.store()).unwrap();
    fs::write(bob.store(), format!("{held}{copy_line}\n")).unwrap();
    assert_eq!(typo_in_lens(&bob), [false, false]);
}

/// #341: `publish` ships one credential per signature: Alice's feed holds her
/// correction and the withdrawn credential as she signed it, never the copy,
/// and a follower's lens shows only the correction.
#[test]
fn publish_ships_one_credential_per_signature() {
    let (alice, bob) = (User::new(), User::new());
    let (typo, fixed, copy) = a_junk_copy_of_a_withdrawn_rating(&alice);
    alice.run(&["add"], &format!("{typo}{fixed}"));
    assert_eq!(alice.json_lines(&["add"], &copy)[0]["added"], false);
    // Even when Alice's store already holds the copy (written before #341).
    let mut stored: Json =
        serde_json::from_str(fs::read_to_string(alice.store()).unwrap().lines().next().unwrap()).unwrap();
    stored["credential"] = serde_json::from_str(&copy).unwrap();
    let held = fs::read_to_string(alice.store()).unwrap();
    fs::write(alice.store(), format!("{held}{stored}\n")).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let published = &alice.json_lines(&["publish", "--out", dir.path().to_str().unwrap()], "")[0];
    assert_eq!(published["count"], 2, "{published}");
    let atoms = fs::read_to_string(dir.path().join("atoms.ndjson")).unwrap();
    assert_eq!(atoms.lines().count(), 2, "{atoms}");
    assert!(!atoms.contains("Junk"), "the copy is not shipped: {atoms}");
    let typo: Json = serde_json::from_str(&typo).unwrap();
    assert!(atoms.lines().any(|l| serde_json::from_str::<Json>(l).unwrap() == typo), "{atoms}");

    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    bob.run(&["follow", dir.path().to_str().unwrap()], "");
    assert_eq!(typo_in_lens(&bob), [false, false]);
}

/// #341: when the record's own credential is a junk-proof copy of a replaced
/// credential (the copy was stored first), `publish` ships the atom's other
/// live credential, not the copy, so a follower's lens matches the owner's.
#[test]
fn publish_skips_a_record_that_is_a_copy_of_a_replaced_credential() {
    let (alice, bob) = (User::new(), User::new());
    let (first, second, drops_first) = alice_signs_twice_and_replaces_the_first(&alice);
    let mut copy: Json = serde_json::from_str(&first).unwrap();
    copy["proof"] = json!([copy["proof"], { "type": "Junk" }]);
    let copy = format!("{copy}\n");
    let added = [&copy, &first, &second, &drops_first].map(|c| alice.json_lines(&["add"], c)[0]["added"].clone());
    assert_eq!(added, [true, false, true, true], "the copy is the atom's record");
    let mut owner = alice.targets(&["lens", "--topic", "sushi"]);
    owner.sort();
    assert_eq!(owner, [FIXED, TYPO], "the second credential keeps the atom for Alice");

    let dir = tempfile::tempdir().unwrap();
    alice.run(&["publish", "--out", dir.path().to_str().unwrap()], "");
    let atoms = fs::read_to_string(dir.path().join("atoms.ndjson")).unwrap();
    assert!(!atoms.contains("Junk"), "the copy is not shipped: {atoms}");
    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    bob.run(&["follow", dir.path().to_str().unwrap()], "");
    for args in [&["lens", "--topic", "sushi"][..], &["lens", "--topic", "sushi", "--signed-only"]] {
        let mut follower: Vec<String> = bob.targets(args).into_iter().filter(|t| t != &alice.did).collect();
        follower.sort();
        assert_eq!(follower, owner, "{args:?}");
    }
}

/// #355: when the record's own credential and the first other one are both
/// replaced, `publish` ships the atom's later live credential, not the
/// first other one.
#[test]
fn publish_ships_a_later_live_credential_when_the_first_two_are_replaced() {
    let alice = User::new();
    let atom = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9"], "");
    let [first, second, third] =
        ["01", "02", "03"].map(|day| alice.run(&["sign", "--created", &format!("2026-01-{day}T00:00:00Z")], &atom));
    let replacing = |target: &str, credential: &str| {
        let id = alice.run(&["id", "--credential"], credential);
        alice.run(&["atom", "-t", target, "-c", "sushi", "-v", "0.9", "--replaces", id.trim(), "--sign"], "")
    };
    let (drops_first, drops_second) = (replacing(FIXED, &first), replacing("https://sushi.example/2", &second));
    for credential in [&first, &second, &third, &drops_first, &drops_second] {
        assert_eq!(alice.json_lines(&["add"], credential)[0]["added"], true);
    }

    let dir = tempfile::tempdir().unwrap();
    alice.run(&["publish", "--out", dir.path().to_str().unwrap()], "");
    let shipped: Vec<Json> = fs::read_to_string(dir.path().join("atoms.ndjson"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .filter(|c: &Json| c["credentialSubject"]["id"] == TYPO)
        .collect();
    assert_eq!(shipped, [serde_json::from_str::<Json>(&third).unwrap()]);
}

/// #342: the store keeps at most 16 other credentials per atom; a later one
/// is not added, with one warning per atom per command.
#[test]
fn the_store_keeps_at_most_16_other_credentials_per_atom() {
    let (alice, bob) = (User::new(), User::new());
    let atom = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9"], "");
    let signings: String = (0..19)
        .map(|second| alice.run(&["sign", "--created", &format!("2026-01-01T00:00:{second:02}Z")], &atom))
        .collect();
    let add = |stdin: &str| {
        let out = bob.cmd().arg("add").write_stdin(stdin).assert().success().get_output().clone();
        let added: Vec<bool> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Json>(l).unwrap()["added"].as_bool().unwrap())
            .collect();
        (added, String::from_utf8(out.stderr).unwrap())
    };
    let (added, stderr) = add(&signings);
    assert_eq!(added, [[true; 17].as_slice(), &[false; 2]].concat());
    assert_eq!(stderr.matches("already has 16 other signed credentials").count(), 1, "{stderr}");
    assert_eq!(add(&signings).0, [false; 19]);
    assert_eq!(fs::read_to_string(bob.store()).unwrap().lines().count(), 17);
}

/// #354, item 1: a copy with a junk proof-set member stored before the
/// credential it copies (which is then not stored: same signature) is
/// withdrawn by a later `replaces` of that credential, in the author's own
/// store and a follower's.
#[test]
fn a_junk_copy_stored_first_is_withdrawn_by_a_replaces_of_the_original() {
    let alice = User::new();
    let (typo, fixed, copy) = a_junk_copy_of_a_withdrawn_rating(&alice);
    let added = [&copy, &typo, &fixed].map(|c| alice.json_lines(&["add"], c)[0]["added"].clone());
    assert_eq!(added, [true, false, true], "the copy is the atom's record");
    for args in [&["lens", "--topic", "sushi"][..], &["lens", "--topic", "sushi", "--signed-only"]] {
        assert_eq!(alice.targets(args), [FIXED], "{args:?}");
    }
    let bob = User::new();
    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    for c in [&copy, &typo, &fixed] {
        bob.run(&["add"], c);
    }
    assert_eq!(typo_in_lens(&bob), [false, false]);
}

/// #354, item 2: when a junk copy is stored before the author's own
/// credential, and the atom has no other signing, `publish` ships the
/// credential as the author signed it, not the copy; a follower holds it.
#[test]
fn publish_ships_the_credential_as_signed_when_a_junk_copy_came_first() {
    let (alice, bob) = (User::new(), User::new());
    let (typo, _, copy) = a_junk_copy_of_a_withdrawn_rating(&alice);
    let added = [&copy, &typo].map(|c| alice.json_lines(&["add"], c)[0]["added"].clone());
    assert_eq!(added, [true, false]);
    assert!(fs::read_to_string(alice.store()).unwrap().contains("Junk"), "the store holds the copy");

    let dir = tempfile::tempdir().unwrap();
    let published = &alice.json_lines(&["publish", "--out", dir.path().to_str().unwrap()], "")[0];
    assert_eq!(published["count"], 1, "{published}");
    let atoms = fs::read_to_string(dir.path().join("atoms.ndjson")).unwrap();
    assert!(!atoms.contains("Junk"), "the copy is not shipped: {atoms}");
    let shipped: Vec<Json> = atoms.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(shipped, [serde_json::from_str::<Json>(&typo).unwrap()], "the credential as signed");

    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    bob.run(&["follow", dir.path().to_str().unwrap()], "");
    assert!(bob.targets(&["lens", "--topic", "sushi", "--signed-only"]).contains(&TYPO.to_owned()));
}

/// #354: a credential its author signed with a larger proof set, then
/// replaced by that set's ID, is withdrawn for the author. Its issuer's
/// proof alone is not named by that `replaces`, so `publish` ships neither
/// form, and a follower's lens matches the author's.
#[test]
fn publish_ships_no_stripped_form_of_a_replaced_larger_proof_set() {
    let (alice, bob) = (User::new(), User::new());
    let pair = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
    let mut copy: Json = serde_json::from_str(&pair).unwrap();
    copy["proof"] = json!([copy["proof"], { "type": "Junk" }]);
    let pair = format!("{copy}\n");
    let pair_id = alice.run(&["id", "--credential"], &pair);
    let fixed =
        alice.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", pair_id.trim(), "--sign"], "");
    alice.run(&["add"], &format!("{pair}{fixed}"));
    assert_eq!(alice.targets(&["lens", "--topic", "sushi"]), [FIXED], "withdrawn for the author");

    let dir = tempfile::tempdir().unwrap();
    let published = &alice.json_lines(&["publish", "--out", dir.path().to_str().unwrap()], "")[0];
    assert_eq!(published["count"], 1, "{published}");
    let atoms = fs::read_to_string(dir.path().join("atoms.ndjson")).unwrap();
    assert!(!atoms.contains(TYPO), "the withdrawn rating is not shipped: {atoms}");

    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    bob.run(&["follow", dir.path().to_str().unwrap()], "");
    assert_eq!(typo_in_lens(&bob), [false, false]);
}

/// #354: Alice's store holds a junk copy `[P, Junk]` of her rating before
/// the rating itself (not stored: same signature), so `publish` ships the
/// rating as she signed it and Bob holds that. She then replaces it, by the
/// copy's ID (what `trust id --credential` gives for the copy she holds) or
/// by the rating's own, and publishes again. After Bob's next pull the
/// rating is withdrawn for him as for her: `trust atom --replaces` names
/// the form `publish` ships.
#[test]
fn a_replaces_by_a_held_copys_id_withdraws_the_rating_a_follower_holds() {
    for by_copy in [true, false] {
        let (alice, bob) = (User::new(), User::new());
        let typo = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
        let mut copy: Json = serde_json::from_str(&typo).unwrap();
        copy["proof"] = json!([copy["proof"], { "type": "Junk" }]);
        let copy = format!("{copy}\n");
        let added = [&copy, &typo].map(|c| alice.json_lines(&["add"], c)[0]["added"].clone());
        assert_eq!(added, [true, false], "the copy is the atom's record");

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().to_str().unwrap();
        alice.run(&["publish", "--out", out], "");
        bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
        bob.run(&["follow", out], "");
        assert!(bob.targets(&["lens", "--topic", "sushi", "--signed-only"]).contains(&TYPO.to_owned()));

        let named = alice.run(&["id", "--credential"], if by_copy { &copy } else { &typo });
        let replacing = alice
            .cmd()
            .args(["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", named.trim(), "--sign"])
            .assert()
            .success()
            .get_output()
            .clone();
        let stderr = String::from_utf8(replacing.stderr).unwrap();
        assert_eq!(stderr.contains("note: --replaces names"), by_copy, "{stderr}");
        let fixed = String::from_utf8(replacing.stdout).unwrap();
        let shipped_id = alice.run(&["id", "--credential"], &typo);
        let fixed_json: Json = serde_json::from_str(&fixed).unwrap();
        assert_eq!(
            fixed_json["credentialSubject"]["replaces"].as_str().map(|r| r.ends_with(shipped_id.trim())),
            Some(true),
            "names the rating as shipped: {fixed}"
        );
        alice.run(&["add"], &fixed);
        for args in [&["lens", "--topic", "sushi"][..], &["lens", "--topic", "sushi", "--signed-only"]] {
            assert_eq!(alice.targets(args), [FIXED], "by_copy {by_copy}, {args:?}");
        }

        alice.run(&["publish", "--out", out], "");
        bob.run(&["pull"], "");
        assert_eq!(typo_in_lens(&bob), [false, false], "by_copy {by_copy}");
    }
}

/// #354: a `replaces` an older tool wrote, naming a junk copy's ID, still
/// withdraws the rating a follower holds as signed, when the follower's
/// store skipped that copy (a line from before #341): the store notes the
/// copy's ID as naming the signature it holds.
#[test]
fn a_replaces_of_a_copy_the_store_skipped_withdraws_the_held_rating() {
    let (alice, bob) = (User::new(), User::new());
    let typo = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
    let mut copy: Json = serde_json::from_str(&typo).unwrap();
    copy["proof"] = json!([copy["proof"], { "type": "Junk" }]);
    let copy_id = alice.run(&["id", "--credential"], &format!("{copy}\n"));
    // Alice's store holds neither, so the copy's ID is named as it is.
    let fixed =
        alice.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", copy_id.trim(), "--sign"], "");

    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
    bob.run(&["add"], &format!("{typo}{fixed}"));
    assert_eq!(typo_in_lens(&bob), [true, true], "Bob never saw the copy");
    let held = fs::read_to_string(bob.store()).unwrap();
    let mut line: Json = serde_json::from_str(held.lines().find(|l| l.contains(TYPO)).unwrap()).unwrap();
    line["credential"] = copy;
    fs::write(bob.store(), format!("{held}{line}\n")).unwrap();
    assert_eq!(typo_in_lens(&bob), [false, false]);
}

/// Alice's typo rating `[P]`, a copy of it with a junk proof-set member
/// `[P, Junk]`, and the copy's credential ID.
fn a_rating_and_a_junk_copy(alice: &User) -> (String, String, String) {
    let typo = alice.run(&["atom", "-t", TYPO, "-c", "sushi", "-v", "0.9", "--sign"], "");
    let mut copy: Json = serde_json::from_str(&typo).unwrap();
    copy["proof"] = json!([copy["proof"], { "type": "Junk" }]);
    let copy = format!("{copy}\n");
    let copy_id = alice.run(&["id", "--credential"], &copy).trim().to_owned();
    (typo, copy, copy_id)
}

/// The lines of `user`'s copies file, next to their store (#354).
fn copy_notes(user: &User) -> Vec<String> {
    let path = user.home.path().join("atoms.ndjson.copies");
    fs::read_to_string(path).unwrap_or_default().lines().map(str::to_owned).collect()
}

/// Bob trusts Alice on sushi.
fn trusts_alice(bob: &User, alice: &User) {
    bob.run(&["add"], &bob.run(&["atom", "-t", &alice.did, "-c", "sushi", "-v", "1", "--sign"], ""));
}

/// #354: Alice's store holds her rating `[P]` and refuses a copy `[P, Junk]`
/// (or holds the copy and refuses `[P]`), each in its own command. A later
/// command's `trust atom --replaces` naming the copy's ID withdraws every
/// copy with that signature: at Alice, and at Bob after his next pull. The
/// refused copy is not written to the store; its ID is noted in the copies
/// file, once.
#[test]
fn a_replaces_naming_a_refused_copys_id_in_a_later_command_withdraws_the_rating() {
    for p_first in [true, false] {
        let (alice, bob) = (User::new(), User::new());
        let (typo, copy, copy_id) = a_rating_and_a_junk_copy(&alice);
        let order = if p_first { [&typo, &copy] } else { [&copy, &typo] };
        let added = order.map(|c| alice.json_lines(&["add"], c)[0]["added"].clone());
        assert_eq!(added, [true, false], "p_first {p_first}");
        let stored = fs::read_to_string(alice.store()).unwrap();
        assert_eq!((stored.lines().count(), stored.contains("Junk")), (1, !p_first), "p_first {p_first}");
        // Refused again: noted once.
        assert_eq!(alice.json_lines(&["add"], order[1])[0]["added"], false);
        assert_eq!(copy_notes(&alice).len(), usize::from(p_first), "p_first {p_first}: {:?}", copy_notes(&alice));

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().to_str().unwrap();
        alice.run(&["publish", "--out", out], "");
        trusts_alice(&bob, &alice);
        bob.run(&["follow", out], "");
        assert!(
            bob.targets(&["lens", "--topic", "sushi", "--signed-only"]).contains(&TYPO.to_owned()),
            "p_first {p_first}: Bob holds the rating"
        );

        let fixed = alice.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", &copy_id, "--sign"], "");
        alice.run(&["add"], &fixed);
        for args in [&["lens", "--topic", "sushi"][..], &["lens", "--topic", "sushi", "--signed-only"]] {
            assert_eq!(alice.targets(args), [FIXED], "p_first {p_first}, {args:?}");
        }
        alice.run(&["publish", "--out", out], "");
        bob.run(&["pull"], "");
        assert_eq!(typo_in_lens(&bob), [false, false], "p_first {p_first}");
    }
}

/// #354, the follower's store: Bob holds Alice's rating and refuses a junk
/// copy of it in one command (or holds the copy and refuses the rating).
/// A `replaces` naming the copy's ID, as an older tool writes it, reaches
/// him by a later pull and withdraws the rating he holds. Alice's own store
/// refused the copy in an earlier command, and withdraws it too.
#[test]
fn a_follower_that_refused_a_copy_withdraws_the_rating_a_later_pull_replaces_by_the_copys_id() {
    for p_first in [true, false] {
        let (alice, bob) = (User::new(), User::new());
        let (typo, copy, copy_id) = a_rating_and_a_junk_copy(&alice);
        // Signed while Alice's store holds neither, so the copy's ID is named as it is.
        let fixed = alice.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", &copy_id, "--sign"], "");
        let named: Json = serde_json::from_str(&fixed).unwrap();
        assert!(named["credentialSubject"]["replaces"].as_str().unwrap().ends_with(&copy_id), "{fixed}");
        alice.run(&["add"], &typo);
        assert_eq!(alice.json_lines(&["add"], &copy)[0]["added"], false);

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().to_str().unwrap();
        alice.run(&["publish", "--out", out], "");
        trusts_alice(&bob, &alice);
        if p_first {
            bob.run(&["follow", out], "");
            assert_eq!(bob.json_lines(&["add"], &copy)[0]["added"], false);
            assert_eq!(copy_notes(&bob).len(), 1, "{:?}", copy_notes(&bob));
        } else {
            assert_eq!(bob.json_lines(&["add"], &copy)[0]["added"], true);
            bob.run(&["follow", out], "");
        }
        assert!(
            bob.targets(&["lens", "--topic", "sushi", "--signed-only"]).contains(&TYPO.to_owned()),
            "p_first {p_first}: Bob holds the rating"
        );

        alice.run(&["add"], &fixed);
        for args in [&["lens", "--topic", "sushi"][..], &["lens", "--topic", "sushi", "--signed-only"]] {
            assert_eq!(alice.targets(args), [FIXED], "p_first {p_first}, {args:?}");
        }
        alice.run(&["publish", "--out", out], "");
        bob.run(&["pull"], "");
        assert_eq!(typo_in_lens(&bob), [false, false], "p_first {p_first}");
    }
}

/// #354, `Store::held_copy` from a skipped line: Alice's store holds her
/// rating and, from before #341, a line holding a junk copy of it (skipped
/// when read). `trust atom --replaces` naming the copy's ID names the
/// rating as `publish` ships it, so it is withdrawn at Alice and at Bob
/// after his next pull.
#[test]
fn a_replaces_of_a_skipped_copy_line_names_the_rating_as_shipped() {
    let (alice, bob) = (User::new(), User::new());
    let (typo, copy, copy_id) = a_rating_and_a_junk_copy(&alice);
    alice.run(&["add"], &typo);
    let held = fs::read_to_string(alice.store()).unwrap();
    let mut line: Json = serde_json::from_str(held.lines().next().unwrap()).unwrap();
    line["credential"] = serde_json::from_str(&copy).unwrap();
    fs::write(alice.store(), format!("{held}{line}\n")).unwrap();
    assert!(copy_notes(&alice).is_empty(), "a line in the store needs no note");

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().to_str().unwrap();
    alice.run(&["publish", "--out", out], "");
    trusts_alice(&bob, &alice);
    bob.run(&["follow", out], "");
    assert!(
        bob.targets(&["lens", "--topic", "sushi", "--signed-only"]).contains(&TYPO.to_owned()),
        "Bob holds the rating"
    );

    let replacing = alice
        .cmd()
        .args(["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", &copy_id, "--sign"])
        .assert()
        .success()
        .get_output()
        .clone();
    let stderr = String::from_utf8(replacing.stderr).unwrap();
    assert!(stderr.contains("note: --replaces names"), "{stderr}");
    let fixed = String::from_utf8(replacing.stdout).unwrap();
    let typo_id = alice.run(&["id", "--credential"], &typo);
    let named: Json = serde_json::from_str(&fixed).unwrap();
    assert!(named["credentialSubject"]["replaces"].as_str().unwrap().ends_with(typo_id.trim()), "{fixed}");
    alice.run(&["add"], &fixed);
    for args in [&["lens", "--topic", "sushi"][..], &["lens", "--topic", "sushi", "--signed-only"]] {
        assert_eq!(alice.targets(args), [FIXED], "{args:?}");
    }
    alice.run(&["publish", "--out", out], "");
    bob.run(&["pull"], "");
    assert_eq!(typo_in_lens(&bob), [false, false]);
}

/// #388: `trust lens` looks up each `replaces` ID once, however many stored
/// signed atoms name it, and every one of them still counts. Bob holds
/// Alice's rating and refused a junk copy of it, so the copy's ID names the
/// rating he holds. Mallory's atom naming that ID, stored first, cannot
/// withdraw Alice's rating; Alice's atom naming the same ID, stored after
/// it, does, with and without `--signed-only`.
#[test]
fn a_second_atom_naming_a_noted_copy_still_withdraws_the_held_rating() {
    let (alice, bob, mallory) = (User::new(), User::new(), User::new());
    let (typo, copy, copy_id) = a_rating_and_a_junk_copy(&alice);
    // Signed while Alice's store holds neither, so the copy's ID is named as it is.
    let fixed = alice.run(&["atom", "-t", FIXED, "-c", "sushi", "-v", "0.9", "--replaces", &copy_id, "--sign"], "");
    let theirs = mallory.run(
        &["atom", "-t", "https://other.example", "-c", "sushi", "-v", "0.1", "--replaces", &copy_id, "--sign"],
        "",
    );
    for credential in [&fixed, &theirs] {
        let named: Json = serde_json::from_str(credential).unwrap();
        assert!(named["credentialSubject"]["replaces"].as_str().unwrap().ends_with(&copy_id), "{credential}");
    }

    trusts_alice(&bob, &alice);
    bob.run(&["add"], &typo);
    assert_eq!(bob.json_lines(&["add"], &copy)[0]["added"], false);
    assert_eq!(copy_notes(&bob).len(), 1, "{:?}", copy_notes(&bob));
    bob.run(&["add"], &theirs);
    let held = |user: &User| {
        [&["lens", "--topic", "sushi"][..], &["lens", "--topic", "sushi", "--signed-only"]]
            .map(|args| user.targets(args).contains(&TYPO.to_owned()))
    };
    assert_eq!(held(&bob), [true, true], "Mallory cannot withdraw Alice's rating");

    bob.run(&["add"], &fixed);
    assert_eq!(typo_in_lens(&bob), [false, false], "Alice's later atom naming the same copy withdraws it");
}
