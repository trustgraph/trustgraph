# How to evaluate a new standard for Trust Graph

Use this when a standard, spec revision or crate is not on the standards map, or
when its status may have changed. The output is a **learning entry proposing a
map change**, never a direct edit to the map.

## 1. Gather facts (cite every one)

| Question | Where to look | Record |
|---|---|---|
| Who publishes it? | W3C TR page, DIF specs registry, ToIP/LFDT, IETF datatracker, OIDF, NIPs repo, atproto.com | Body + working group |
| Maturity and date | W3C: WD → CR → PR → **Rec**; IETF: I-D → RFC (Proposed Standard); DIF: Draft → Ratified; ToIP: Implementers Draft → Approved; Nostr: `draft` / `optional` markers | Exact status + date of latest snapshot |
| Canonical URL | The dated version, not just the editor's draft | URL |
| Is it moving? | Charter target dates vs reality (slips are common: BBS slipped from 2025-02-28 to 2027-04-01) | Next milestone |
| Rust implementation | crates.io API: version, `updated_at`, total and 90-day downloads, license; GitHub: last push, stars, maintainer org | One table row |
| License compatibility | `trust` is Apache-2.0 | Apache-2.0/MIT/BSD: fine. MPL-2.0, EUPL-1.2: optional feature only. GPL/AGPL: no |
| Interop evidence | Test suite / implementation report, number of independent implementations, live deployments | Links |

Note gaps explicitly ("not verified") rather than filling them from memory.

## 2. Score fit (each 0–2)

| Criterion | 0 | 1 | 2 |
|---|---|---|---|
| **Mission fit**: peer, agent-centric trust ratings | Enterprise issuer/wallet flows | Adjacent (transport, identity) | Claims/ratings/identity for agents |
| **Crypto alignment** | New signature or canonicalization model | Different but bridgeable (secp256k1 key + link atom) | Uses eddsa-jcs-2022 / Ed25519 / JCS / multihash |
| **Core purity** | Requires I/O or async in `trustgraph-core` | Pure data mapping in core + I/O in CLI | Pure data mapping only |
| **Maturity** | Unstable draft, no implementations | Draft with deployments, or CR | Rec / RFC / Ratified / Approved |
| **Rust health** | No crate or stale crate (>18 months), bad license | Young crate or optional-only license | Maintained, Apache/MIT, used widely |
| **Users reached** | Hypothetical | One ecosystem | Live consumers today |
| **Cost** (inverted) | L+, new server role | M | S, no new dependency |

Rough guide: **≥10** → candidate for "Do now/Next"; **6–9** → "Later" or behind a
cargo feature; **≤5** or any hard blocker → "Skip (with reason)".

## 3. Hard blockers (any one means Skip for now)

- Forces `trustgraph-core` to do I/O (network, files, clock, randomness outside the
  `random` feature). Resolution, fetching and transports belong in `trustgraph-cli`.
- Replaces or forks the signing model for Trust Atoms (adding an *export* format is
  fine; changing what `trust sign` emits is a human decision).
- Requires a copyleft dependency in the default build.
- Requires a server role the CLI does not have (OAuth issuer, wallet, labeler
  websocket) with no offline/static alternative.

## 4. Decide the shape

- **Command surface:** which existing subcommand it extends (`convert`, `verify`,
  `key`, `add`, `lens`) vs a new one. Check `crates/trustgraph-cli/src/cli.rs` for
  collisions (e.g. `trust id` already means content IDs).
- **Cargo feature name** if it adds a dependency (`webvh`, `interop`, `tsp`, `nostr`).
- **Verification layer** that will prove it (L4 transcripts, L5 cross-implementation,
  vendored vectors).
- **Risk class:** anything that signs, verifies or changes signed bytes is
  **signing code: human-gated**.

## 5. Write the learning entry

```markdown
## Proposal: <standard> → <Do now | Next | Later | Skip>
- Evidence: <status, date, canonical URL>; <crate, version, license, last publish>
- Score: mission 2, crypto 1, purity 2, maturity 1, rust 2, users 1, cost 1 = 10
- Blockers: none | <which>
- Proposed map row: | # | Standard | Status | Commands | Crate | Effort | Verdict |
- Proposed backlog item: <title> (risk class)
- Gaps: <what was not verified>
```

The curator batches these; a human approves the delta edit to `standards-map`.

## 6. Re-check triggers

Re-run this checklist for an item already on the map when: a W3C CR/IETF I-D it
depends on advances; a crate it depends on has no release for 12 months or changes
license; a skip-listed standard gains a live consumer Trust Graph users care about;
or a model upgrade triggers the maintenance loop.
