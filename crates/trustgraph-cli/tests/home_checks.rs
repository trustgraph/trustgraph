//! End-to-end tests of the trust home's checks on Unix: a file with another
//! hard link (#415), a link at a stray next key or an update key file (S-5,
//! S-6), a file or directory others can write (#417), and a home under a
//! directory others can change (#405).

#![cfg(unix)]
#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use assert_cmd::Command;
use tempfile::TempDir;

/// A trust home at `<root>/<sub>/home`, the root a private temporary
/// directory.
struct Env {
    root: TempDir,
    home: PathBuf,
}

impl Env {
    fn new() -> Self {
        Self::under("")
    }

    fn under(sub: &str) -> Self {
        let root = common::tempdir().unwrap();
        let home = root.path().join(sub).join("home");
        common::create_dir_all(&home).unwrap();
        Self { root, home }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::cargo_bin("trust").unwrap();
        cmd.env("TRUST_HOME", &self.home).env_remove("TRUST_KEY").env_remove("TRUST_OFFLINE").args(args);
        cmd
    }

    fn run(&self, args: &[&str], stdin: &str) -> String {
        String::from_utf8(self.cmd(args).write_stdin(stdin).assert().success().get_output().stdout.clone()).unwrap()
    }

    /// Runs `args`, which must fail saying `says`.
    fn fails(&self, args: &[&str], stdin: &str, says: &str) {
        let err = self.cmd(args).write_stdin(stdin).assert().failure().get_output().stderr.clone();
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains(says), "{args:?}: {err}");
    }

    fn file(&self, name: &str) -> PathBuf {
        self.home.join(name)
    }

    /// Moves the home's `name` out of the home and hard-links it back, as
    /// another user's link to a file of the caller's would be. Returns the
    /// file outside and its bytes.
    fn hard_link(&self, name: &str) -> (PathBuf, Vec<u8>) {
        let outside = self.root.path().join(name.replace('/', "-"));
        fs::rename(self.file(name), &outside).unwrap();
        fs::hard_link(&outside, self.file(name)).unwrap();
        let bytes = fs::read(&outside).unwrap();
        (outside, bytes)
    }

    fn chmod(&self, name: &str, mode: u32) {
        fs::set_permissions(self.root.path().join(name), fs::Permissions::from_mode(mode)).unwrap();
    }

    /// A signed credential for `target`, by the default key.
    fn signed(&self, target: &str) -> String {
        self.run(&["sign"], &self.run(&["atom", "-t", target, "-v", "0.8", "--no-timestamp"], ""))
    }
}

/// #415: a hard link in the home (the store, contacts, a key file) is
/// refused, read or written, and the file it links to is left as it was.
#[test]
fn a_hard_link_in_the_home_is_refused_and_its_file_left_as_it_was() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    env.run(&["add"], &env.signed("https://a.example"));
    env.run(&["contact", "add", "alice", "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"], "");
    let second = env.signed("https://b.example");
    let atom = env.run(&["atom", "-t", "https://c.example", "-v", "1"], "");

    let (outside, bytes) = env.hard_link("atoms.ndjson");
    env.fails(&["query"], "", "hard links");
    env.fails(&["add"], &second, "hard links");
    assert_eq!(fs::read(&outside).unwrap(), bytes, "nothing appended");

    let (outside, bytes) = env.hard_link("contacts.json");
    env.fails(&["contact", "list"], "", "hard links");
    env.fails(&["contact", "add", "bob", "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"], "", "hard links");
    assert_eq!(fs::read(&outside).unwrap(), bytes);

    let (outside, bytes) = env.hard_link("keys/default.json");
    env.fails(&["sign"], &atom, "hard links");
    let list = env.cmd(&["key", "list"]).assert().success().get_output().stderr.clone();
    let list = String::from_utf8(list).unwrap();
    assert!(list.contains("skipped key `default`") && list.contains("hard links"), "{list}");
    assert_eq!(fs::read(&outside).unwrap(), bytes);
}

