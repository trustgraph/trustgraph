---
name: trust-cli-conventions
description: "Project facts for the `trust` CLI (trustgraph-rust-cli) that complement the factory's rust-cli skills (rust-verify, clig-ux, ux-judge, dogfood-cli, mutants-triage, trycmd-transcript): crate names and roles, the `master` default branch, signing-code paths never to touch, the CI commands to mirror, env vars for isolated runs, known UX exceptions such as `-v` = `--value`, domain terms, personas, and example transcripts. Use whenever one of those skills runs in this repo, or when verifying, testing, dogfooding or UX-reviewing a change to trust."
---

# trust-cli-conventions

The factory's `rust-cli` plugin holds generic craft for any clap CLI. This
skill supplies what it leaves to the project. Where the two differ, this
skill wins for this repo.

## Repo facts

- Binary: `trust`. Default branch: **`master`**
  (`BASE=$(git merge-base origin/master HEAD)`).
- Crates (`crates/`):
  - `trustgraph-core`: pure protocol library, no I/O (checked by
    `scripts/check-core-purity.sh`). Must build alone with default features
    (no `random`). **Hard** mutant gate: zero missed.
  - `trustgraph-cli`: the `trust` binary, binary-only; the clap tree is
    `src/cli.rs` (imports only `trustgraph_core`, clap and jiff, no `crate::`
    paths). End-to-end tests in `tests/cli.rs` with the `Env` helper.
    Mutants warn-only.
  - `trustgraph-wasm`, `trustgraph-node`: thin JS bindings, tested from
    `tests/js/smoke.mjs`; excluded from mutants.
- **Human-only, never edit to make a test pass:**
  `crates/trustgraph-core/src/{credential,keys,canonical,id}.rs` (signing,
  keys, canonicalization, IDs). Signing or verify problems go straight to a
  human.
- MSRV 1.85. `rustfmt.toml`: width 120. Workspace lints: clippy `all` +
  `pedantic`, warnings are errors in CI.

## Knobs for the factory scripts

```sh
# rust-verify/scripts/fast-gates.sh
export FAST_GATES_SOLO=trustgraph-core FAST_GATES_SCRIPTS=scripts/check-core-purity.sh
# dogfood-cli/scripts/rec.sh, and any isolated run
export REC_BIN=trust REC_HOME_VAR=TRUST_HOME REC_UNSET=TRUST_KEY
```

On an arm64 Mac, `check-core-purity.sh` reports `libc` via
`sha2 → cpufeatures`: a host-only false positive (CI is x86_64 Linux).
Record it as SKIPPED.

## UX conventions (for clig-ux and ux-judge)

- JSON in, JSON out, one item per line; global `--pretty`; `--version`
  prints `trust X.Y.Z`.
- **Known exception (U12):** in `trust atom`, `-v` means `--value`. Accepted
  while there is no `--verbose`. Never add `-v` elsewhere, or for verbosity.
- Secrets (U13): `key import` reads stdin; `key export` is the only explicit
  secret output; key files are `0600`.
- Env (U16): `--key` beats `TRUST_KEY`, `--home` beats `TRUST_HOME`.
- Pipelines the README promises (U19): `atom --sign | add`,
  `lens --rollup | sign | add`, `query --full | jq`.
- Terms (U23): atom, credential, lens, store, rollup.
- Open findings: `trust add` stores items before a forged one, then exits 1
  (U4/U22 FAIL); `query --full` output is rejected by `trust add` (U19).
  Full status per rule: [references/ux-status.md](references/ux-status.md).

Pass the exception and terms to `ux-judge` along with the transcripts.

## More detail

- [references/verification.md](references/verification.md): per-layer
  commands, oracle paths, L1 symptoms, L3 gate, L5 (JS smoke, VC
  conformance via the `conformance-vc` skill).
- [references/transcripts.md](references/transcripts.md): trycmd setup,
  wildcards for DIDs / `Qm…` IDs / proofValue, gotchas, dogfooding.
- [references/personas.md](references/personas.md): five Trust Graph personas.
- [references/mutants-examples.md](references/mutants-examples.md): worked
  mutant triage on trust code.
- [templates/](templates/): the trust versions of `cli_transcripts.rs`,
  `ux_conventions.rs`, `mutants.toml`, and the `cmd/` cases
  (`first-rating`, `verify-tampered`). All were checked against
  trustgraph-rust-cli `6c824a0` with trycmd 1.2.1 (`mutants.toml` was not run).
