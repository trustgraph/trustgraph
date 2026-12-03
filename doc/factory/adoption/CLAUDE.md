# trustgraph-rust-cli: notes for agents

The Trust Graph monorepo: one pure Rust core (`trustgraph-core`) with thin
wrappers: the `trust` CLI, a WebAssembly package and a native Node module.
Read `README.md`, `doc/architecture.md` and the roadmap in `doc/plan/README.md`.

## Build and test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
scripts/check-core-purity.sh          # trustgraph-core does no I/O
```

The same gate lives in `.factory/stop-gate`. MSRV is 1.85 (CI tests it).
WebAssembly and Node builds: see `.github/workflows/ci.yml`.

## Crate map

- `crates/trustgraph-core`: protocol logic. **No I/O** (no files, network,
  clock; randomness only behind the `random` feature). Atoms, values,
  canonical JSON (RFC 8785), content IDs, keys, credentials (VC 2.0 +
  `eddsa-jcs-2022`), graph/lens, and the shared JSON `api`.
- `crates/trustgraph-cli`: the `trust` binary. clap parsing, stdin/stdout,
  the keystore and the local store. All I/O lives here.
- `crates/trustgraph-wasm`, `crates/trustgraph-node`: thin bindings over
  `trustgraph_core::api`. Never re-implement protocol logic in them.

## Rules

- **Standards over invention.** DIDs, VC 2.0, Data Integrity, JCS, multihash.
  Check the project skills in `.claude/skills/` (`standards-map` first)
  before designing a format.
- **Unix pipes.** JSON/NDJSON in and out, one item per line; data on stdout,
  messages on stderr; `--pretty` for humans.
- **Signing code is human-gated.** `credential.rs`, `keys.rs`,
  `canonical.rs`, `id.rs`, test vectors and `schema/` are frozen for agents
  (`.factory/frozen-paths`). Propose changes there in the PR; a human makes
  them.
- **Tests are append-only** for agents: add tests, never weaken them.
- Lints are strict (`clippy::pedantic`, `missing_docs`, `unwrap_used`
  warnings, `unsafe_code` forbidden). Write docs for every public item.

## Factory

This repo is worked on by the [factory](https://github.com/harlantwood/factory).
Maintainers start a run by labeling an issue `factory:go`; the factory posts a
plan; `factory:plan-approved` starts the build; a human merges. See
`CONTRIBUTING-AI.md`.