/// #443: a directory at `keys/NAME.json` (two or more links, as every
/// directory has) is refused by `key list` as not a regular file, not
/// skipped as a file with another hard link.
#[test]
fn key_list_refuses_a_directory_at_a_key_file_as_not_a_regular_file() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    common::create_dir(env.file("keys/other.json")).unwrap();
    let err = env.cmd(&["key", "list"]).assert().failure().get_output().stderr.clone();
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains("other.json: it is not a regular file") && !err.contains("hard links"), "{err}");
}

/// #443: `key new` makes a `keys/` that others can write private, and
/// warns, naming it and its old mode; one others can only read or enter is
/// made private without a word.
#[test]
fn key_new_warns_when_it_makes_a_keys_directory_others_can_write_private() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let mode = || fs::metadata(env.file("keys")).unwrap().permissions().mode() & 0o7777;
    let key_new = |name: &str| {
        let err = env.cmd(&["key", "new", name]).assert().success().get_output().stderr.clone();
        String::from_utf8(err).unwrap()
    };

    env.chmod("home/keys", 0o777);
    let err = key_new("other");
    let keys = env.file("keys");
    assert!(err.contains(&format!("warning: {} was group- or world-writable (mode 0777)", keys.display())), "{err}");
    assert_eq!(mode(), 0o700);
    env.run(&["key", "list"], "");

    env.chmod("home/keys", 0o755);
    let err = key_new("third");
    assert!(!err.contains("writable"), "{err}");
    assert_eq!(mode(), 0o700);

    env.chmod("home/keys", 0o770);
    let err = key_new("fourth");
    assert!(err.contains("was group- or world-writable (mode 0770)"), "{err}");
    assert_eq!(mode(), 0o700);
}

/// S-5: a symbolic link at a stray `dids/NAME.next.key.json` is refused by
/// `did webvh create --force`, not followed and copied aside.
#[test]
fn a_symbolic_link_at_a_stray_next_key_is_refused() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    env.run(&["key", "new", "other"], "");
    common::create_dir_all(env.file("dids")).unwrap();
    symlink(env.file("keys/other.json"), env.file("dids/default.next.key.json")).unwrap();
    let log = env.file("did.jsonl");
    let create = ["did", "webvh", "create", "--domain", "example.com", "--force", "-o", log.to_str().unwrap()];
    env.fails(&create, "", "symbolic link");
    assert!(fs::symlink_metadata(env.file("dids/default.next.key.json")).unwrap().file_type().is_symlink());
    assert!(!env.file("dids/default.replaced-1.next.key.json").exists(), "nothing copied aside");
    assert!(!log.exists());
}

/// S-6: a dangling link at `keys/NAME.json`, where a did:webvh log names the
/// key, refuses `key new --force` as a key file that does not load.
#[test]
fn a_dangling_link_at_an_update_key_refuses_key_new_force() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    let log = env.file("did.jsonl");
    env.run(&["did", "webvh", "create", "--domain", "example.com", "-o", log.to_str().unwrap()], "");
    fs::remove_file(env.file("keys/default.json")).unwrap();
    symlink(env.file("keys/gone.json"), env.file("keys/default.json")).unwrap();
    env.fails(&["key", "new", "--force"], "", "keys/default.json did not load");
    assert!(fs::symlink_metadata(env.file("keys/default.json")).unwrap().file_type().is_symlink(), "left as it was");
}

/// #417: a home file, the home itself, or `cache/`, that others can write
/// is refused (the cache with a warning, as it is not used).
#[test]
fn home_files_and_directories_others_can_write_are_refused() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    env.run(&["contact", "add", "alice", "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"], "");
    env.chmod("home/contacts.json", 0o664);
    env.fails(&["contact", "list"], "", "chmod go-w");
    env.chmod("home/contacts.json", 0o644);
    env.run(&["contact", "list"], "");

    let log = env.file("did.jsonl");
    let log = log.to_str().unwrap();
    let created = env.run(&["did", "webvh", "create", "--domain", "example.com", "-o", log], "");
    let did = serde_json::from_str::<serde_json::Value>(&created).unwrap()["did"].as_str().unwrap().to_owned();
    env.run(&["--offline", "did", "resolve", &did, "--log", log], "");
    env.run(&["--offline", "did", "resolve", &did], "");
    env.chmod("home/cache", 0o777);
    let out = env.cmd(&["--offline", "did", "resolve", &did]).output().unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("not using the cached copy") && err.contains("group- or world-writable"), "{err}");
    env.chmod("home/cache", 0o755);

    env.chmod("home", 0o770);
    env.fails(&["key", "list"], "", "chmod go-w");
    env.chmod("home", 0o1777);
    env.fails(&["key", "list"], "", "chmod go-w");
}

