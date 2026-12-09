//! Every leaf subcommand of `trust` has an end-to-end test.
//!
//! This walks the clap command tree and compares its leaves (commands with
//! no subcommands of their own) with `COVERED`, which names the test that
//! runs each one. A new subcommand fails this test until it gets a test of
//! its own and a line here.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

// `trust` is a binary crate with no library target, so take the command
// definitions straight from its source.
#[allow(dead_code)]
#[path = "../src/cli.rs"]
mod cli;

use std::collections::BTreeSet;

use clap::CommandFactory;

/// Each leaf subcommand, and the test (`tests/FILE.rs`, function) that runs it.
const COVERED: &[(&str, &str)] = &[
    ("key new", "cli.rs key_lifecycle"),
    ("key list", "cli.rs key_lifecycle"),
    ("key show", "cli.rs key_lifecycle"),
    ("key export", "cli.rs key_lifecycle"),
    ("key import", "cli.rs key_lifecycle"),
    ("rate", "cli.rs rate_signs_and_stores_from_flags"),
    ("atom", "cli.rs atom_creation"),
    ("sign", "cli.rs sign_verify_pipeline"),
    ("verify", "cli.rs sign_verify_pipeline"),
    ("id", "cli.rs ids_are_stable_across_formats"),
    ("convert", "cli.rs convert_formats"),
    ("add", "cli.rs store_and_query"),
    ("query", "cli.rs store_and_query"),
    ("lens", "cli.rs lens_and_rollups"),
    ("did forget", "did.rs did_forget_drops_a_cached_log_the_honest_one_does_not_extend"),
    ("did resolve", "did.rs resolve_other_dids"),
    ("did show", "did.rs did_webvh_identity_signs_and_verifies_over_https"),
    ("did web create", "did.rs did_web_identity"),
    ("did webvh create", "did.rs did_webvh_identity_signs_and_verifies_over_https"),
    ("did webvh rotate", "did.rs did_webvh_key_rotation_with_pre_rotation"),
    ("contact add", "cli.rs contacts_stand_in_for_dids"),
    ("contact list", "cli.rs contacts_stand_in_for_dids"),
    ("contact rm", "cli.rs contacts_stand_in_for_dids"),
    ("publish", "feeds.rs publish_writes_a_verifiable_feed_of_your_own_signed_atoms"),
    ("follow", "feeds.rs follow_pull_and_unfollow_a_local_feed"),
    ("unfollow", "feeds.rs follow_pull_and_unfollow_a_local_feed"),
    ("following", "feeds.rs follow_pull_and_unfollow_a_local_feed"),
    ("pull", "feeds.rs follow_pull_and_unfollow_a_local_feed"),
    ("info", "cli.rs info_and_completions"),
    ("completions", "cli.rs info_and_completions"),
];

/// Collects the full names (`did webvh rotate`) of `cmd`'s leaf subcommands.
fn leaves(cmd: &clap::Command, prefix: &str, out: &mut BTreeSet<String>) {
    for sub in cmd.get_subcommands() {
        // clap's generated `help` subcommand is clap's to test, not ours.
        if sub.get_name() == "help" {
            continue;
        }
        let name = if prefix.is_empty() { sub.get_name().to_owned() } else { format!("{prefix} {}", sub.get_name()) };
        if sub.has_subcommands() {
            leaves(sub, &name, out);
        } else {
            out.insert(name);
        }
    }
}

#[test]
fn every_leaf_subcommand_has_a_test() {
    let mut cmd = cli::Cli::command();
    cmd.build();
    let mut actual = BTreeSet::new();
    leaves(&cmd, "", &mut actual);
    let listed: BTreeSet<String> = COVERED.iter().map(|(leaf, _)| (*leaf).to_owned()).collect();
    assert_eq!(listed.len(), COVERED.len(), "a leaf is listed twice in COVERED");

    let missing: Vec<_> = actual.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "subcommands with no end-to-end test: {missing:?}. Add a test that runs each one \
         (in crates/trustgraph-cli/tests/, the file for its area), then add the leaf and \
         that test's name to COVERED in tests/coverage.rs"
    );

    let stale: Vec<_> = listed.difference(&actual).collect();
    assert!(stale.is_empty(), "COVERED lists subcommands that no longer exist: {stale:?}. Remove them");
}
