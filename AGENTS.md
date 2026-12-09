# AGENTS.md

The Trust Graph monorepo: one pure Rust core (`trustgraph-core`) with thin
wrappers: the `trust` CLI, a WebAssembly package and a native Node module.
Product docs: `README.md`, `docs/architecture.md`, `docs/protocol.md` and the
roadmap in `docs/plan/README.md`.

**Read order:** this file, the machine's local notes (`CLAUDE.local.md`, if
present), `docs/DEVELOPMENT.md`, then your skill. Under T3, every session that
opens or merges a PR also reads `.agents/skills/pr-protocol/references/harness.md`.

## Crate map

- `crates/trustgraph-core`: protocol logic. **No I/O** (no files, network,
  clock; randomness only behind the `random` feature;
  `scripts/check-core-purity.sh` enforces it). Atoms, values, canonical JSON
  (RFC 8785), content IDs, keys, credentials (VC 2.0 + `eddsa-jcs-2022`),
  DIDs, feeds, exports, graph and lens, and the shared JSON `api`.
- `crates/trustgraph-cli`: the `trust` binary. clap parsing, stdin/stdout,
  the keystore, the local store, HTTPS. All I/O lives here.
- `crates/trustgraph-wasm`, `crates/trustgraph-node`: thin bindings over
  `trustgraph_core::api`. Never re-implement protocol logic in them.
- `bindings/trustgraph.d.ts`: the TypeScript types both JS packages share.
- `schema/`, `test-vectors/`: the published v1 format. `docs/`: product docs.

## Build and test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked
cargo test --workspace --locked
scripts/check-core-purity.sh
```

The full list, and which command runs which suite: `docs/agents/testing.md`.
MSRV is 1.85. Lints are strict (`clippy::pedantic`, `missing_docs`,
`unwrap_used`; `unsafe_code` forbidden); CI treats warnings as errors.

## Rules every role follows

- **Standards over invention.** DIDs, VC 2.0, Data Integrity, JCS,
  multiformats. Check the project skills in `.agents/skills/` (`standards-map`
  first) before designing a format.
- **Unix pipes.** JSON/NDJSON in and out, one item per line; data on stdout,
  messages on stderr; `--pretty` for humans.
- **Signing code is human-gated.** Never change
  `crates/trustgraph-core/src/{credential,keys,canonical,id}.rs`,
  `test-vectors/` or `schema/v1/context.jsonld` to make a test pass. A PR that
  needs a change there says so in its body and carries the `owner-action`
  label; the owner makes or approves that change.
- **The v1 data format is locked** (`docs/protocol.md`). A change to signed
  bytes, IDs or the context is a protocol change: `design-wanted`, never a
  routine PR.
- **Tests are append-only** for agents: add tests, never weaken or delete one
  to go green.
- **Public items get docs.** Update `README.md` and `docs/` in the same PR as
  a user-visible change.
- **Windows is experimental.** Keep it building and green in CI; do not claim
  more in docs.

## Councils

A design council (pr-director, `references/seats.md`, "Designs") uses two
members: `opus` and `sonnet` at high effort. No other models are configured.

## The PR fleet

The pr-* skills in `.agents/skills/` (installed from `harlantwood/pr-skills`;
see `.aos-pr-skills.lock`) take issues through draft PR, review and merge.
Repo facts are in `.aos-pr-skills.env`, `docs/DEVELOPMENT.md` and
`docs/agents/`. The fleet's base branch is `next` until it merges into
`main` (`docs/DEVELOPMENT.md`, "Branches").