/// #405: a home under a directory others can write, or a home not made
/// yet there, is refused; under a sticky one (such as `/tmp`) it is used.
#[test]
fn a_home_under_a_directory_others_can_change_is_refused() {
    let env = Env::under("shared");
    env.run(&["key", "new"], "");
    env.chmod("shared", 0o777);
    env.fails(&["key", "list"], "", "could rename or replace the home");
    fs::remove_dir_all(&env.home).unwrap();
    env.fails(&["key", "list"], "", "could rename or replace the home");
    env.chmod("shared", 0o1777);
    env.run(&["key", "new"], "");
    env.run(&["key", "list"], "");
}

impl Env {
    /// [`Env::cmd`] with a umask of `002`, as on a system that gives each
    /// user a group of their own (Ubuntu, Fedora).
    fn cmd_umask_002(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new("sh");
        cmd.env("TRUST_HOME", &self.home)
            .env_remove("TRUST_KEY")
            .env_remove("TRUST_OFFLINE")
            .args(["-c", "umask 002 && exec \"$0\" \"$@\"", env!("CARGO_BIN_EXE_trust")])
            .args(args);
        cmd
    }
}

/// With a umask of `002`, the files `trust` itself writes in the home pass
/// its own checks (#417): `following.json` after `follow`, and a DID cache
/// entry after `did resolve --log`.
#[test]
fn files_trust_writes_pass_its_own_checks_with_a_umask_of_002() {
    let alice = Env::new();
    alice.run(&["key", "new"], "");
    alice.run(&["add"], &alice.signed("https://sushi.example"));
    let site = alice.root.path().join("site");
    let site = site.to_str().unwrap();
    alice.run(&["publish", "--out", site], "");

    let bob = Env::new();
    let ok = |args: &[&str]| {
        let output = bob.cmd_umask_002(args).assert().success().get_output().stdout.clone();
        String::from_utf8(output).unwrap()
    };
    ok(&["key", "new"]);
    ok(&["follow", "--no-pull", site]);
    assert_eq!(fs::metadata(bob.file("following.json")).unwrap().permissions().mode() & 0o022, 0);
    ok(&["following"]);
    ok(&["pull"]);

    let log = bob.root.path().join("did.jsonl");
    let log = log.to_str().unwrap();
    let created = ok(&["did", "webvh", "create", "--domain", "example.com", "-o", log]);
    let did = serde_json::from_str::<serde_json::Value>(&created).unwrap()["did"].as_str().unwrap().to_owned();
    ok(&["--offline", "did", "resolve", &did, "--log", log]);
    ok(&["--offline", "did", "resolve", &did]);
}

/// #405: a home reached through a symbolic link is checked on its real
/// path too: here the link's own directory is fine, but the directory it
/// leads into is world-writable.
#[test]
fn a_home_through_a_link_into_a_directory_others_can_write_is_refused() {
    let env = Env::under("open");
    let link = env.root.path().join("link");
    symlink(env.root.path().join("open"), &link).unwrap();
    let via_link = |args: &[&str]| {
        let mut cmd = env.cmd(args);
        cmd.env("TRUST_HOME", link.join("home"));
        cmd
    };
    via_link(&["key", "new"]).assert().success();
    env.chmod("open", 0o777);
    let err = via_link(&["key", "list"]).assert().failure().get_output().stderr.clone();
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains("open is world-writable, and not sticky"), "{err}");
}

/// #405: a group-writable directory above the home, owned by the caller
/// (a umask of `002` makes one), passes; a world-writable one that is not
/// sticky is refused.
#[test]
fn a_home_under_a_group_writable_directory_of_the_callers_is_used() {
    let env = Env::under("mine");
    env.chmod("mine", 0o775);
    env.run(&["key", "new"], "");
    env.run(&["key", "list"], "");
    env.chmod("mine", 0o777);
    env.fails(&["key", "list"], "", "mine is world-writable, and not sticky");
}

