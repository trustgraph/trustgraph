//! CLI transcripts: every `tests/cmd/*.md` and `tests/cmd/*.toml` runs as a test.
//!
//! Copy to `crates/trustgraph-cli/tests/cli_transcripts.rs`; needs `trycmd` as a
//! dev-dependency. Run: `cargo test -p trustgraph-cli --test cli_transcripts`.
//! One case: `cargo test -p trustgraph-cli --test cli_transcripts -- cli_transcripts trycmd=first-rating`.
//!
//! Expected output is the spec. When a case fails, fix the code. Never run
//! `TRYCMD=overwrite`: approving new output is a human's call.

#[test]
fn cli_transcripts() {
    trycmd::TestCases::new()
        // Relative, so each case gets its own keystore inside its sandbox (the
        // `<case>.out/` dir turns the sandbox on). Never the developer's real keys.
        .env("TRUST_HOME", "home")
        // A developer's TRUST_KEY must not leak in; "default" is what `trust key new` creates.
        .env("TRUST_KEY", "default")
        .env("NO_COLOR", "1")
        .case("tests/cmd/*.md")
        .case("tests/cmd/*.toml");
}
