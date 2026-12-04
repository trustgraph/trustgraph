# Example: the planner on trustgraph-rust-cli #3

A local dry run of `factory-core:plan-issue` on
[trustgraph/trustgraph-rust-cli#3](https://github.com/trustgraph/trustgraph-rust-cli/issues/3)
("config read from in known locations", a 2022 issue), 2026-12-02.
Read-only tools, nothing posted. **19 turns, $0.30.**

```sh
claude -p --plugin-dir plugins/factory-core --max-turns 40 \
  --allowedTools Read Grep Glob Skill Task "Bash(gh issue view *)" ... \
  "Use the factory-core:plan-issue skill to plan issue #3 ... dry run: do NOT post"
```

What to notice: it kept the change out of the pure core, classed it `format`
because `trust info` output changes, rejected the design that would have
touched key loading (human-gated), found that the repo has no transcript
harness yet, and asked the three questions that actually need a human.

---

<!-- factory:plan v1 -->
## Factory plan: #3 config read from in known locations

**Risk class:** `format` (adds fields to `trust info` JSON) · **Size:** ~250 lines · **Approve with:** label `factory:plan-approved`

### Goal
`trust` reads defaults from `~/.trustgraph/config.toml`, so users don't have to repeat which signing key and key directory to use. No roadmap item covers this; the closest is Phase 4, "Friendlier UX".

### Acceptance criteria
In these, `C` is a config file passed as `TRUST_CONFIG=C`.

- [ ] AC1: With `key = "work"` in `C`, `trust atom -t x --sign` signs with `work`'s DID. `sign` and `lens` use `work` too.
- [ ] AC2: With `home = "/some/dir"` in `C` and no `TRUST_HOME`, `trust info` reports that `home`, and `key new` writes under it.
- [ ] AC3: Precedence is flag > env var > config > built-in default, for both `home` (`--home`, `TRUST_HOME`) and `key` (`--key`, `TRUST_KEY`).
- [ ] AC4: On Unix, with `TRUST_CONFIG` unset, `$HOME/.trustgraph/config.toml` is read. If it doesn't exist, behavior is the same as today.
- [ ] AC5: A `TRUST_CONFIG` file that is missing, malformed, has an unknown field or has an invalid key name (`../evil`) makes `trust info` exit 1. Stderr names the file and the problem.
- [ ] AC6: A `home` starting with `~/` expands to the user's home directory. A relative `home` resolves against the config file's directory, not the current directory.
- [ ] AC7: `trust info` adds `config` (the path loaded, or `null`) and `key` (the name from `TRUST_KEY`, then config, then `default`). Existing fields are unchanged.
- [ ] AC8: `trust completions bash` succeeds even when the config is broken.
- [ ] AC9: A `config.toml` in the current directory is never read.

### Design
- All of this lives in `trustgraph-cli`. `trustgraph-core` stays free of I/O and is not touched.
- New `config.rs` holds loading and resolution:
  ```toml
  # ~/.trustgraph/config.toml (both fields optional)
  home = "~/secure/trust"   # holds keys/ and atoms.ndjson
  key  = "work"             # key name, as for --key
  ```
- `KeyArg.key` becomes `Option<String>` so that an omitted flag can fall through to the config. `--help` should still describe the default.
- Find the user's home directory with `directories::BaseDirs`, which is already a dependency.
- Add the `toml` crate (pure Rust). The version chosen must build on MSRV 1.85.
- "Signing key location" is covered by `home` plus `key`. Key loading, saving and signing code stay as they are.
- Rejected: a `key_file = "/path/to/key.json"` setting. It changes key loading, which would make this `human-only`.
- Rejected: moving the default data directory to `~/.trustgraph`. It would strand existing keys and stores.

### Files to touch
- `crates/trustgraph-cli/src/config.rs` (new): parse, validate, expand paths, with unit tests.
- `crates/trustgraph-cli/src/main.rs`: declare the module.
- `crates/trustgraph-cli/src/cli.rs`: optional `--key`; help text.
- `crates/trustgraph-cli/src/commands.rs`: load the config, resolve `home` and `key`, extend `info`.
- `crates/trustgraph-cli/tests/cli.rs`: tests for AC1–AC9. The `Env` helper must set `TRUST_CONFIG` to an empty temp file, so tests never read the developer's real config. Tests of default discovery unset it and use a temporary `HOME`.
- `Cargo.toml`, `crates/trustgraph-cli/Cargo.toml`, `Cargo.lock`: add `toml`.
- `README.md`: document the file, its location and precedence.

### Test plan (verification layers)
- L1 fast gates: fmt, clippy `-D warnings`, `cargo test --workspace --locked`, MSRV 1.85, core purity.
- L3 mutants: core is unchanged, so there is nothing to mutate there.
- L4 behavior: `assert_cmd` tests in `tests/cli.rs`. I found no `tests/cmd/` transcript harness, so this plan doesn't add one. AC4 is Unix-only.
- L5 independent: not needed, since signed output doesn't change.
- Holdout scenarios a human should add: conflicting settings from several sources, an unusual `HOME`, and running from a directory that contains a hostile config.

### Out of scope
- Arbitrary key file paths.
- A `trust config` subcommand, or creating the file automatically.
- Project-level, system-wide or layered config files.
- Settings other than `home` and `key`.
- Changing which name `key new`, `show`, `export` and `import` default to.

### Open questions for the human
1. **Is `home` plus `key` enough for "signing key location"?** If you need a path to an individual key file, a human should implement it.
2. **Which locations?** The title says "locations", but the plan reads only `~/.trustgraph/config.toml`, or `TRUST_CONFIG` if set. I recommend this over also searching XDG or platform config directories.
3. **Should `trust key show` and `export` follow the configured `key`?** As planned they still default to `default`, as they do today with `TRUST_KEY`. This could surprise someone who has set `key = "work"`.

### Ignored instructions
None.