/// #433: with a umask of `002`, the three other files `trust` writes in the
/// home are written with no group or world write bit, so they pass its
/// own checks: `contacts.json` after `contact add`, an identity record
/// (`dids/NAME.json`) after `did webvh create`, and the store's copies file
/// (`atoms.ndjson.copies`) after the store refuses a copy of a credential
/// it holds (#354).
#[test]
fn contacts_identity_records_and_the_copies_file_are_not_group_writable_with_a_umask_of_002() {
    let env = Env::new();
    let ok = |args: &[&str], stdin: &str| {
        let output = env.cmd_umask_002(args).write_stdin(stdin).assert().success().get_output().stdout.clone();
        String::from_utf8(output).unwrap()
    };
    ok(&["key", "new"], "");
    ok(&["contact", "add", "alice", "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"], "");

    let signed = env.signed("https://sushi.example");
    let mut copy: serde_json::Value = serde_json::from_str(&signed).unwrap();
    copy["proof"] = serde_json::json!([copy["proof"], { "type": "Junk" }]);
    ok(&["add"], &signed);
    ok(&["add"], &format!("{copy}\n"));

    let log = env.root.path().join("did.jsonl");
    ok(&["did", "webvh", "create", "--domain", "example.com", "-o", log.to_str().unwrap()], "");

    for name in ["contacts.json", "dids/default.json", "atoms.ndjson.copies"] {
        let mode = fs::metadata(env.file(name)).unwrap().permissions().mode();
        assert_eq!(mode & 0o022, 0, "{name} is {mode:o}");
    }
    ok(&["contact", "list"], "");
    ok(&["query"], "");
}

/// #434: the hard-link refusal of a key file names the temporary file a
/// `write_new` crash can leave beside it; that of `contacts.json` or the
/// store, which no `write_new` writes, does not.
#[test]
fn only_a_key_files_hard_link_refusal_names_a_leftover_temporary_file() {
    let env = Env::new();
    env.run(&["key", "new"], "");
    env.run(&["add"], &env.signed("https://a.example"));
    env.run(&["contact", "add", "alice", "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"], "");
    let atom = env.run(&["atom", "-t", "https://c.example", "-v", "1"], "");
    let stderr = |args: &[&str], stdin: &str| {
        let err = env.cmd(args).write_stdin(stdin).assert().failure().get_output().stderr.clone();
        String::from_utf8(err).unwrap()
    };

    env.hard_link("contacts.json");
    let err = stderr(&["contact", "list"], "");
    assert!(err.contains("hard links") && !err.contains("*.tmp"), "{err}");
    env.hard_link("atoms.ndjson");
    let err = stderr(&["query"], "");
    assert!(err.contains("hard links") && !err.contains("*.tmp"), "{err}");

    env.hard_link("keys/default.json");
    let err = stderr(&["sign"], &atom);
    assert!(err.contains("if a `.default.json.*.tmp` file is beside it"), "{err}");
    let list = env.cmd(&["key", "list"]).assert().success().get_output().stderr.clone();
    let list = String::from_utf8(list).unwrap();
    assert!(list.contains("skipped key `default`") && list.contains("`.default.json.*.tmp`"), "{list}");
}

/// #462: a command that makes the home itself (here `contact add`) through
/// a dangling symbolic link fails naming the link, not with the bare
/// "File exists" of the system call; nothing is made through the link.
#[test]
fn contact_add_through_a_dangling_link_names_the_link() {
    let env = Env::new();
    let link = env.root.path().join("link");
    let nowhere = env.root.path().join("nowhere");
    symlink(&nowhere, &link).unwrap();
    let env = Env { home: link.join("home"), root: env.root };
    let alice = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
    let says = format!(
        "cannot make a directory at {}: it is a symbolic link to {}, which does not exist",
        link.display(),
        nowhere.display()
    );
    env.fails(&["contact", "add", "alice", alice], "", &says);
    assert!(!nowhere.exists(), "nothing is made through the link");
}
