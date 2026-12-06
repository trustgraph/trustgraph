# Review policy

This file says how deep the repo reviews each PR. The review owner reads it at Stage 1. A rule here replaces the
skill's default. A section that says "None: skip this step." keeps the skill's default.

## Review classes

Take the highest class any changed file puts the PR in:

1. **security:** `crates/trustgraph-core/src/{credential,keys,canonical,id,jose,context,feed}.rs`,
   `crates/trustgraph-core/src/did/`; `crates/trustgraph-cli/src/{did,http,resolver,feeds,home}.rs` (DIDs, HTTPS,
   feeds, the keystore); `install.sh`;
   `.github/workflows/`; `scripts/npm-publish.sh`; `deny.toml`; dependency changes (`Cargo.toml`, `Cargo.lock`,
   `package.json`, `pnpm-lock.yaml`); `schema/`; `test-vectors/`.
2. **performance:** `crates/trustgraph-core/src/graph.rs` and the lens code; `tests/js/bench.mjs`.
3. **docs:** every file is Markdown outside `.agents/` (`docs/DEVELOPMENT.md`, "Docs-only PRs").
4. **standard:** everything else.

## Review depth

| class | P0 / P1 | P2 / none |
| :--- | :--- | :--- |
| docs | sign off, no rounds | sign off, no rounds |
| standard | 1 round; a fresh read after a fix commit | 1 round |
| performance | 1 round, plus the benchmark numbers before and after in the PR | same |
| security | 2 rounds, the second a cold read | 2 rounds, the second a cold read |

## Review speed

A round gets one reader per area when the PR touches more than one of: the core, the CLI, the bindings, CI and
release files.

## Arc security round

When a lane's arc lands any security-class PR, the coordinator runs one security round over everything the arc
landed, before the lane settles.
