//! UX conventions (clig.dev plus the `trust` CLI's own), checked for every
//! command in clap's tree. A new subcommand is covered automatically: there
//! is nothing to opt into, and nothing to opt out of.
//!
//! Copy to `crates/trustgraph-cli/tests/ux_conventions.rs`. Uses only existing
//! dev-dependencies (`assert_cmd`, `tempfile`). Rule IDs (U1…) match the clig-ux
//! checklist. Run: `cargo test -p trustgraph-cli --test ux_conventions`.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

// The CLI is a binary crate, so include its clap definition directly.
#[allow(dead_code, unreachable_pub)]
#[path = "../src/cli.rs"]
mod cli;

use assert_cmd::Command as Bin;
use clap::{Command, CommandFactory};

/// Value-taking flags with these words in their name would put a secret in
/// shell history and `ps`. Secrets come from stdin or a `--*-file` instead.
const SECRET_WORDS: &[&str] = &["secret", "password", "passphrase", "token", "private", "mnemonic", "seed"];

/// Every command with its path from the root (`[]`, `["key"]`, `["key", "new"]`, …).
fn commands() -> Vec<(Vec<String>, Command)> {
    fn walk(cmd: &Command, path: &[String], out: &mut Vec<(Vec<String>, Command)>) {
        out.push((path.to_vec(), cmd.clone()));
        for sub in cmd.get_subcommands().filter(|s| s.get_name() != "help") {
            let mut p = path.to_vec();
            p.push(sub.get_name().to_owned());
            walk(sub, &p, out);
        }
    }
    let mut root = cli::Cli::command();
    root.build(); // propagate global args, add --help/--version
    let mut out = Vec::new();
    walk(&root, &[], &mut out);
    out
}

fn name(path: &[String]) -> String {
    if path.is_empty() { "trust".into() } else { format!("trust {}", path.join(" ")) }
}

fn is_kebab(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn trust(home: &tempfile::TempDir) -> Bin {
    let mut cmd = Bin::cargo_bin("trust").unwrap();
    cmd.env("TRUST_HOME", home.path()).env("NO_COLOR", "1").env_remove("TRUST_KEY");
    cmd
}

/// clap's own consistency checks (duplicate shorts, bad defaults, conflicts).
#[test]
fn clap_definition_is_valid() {
    cli::Cli::command().debug_assert();
}

/// U7, U8: `trust --version` works and root help ends with examples.
#[test]
fn root_has_version_and_examples() {
    let root = cli::Cli::command();
    assert!(root.get_version().is_some(), "trust --version must work");
    let after = root.get_after_help().map(ToString::to_string).unwrap_or_default();
    assert!(after.contains("Examples:"), "root --help must end with examples");
}

/// U5 about, U6 arg help, U11 long kebab-case flags, U13 no secrets in flags,
/// U14 FILE args document `-`, U23 kebab-case command names.
#[test]
fn every_command_is_documented_and_named_consistently() {
    let mut problems = Vec::new();
    for (path, cmd) in commands() {
        let at = name(&path);
        if !is_kebab(cmd.get_name()) {
            problems.push(format!("{at}: command name is not kebab-case"));
        }
        match cmd.get_about().map(ToString::to_string) {
            None => problems.push(format!("{at}: no about (one-line help)")),
            Some(about) if about.trim_end().ends_with('.') => {
                problems.push(format!("{at}: about ends with a period: {about:?}"));
            }
            Some(_) => {}
        }
        for arg in cmd.get_arguments() {
            let id = arg.get_id().as_str();
            let help = arg.get_help().or(arg.get_long_help()).map(ToString::to_string);
            if help.is_none() {
                problems.push(format!("{at}: argument `{id}` has no help"));
            }
            if arg.is_positional() {
                // Input files follow the Unix convention: `-` (or nothing) means stdin.
                let file = arg.get_value_names().is_some_and(|v| v.iter().any(|n| n == "FILE"));
                if file && !help.as_deref().unwrap_or_default().contains('-') {
                    problems.push(format!("{at}: FILE argument `{id}` must say that `-` reads stdin"));
                }
                continue;
            }
            match arg.get_long() {
                None => problems.push(format!("{at}: flag `{id}` has no long form")),
                Some(long) if !is_kebab(long) => problems.push(format!("{at}: --{long} is not kebab-case")),
                Some(_) => {}
            }
            let takes_value = arg.get_num_args().is_some_and(|n| n.takes_values());
            let long = arg.get_long().unwrap_or(id).to_ascii_lowercase();
            if takes_value && !long.ends_with("-file") && SECRET_WORDS.iter().any(|w| long.contains(w)) {
                problems.push(format!("{at}: --{long} takes a secret as a flag value; read it from stdin or a file"));
            }
        }
    }
    assert!(problems.is_empty(), "UX convention violations:\n  {}", problems.join("\n  "));
}

/// U8 help on stdout with exit 0, U18 no ANSI escapes without a TTY.
#[test]
fn help_goes_to_stdout_and_exits_zero() {
    let home = tempfile::tempdir().unwrap();
    for (path, _) in commands() {
        for flag in ["--help", "-h"] {
            let out = trust(&home).args(&path).arg(flag).output().unwrap();
            let at = format!("{} {flag}", name(&path));
            assert_eq!(out.status.code(), Some(0), "{at}: exit code");
            assert!(!out.stdout.is_empty(), "{at}: help must go to stdout");
            assert!(out.stderr.is_empty(), "{at}: nothing on stderr");
            assert!(!out.stdout.contains(&0x1b), "{at}: ANSI escapes with NO_COLOR and no TTY");
        }
    }
}

/// U3 usage errors exit 2, U4 stdout stays clean.
#[test]
fn usage_errors_exit_2_with_nothing_on_stdout() {
    let home = tempfile::tempdir().unwrap();
    for (path, _) in commands() {
        let out = trust(&home).args(&path).arg("--no-such-flag").output().unwrap();
        let at = name(&path);
        assert_eq!(out.status.code(), Some(2), "{at} --no-such-flag: clap usage errors exit 2");
        assert!(out.stdout.is_empty(), "{at}: stdout must stay clean for pipes");
        assert!(String::from_utf8_lossy(&out.stderr).contains("Usage:"), "{at}: stderr shows usage");
    }
}

/// U2 one `error:` line, no panics; U3 non-zero exit; U4 empty stdout.
#[test]
fn bad_input_fails_cleanly() {
    // Commands that read JSON: empty or broken input fails with a message on
    // stderr, and leaves stdout empty (no half-written NDJSON in a pipe).
    let home = tempfile::tempdir().unwrap();
    for (path, cmd) in commands() {
        let reads_input =
            cmd.get_positionals().any(|a| a.get_value_names().is_some_and(|v| v.iter().any(|n| n == "FILE")));
        if !reads_input {
            continue;
        }
        for stdin in ["", "{\"source\":", "not json\n"] {
            let out = trust(&home).args(&path).arg("-").write_stdin(stdin).output().unwrap();
            let at = format!("{} - <<< {stdin:?}", name(&path));
            assert!(!out.status.success(), "{at}: must fail");
            assert!(
                out.stdout.is_empty(),
                "{at}: stdout must be empty, got {:?}",
                String::from_utf8_lossy(&out.stdout)
            );
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.starts_with("error: "), "{at}: stderr should start with `error: `, got {err:?}");
            assert!(!err.contains("panicked"), "{at}: panicked");
        }
    }
}
