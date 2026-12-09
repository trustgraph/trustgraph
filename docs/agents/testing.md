# Testing

Every test command and rule. CI (`.github/workflows/ci.yml`) is the reference:
a local check mirrors a CI step.

## Which command

| suite | command | tree | CI check |
| :--- | :--- | :--- | :--- |
| format | `cargo fmt --all --check` | all Rust | `lint` |
| lint | `cargo clippy --workspace --all-targets --locked` (also on Rust 1.85: `cargo +1.85 clippy ...`) | all Rust | `lint`, `msrv` |
| core alone | `cargo clippy -p trustgraph-core --all-targets --locked` | `crates/trustgraph-core` | `lint` |
| rustdoc | `cargo doc --workspace --no-deps --locked` | all Rust | `lint` |
| rustdoc, core alone | `cargo doc -p trustgraph-core --no-deps --locked` (default features: the workspace run enables `random` and hides links to `random`-only items) | `crates/trustgraph-core` | `lint` |
| core purity | `scripts/check-core-purity.sh` | `crates/trustgraph-core` | `lint` |
| shell | `shellcheck install.sh scripts/*.sh scripts/test/*.sh` | `install.sh`, `scripts/` | `lint` |
| CI check names | `scripts/check-ci-checks.sh` (`coverage` is informational, so not in the list) | `.github/workflows/ci.yml` job names, `AOS_CI_CHECKS_DEFAULT` | `lint` |
| CI check names script | `scripts/test/test_check_ci_checks.sh` (fixture tests: exit codes, trailing comments, renamed jobs, job, `name:`, `strategy:` and matrix shapes it does not read, GitHub's ` (v1, v2)` matrix suffix, a required name with a space, unquoted matrix values GitHub's YAML 1.2 core schema reads as numbers, booleans or null (YAML 1.1-only forms such as `yes`, `off`, `1_000` pass as text) or that start with a YAML indicator, column-0 lines in `jobs:`, CRLF) | `scripts/check-ci-checks.sh` | `lint` |
| action pins | `scripts/check-action-pins.sh` (parses each workflow as YAML with Ruby's stdlib Psych, `scripts/check-action-pins.rb`; every `uses` value names a 40-hex commit SHA; local `./` actions excepted) | `.github/workflows/*.yml` and `*.yaml` | `lint` |
| action pins script | `scripts/test/test_check_action_pins.sh` (fixture tests: exit codes, pinned and unpinned spellings, `uses` keys and values in any YAML spelling (flow mappings, quoted and escaped keys, explicit `?` keys, aliases, merge keys), an alias to a re-defined anchor, block-scalar text, quoted values over lines, YAML syntax errors, a `uses` value or key that is not a string, an alias to no anchor, an anchor, alias or tag name libyaml ends where YAML 1.2 reads on, `docker://` and `$/` refs, a CR, NEL, LS or PS inside a line, a NUL byte, a UTF-16 or UTF-32 byte-order mark, bytes that are not UTF-8, a UTF-8 byte-order mark after the file's start, more than one document, nesting too deep, no `ruby`, no Psych) | `scripts/check-action-pins.sh`, `scripts/check-action-pins.rb` | `lint` |
| Rust tests | `cargo test --workspace --locked` | `crates/*/tests`, `crates/*/src` unit tests, doctests | `test-<os>`, `msrv` |
| one crate | `cargo test -p trustgraph-core --locked` (or `-p trustgraph-cli`) | that crate | — |
| one test file | `cargo test -p trustgraph-core --test vectors` | that file | — |
| licenses | `cargo deny check` | `Cargo.lock`, `deny.toml` | `deny` |
| WebAssembly | `scripts/build-wasm-package.sh`, then `node tests/js/smoke.mjs target/npm/trustgraph-wasm/node/trustgraph_wasm.cjs` | `crates/trustgraph-wasm`, `tests/js/` | `wasm` |
| JS interop | `node tests/js/interop.mjs <build>` | `tests/js/interop.mjs` | `wasm`, `node-<os>` |
| types | `pnpm run typecheck` | `bindings/`, `tests/js/types.ts` | `wasm` |
| wasm package types | `pnpm run typecheck:wasm` (after the WebAssembly build): links the built package into `tests/js/node_modules` and resolves it through its `exports` map, as a bundler (`init`, `initSync` and the shared API) and as Node `nodenext` and `node16` (`require` and `import`: the shared API, no `initSync`; `node16` catches CommonJS types read as ESM, TS1479, and also loads the web type entry `trustgraph-wasm.d.ts` by relative path, so an extensionless relative import in it fails, TS2834) | `bindings/trustgraph-wasm.d.ts`, the `types` conditions of `crates/trustgraph-wasm/package.json`'s `exports`, `tests/js/types-wasm*`, `tests/js/link-wasm-package.mjs` | `wasm` |
| export parity | `node tests/js/exports.mjs <build>…` (after a build): each build's exports match `bindings/trustgraph.d.ts`, and `tests/js/types.ts` calls every function | `bindings/trustgraph.d.ts`, `tests/js/types.ts`, the bindings' exports | `wasm` (both builds), `node-<os>` |
| native addon | `pnpm install --frozen-lockfile && pnpm run build:node && pnpm run test:node` | `crates/trustgraph-node` | `node-<os>` |
| native package | `node tests/js/pack.mjs` (after the native addon build): `npm pack`, install the tarball in a scratch project, check its files and that its exports match `bindings/trustgraph.d.ts`, run the smoke test | `crates/trustgraph-node/package.json`, `crates/trustgraph-node/index.js`, `tests/js/pack.mjs` | `npm` (`Native …` jobs on macOS and Windows) |
| wasm package files | `node tests/js/pack-wasm.mjs` (after the WebAssembly build): `npm pack --dry-run` the built package and check it ships every file its `types` and `exports` name, and every type file those import or re-export by relative path (`trustgraph-wasm.d.ts` re-exports `./trustgraph.js`, so `trustgraph.d.ts`) | `bindings/trustgraph-wasm.d.ts`, `crates/trustgraph-wasm/package.json`, `scripts/build-wasm-package.sh`, `tests/js/pack-wasm.mjs` | `npm` (`Package @trustgraph/trustgraph-wasm`) |
| provenance scripts | `sh docs/factory/provenance/scripts/test/test_provenance.sh` (set `TRUST_BIN`) | `docs/factory/provenance/` | — |
| pr-* skills | `uv run --no-project --with pytest python -m pytest .agents/skills/pr-*/tests` | `.agents/skills/` | — |

The action pins rows need `ruby` 2.6 or newer on `PATH`, with its stdlib Psych (libyaml):
macOS's `/usr/bin/ruby` and GitHub's Ubuntu runners have it, so CI's `lint` job needs no setup step.

The JS suites need Node 22.20+, 24.12+ or 25+ (root `package.json` `engines`; `docs/DEVELOPMENT.md`, "Node versions":
mise runs the newest installed 22.x from `.tool-versions`, CI runs the latest LTS from
`.nvmrc` and the smoke tests on the floor release in `.node-floor`) and pnpm (`packageManager` in
`package.json`); the WebAssembly build needs the `wasm32-unknown-unknown`
target and the `wasm-bindgen` CLI at the version in `Cargo.lock`.
When a version manager provides pnpm, a shell that has not activated it
(an agent's non-interactive shell, say) does not find `pnpm`.
Run it through the manager instead, e.g. `mise exec -- pnpm install --frozen-lockfile`.

## Running a suite

- Run from the worktree root. Cargo picks its own job count; do not pass
  `-j` unless the machine is shared with another build.
- `cargo test` prints `test result:` per binary; a failure prints the test's
  name and panic. Re-run one test with `cargo test -p <crate> <name>`.
- To watch a long run, run it in the background with output to a scratch
  file (see Scratchpad) and read its tail.

## Checks before a push

Before each push, run the narrowest checks that cover the change. CI's `env`
sets `RUSTFLAGS="-D warnings"` and `RUSTDOCFLAGS="-D warnings"`, so a
warning fails the `lint` check; pass the same flags locally:

1. Always: `cargo fmt --all --check` and
   `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets --locked`.
2. Rust code changed: `cargo test` for each crate you touched, and
   `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked`.
3. `trustgraph-core` changed: also
   `RUSTFLAGS="-D warnings" cargo clippy -p trustgraph-core --all-targets --locked`
   (the core alone, default features: the workspace run unifies features and
   hides what the core's own build warns about),
   `RUSTDOCFLAGS="-D warnings" cargo doc -p trustgraph-core --no-deps --locked`
   (the same for its docs), `scripts/check-core-purity.sh`,
   and `cargo test -p trustgraph-cli` (the CLI's end-to-end tests use the core).
4. Bindings, `bindings/` or `tests/js/` changed: the WebAssembly or native
   addon row above, and the export parity row on that build.
5. Shell scripts changed: `shellcheck`.
6. `.github/workflows/ci.yml` or `.aos-pr-skills.env` changed:
   `scripts/check-ci-checks.sh`. `scripts/check-ci-checks.sh` changed: also
   `scripts/test/test_check_ci_checks.sh`.
7. `.github/workflows/` changed: `scripts/check-action-pins.sh`.
   `scripts/check-action-pins.sh` or `scripts/check-action-pins.rb` changed:
   also `scripts/test/test_check_action_pins.sh`.
8. Docs only: nothing.

## Full suite and merge gates

The full suite is the CI run: every check in `AOS_CI_CHECKS_DEFAULT`
(`.aos-pr-skills.env`). The merger starts it with the `ci-signoff` label.
`coverage` is informational and not required.

`ci.yml` never runs on a label event, so no other label replaces those
checks' results (#48). The `ci-signoff` label runs `ci-signoff.yml`, which
starts `ci.yml` by `workflow_dispatch` on the PR's head branch. That run's
checks are on the head commit's check runs
(`gh api repos/<repo>/commits/<sha>/check-runs`), which the merge gate reads;
`gh pr checks` does not list them.

**Cancelled checks.** Since #121, `ci.yml` has a concurrency group: a new
`pull_request` run on a PR cancels that PR's older run that is still in
progress. A `workflow_dispatch` run never cancels another. So a head can show
a `cancelled` check beside a newer run of the same job. A cancelled run was
stopped and gave no verdict on the code; it is not a red. Read the newest run
of each check:

- `aos-status.sh` (the per-check loop under "the CI checks") takes, for each
  check, the non-skipped run that started last. A cancelled run that has a
  newer run beside it does not count: the check reads that newer run's
  conclusion. When the cancelled run is the newest, the check reads
  `CANCELLED`, and READY refuses with `ci check <check> CANCELLED`.
- `pr-merge-land.sh` waits on CI with `ci_wait_green`
  (`lib/merge-ci-wait.sh`), which reads that same `ci=` verdict. Its
  `*CANCELLED*` arm never reopens the PR: it removes and re-adds the
  `ci-signoff` label once, and a cancellation that still stands after that
  ends the run with INSTRUMENT.

There are no owner gates (`--gate`) and no owner-only CI labels.

## Reporting a run

- Quote the command, the sha it ran on, and the `test result:` lines (or the
  CI check names and their conclusions). Never paste a whole log.
- For a red CI run: `gh run view <run> --log-failed | tail -60`, then name
  the failing test or step. Steps named `Suite: …` tested the code; any other
  failed step is setup.

## Test tiers

- Pure protocol logic: a unit test in the core module, or an integration test
  in `crates/trustgraph-core/tests/`.
- Properties: `crates/trustgraph-core/tests/properties.rs` (proptest).
- Format and interop: golden files in `test-vectors/` are checked by
  `crates/trustgraph-core/tests/vectors.rs`, byte for byte and against the
  `schema/v1/` JSON Schemas; changing a golden file is a protocol change
  (`AGENTS.md`).
- CLI behavior: `crates/trustgraph-cli/tests/cli.rs` (assert_cmd, with the
  `Env` helper for an isolated `TRUST_HOME`).
- JS surface: `tests/js/smoke.mjs` (both JS builds), `tests/js/interop.mjs`.
  A new binding function: declare it in `bindings/trustgraph.d.ts` and call it
  in `tests/js/types.ts`, or `tests/js/exports.mjs` fails.

## Coverage

- A new test must fail without the change: run it once on the base, or break
  the code by hand, and say so in the PR.
- Coverage: `cargo llvm-cov --workspace --exclude trustgraph-wasm --exclude trustgraph-node`.
- Mutation testing: `cargo mutants` (config template in
  `.agents/skills/trust-cli-conventions/templates/mutants.toml`). Optional;
  zero missed mutants is the target for `trustgraph-core`.

## Move and rename PRs

Show the test count is unchanged: run `cargo test --workspace --locked -- --list 2>/dev/null | grep -c ': test$'`
on the base and on the head, and quote both numbers.

## Scratchpad

Seats write scratch files under the worktree's `tmp/` (gitignored), named
`<seat-signature-id>-<purpose>.<ext>`, for example `imp-a1-test.log`. Never
write scratch files elsewhere in the tree.

## Test economy

- Per push: "Checks before a push", nothing wider.
- Each PR's test plan (the coordinator writes it in the PR body):

| review class | P0 | P1 / P2 / none |
| :--- | :--- | :--- |
| docs | none | none |
| standard | checks before a push, plus `cargo test --workspace --locked` on the final head | checks before a push |
| security | `cargo test --workspace --locked` and the JS suites on the final head | same |
| performance | the touched crate's tests, plus `node tests/js/bench.mjs` before and after | same |

CI at landing runs the full suite in every case.
