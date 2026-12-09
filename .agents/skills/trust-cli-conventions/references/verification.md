# trust: verification specifics (complements the factory's rust-verify)

Layer numbers match the factory's `rust-verify` skill.

## L0

```sh
BASE=$(git merge-base origin/main HEAD)   # the default branch is main
```

## L1 fast gates: what trust's CI runs

`.github/workflows/ci.yml` runs with `RUSTFLAGS=-D warnings`:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked
cargo clippy -p trustgraph-core --all-targets --locked   # core alone: no `random` feature
cargo nextest run --workspace --locked && cargo test --workspace --doc --locked
cargo doc --workspace --no-deps --locked                 # RUSTDOCFLAGS=-D warnings
cargo doc -p trustgraph-core --no-deps --locked          # core alone: no `random` feature
scripts/check-core-purity.sh                             # core does no I/O
cargo deny check                                         # if deny.toml exists
cargo machete                                            # unused deps
```

With the factory's script:
`FAST_GATES_SOLO=trustgraph-core FAST_GATES_SCRIPTS=scripts/check-core-purity.sh bash <rust-verify>/scripts/fast-gates.sh`.

| Symptom | Cause in trust | Do |
|---|---|---|
| `cargo fmt --check` diff | `rustfmt.toml`: width 120, `use_small_heuristics = "Max"` | `cargo fmt --all` |
| core-alone clippy fails, workspace passes | Code in `trustgraph-core` relies on the `random` feature | Gate it with `#[cfg(feature = "random")]` like `src/random.rs` |
| `check-core-purity.sh` fails | `std::fs`, `std::env`, `SystemTime`, `Timestamp::now`, `getrandom` … in `crates/trustgraph-core/src` | Move I/O to `trustgraph-cli`; pass data, seeds and timestamps into the core |
| `check-core-purity.sh`: "depends on `libc`" on an arm64 Mac only | Known false positive: `cargo tree` resolves for the host, and `sha2 → cpufeatures` pulls `libc` on aarch64. CI (x86_64 Linux) passes | Record it as a local SKIP. Don't change the core or the script (the script is an oracle) |
| MSRV job fails (1.85) | Used a newer std API or syntax | Use an older equivalent. Raising MSRV is a human decision |

## L2 oracle paths

`crates/*/tests/**`, `tests/**` (JS), inline `#[cfg(test)] mod tests` in
`crates/*/src/*.rs`, `crates/trustgraph-core/tests/properties.proptest-regressions`,
the W3C vectors inline in `crates/trustgraph-core/src/credential.rs` (to be
vendored under `tests/vectors/` with `SHA256SUMS`), `.github/`, `clippy.toml`,
`rustfmt.toml`, and `scripts/check-core-purity.sh`.

Fixture-ID pattern for L2 step 5 (test answers copied into `src/`):

```sh
git diff -U0 "$BASE" -- 'crates/*/src/*' | grep -E '^\+.*"(did:key:z6Mk|z6Mk|Qm)[1-9A-HJ-NP-Za-km-z]{20,}'
```

## L3 gate

- `crates/trustgraph-core/**`: zero lines in `missed.txt` (hard).
- `crates/trustgraph-cli/**`: warn-only for now. Kill the cheap ones anyway.
- `crates/trustgraph-node/**`, `crates/trustgraph-wasm/**`: excluded (tested
  from JS). See `../templates/mutants.toml`.
- Killing tests: core in that file's `mod tests` (e.g. `credential.rs`) or a
  proptest in `crates/trustgraph-core/tests/properties.rs`; CLI in
  `crates/trustgraph-cli/tests/cli.rs` with the `Env` helper.

## L4

```sh
cargo test -p trustgraph-cli --test cli                # assert_cmd end-to-end tests
cargo test -p trustgraph-cli --test cli_transcripts    # trycmd tests/cmd/*.md (once adopted)
cargo test -p trustgraph-cli --test ux_conventions     # clap-tree clig.dev rules (once adopted)
cargo test -p trustgraph-core --test properties        # proptest invariants
```

Exact-score assertions to copy: `cli.rs::lens_and_rollups`
(`score == 0.8`, `confidence == 0.5`).

## L5 independent verification

- The JS bindings: `node tests/js/smoke.mjs crates/trustgraph-node/index.js`
  (after `pnpm run build:node`) and the wasm builds, as in CI.
- Cross-implementation VC checks: `node tests/js/conformance.mjs` once
  adopted (the `conformance-vc` project skill). trust signs and Digital
  Bazaar verifies, then the reverse, plus tamper cases.

| Failure | Meaning | Do |
|---|---|---|
| `smoke.mjs` fails on one build only | Binding drift (wasm vs napi) | Fix the wrapper crate; protocol logic stays in the core |
| Digital Bazaar rejects a trust credential | trust's output isn't standard (JCS, proof config, `@context`), or the JS harness can't load a context | See `conformance-vc`. Never loosen `verify`, never edit the tamper list |
| trust accepts a tampered credential | A verification hole: security bug | Stop and flag it to a human. Signing and verification code is human-only |
