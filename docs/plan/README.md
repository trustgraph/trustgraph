# Trust Graph: Roadmap

## TL;DR

**Where things stand:** [PR #11](https://github.com/trustgraph/trustgraph/commit/ab62914142c0336938aaa7595c06ccaa56f3a5b8) turned this repo from a "hello world" scaffold into
`trust`, a working CLI and Rust library for the Trust Graph protocol. You can
create identities, sign trust ratings as W3C Verifiable Credentials, store
them, and explore them through your **Agent Lens**. [PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f) then made the repo
the **Trust Graph monorepo**, built on **one pure Rust core with three thin
wrappers**: the `trust` CLI, a WebAssembly package (browsers, Workers, Convex
queries) and a native Node module (Node, Convex Node actions). See
[architecture](../architecture.md).

The v1 data format is locked, and atoms travel between people: `trust publish`
writes a signed static feed, and `trust follow` / `trust pull` fetch and
verify other people's feeds over HTTPS (see [What has shipped](#what-has-shipped)).

**What's missing:** nothing is released yet. The release pipeline is ready,
and the first release waits on repository secrets
([releasing](../releasing.md)). The v1 context and schemas are ready in
[`schema/`](../../schema) but not yet hosted at `trustgraph.net`.

**This repo is the Trust Graph monorepo.** Every Trust Graph project lives
here, with all protocol logic in one Rust core: Rust crates in `crates/*`
(one Cargo workspace, which includes the WebAssembly and Node bindings), at
[`trustgraph/trustgraph`](https://github.com/trustgraph/trustgraph).

**Next steps, in order:**

0. **Finish the monorepo.** The layout is done, the protocol docs and the
   2017 JSON-LD schema are imported with their history, and the monorepo
   lives at `trustgraph/trustgraph`. Still to do, on GitHub: archive the old
   `trustgraph/trustgraph-schema` repo.
1. **Host the v1 format.** Serve the JSON-LD context and JSON Schemas at
   `trustgraph.net` ([schema/README.md](../../schema/README.md#hosting)), and
   update trustgraph.net to the `-1..=1` value range.
2. **First release.** Add the release secrets, then cut the first release:
   prebuilt `trust` binaries, the npm packages (`@trustgraph/trustgraph`
   per-platform via napi-rs, and `@trustgraph/trustgraph-wasm`), and the
   crates. Prove the WebAssembly build inside a real Convex query.
3. **Harden.** Revocation of published atoms, Sybil-resistance research for
   the lens, and performance beyond 100k atoms. Other feed transports (IPFS)
   only when there is demand.

Done since the last roadmap: the v1 format lock, sharing over HTTPS (signed
feeds), and the friendlier UX (interactive `trust rate`, table output,
`trust lens --format dot|mermaid`, named contacts).

**Decisions open for the owner** (details in [Open decisions](#open-decisions)):

- **Package names:** OK to publish `trustgraph-core` and `trustgraph-cli` on
  crates.io, and `@trustgraph/trustgraph` and `@trustgraph/trustgraph-wasm`
  on npm? An unrelated AI company is also called "TrustGraph".
- **Public or private npm:** Convex installs native packages from npm at
  deploy time. Public is simplest; private needs a test that Convex can
  install from a private registry first.

Everything below this line is supporting detail.

---

## Context

- **This repo** was last touched in September 2022: a clap 3 greeter plus a
  TODO list ([Appendix A](#appendix-a-the-2022-todo-list)). [PR #11](https://github.com/trustgraph/trustgraph/commit/ab62914142c0336938aaa7595c06ccaa56f3a5b8) covers
  every item on that list.
- **Prior art** in the `trustgraph` org:
  - [`trustgraph/trustgraph`](https://github.com/trustgraph/trustgraph): the
    protocol README (Trust Atoms, signed claims, multihash IDs).
  - [`trustgraph/js-trustgraph-cli`](https://github.com/trustgraph/js-trustgraph-cli)
    (archived): `trust claim`, `trust get`, `trust map`.
  - [`trustgraph/trustgraph-schema`](https://github.com/trustgraph/trustgraph-schema):
    the 2017 `TrustClaim.jsonld` context.
- **Early drafts** (two unmerged PRs, 2022–23) sketched `trust claim` and
  `trust graph` argument parsing. The code is superseded by `trust`, but three
  ideas carry forward: exports to other formats (IETF Reputons, Phase 1),
  IPFS as a publishing target (Phase 3), and value filters plus a per-hop
  "falloff" view for the lens (Phase 4).
- **trustgraph.net** and the
  [FOSDEM 2022 talk](https://archive.fosdem.org/2022/schedule/event/trustgraphs/)
  describe Agents, the **Agent Lens**, the **Trust Cascade**, and trust
  **rollups**. All of these are now real commands.

## What has shipped

| Area | Status |
|---|---|
| Workspace: protocol library + `trust` binary ([PR #11](https://github.com/trustgraph/trustgraph/commit/ab62914142c0336938aaa7595c06ccaa56f3a5b8)) | ✅ |
| Trust Atoms, validation, canonical JSON (RFC 8785), `Qm…` content IDs | ✅ |
| **v1 data format locked**: [protocol spec](../protocol.md), strict VC 2.0 credential profile, JSON-LD context and vocabulary, JSON Schemas, golden [test vectors](../../test-vectors) ([PR #26](https://github.com/trustgraph/trustgraph/commit/9a76c7c90a3cfd133211cdacd2ea1b3e75c86b26)) | ✅ |
| CIDv1 IDs (`bafkrei…`), atom ID vs credential ID, legacy `Qm…` read everywhere; `replaces` supersession ([PR #26](https://github.com/trustgraph/trustgraph/commit/9a76c7c90a3cfd133211cdacd2ea1b3e75c86b26)) | ✅ |
| Interop: `@digitalbazaar/vc` verifies `trust` credentials and `trust` verifies theirs, byte-identical, in CI ([PR #26](https://github.com/trustgraph/trustgraph/commit/9a76c7c90a3cfd133211cdacd2ea1b3e75c86b26)) | ✅ |
| Secondary formats: `application/vc+jwt` (VC-JOSE-COSE, `Ed25519`) sign/verify, CAIP-261 import/export, `i,j,v` CSV, AT Protocol and Nostr labels, schema.org ([`docs/formats/`](../formats), [PR #27](https://github.com/trustgraph/trustgraph/commit/37aa587fc30e120a270d1d06ddd9d8cac58cfa27)) | ✅ |
| Context and schemas hosted at `trustgraph.net` | Files ready in [`schema/`](../../schema), with [hosting notes](../../schema/README.md#hosting); hosting to do |
| Values: exact decimals in `-1..=1`, rounded to nine decimal places | ✅ |
| `did:key` Ed25519 identities, keystore (`0600`) | ✅ |
| W3C VC 2.0 + `eddsa-jcs-2022` sign/verify (passes the spec's test vectors) | ✅ |
| Local append-only store, verified on the way in | ✅ |
| Agent Lens / Trust Cascade, topic filters, rollups | ✅ |
| Lens `--min-value` / `--max-value`, `--explain` (per-hop falloff), `--format table\|dot\|mermaid`; `renderLens` in JS ([PR #22](https://github.com/trustgraph/trustgraph/commit/7cfe069841d1b91aeaad3d60ee30c8b4ef061ceb)) | ✅ |
| Interactive `trust rate` (dialoguer), named contacts (`trust contact`, `@name`), `--format table` for `query` ([PR #22](https://github.com/trustgraph/trustgraph/commit/7cfe069841d1b91aeaad3d60ee30c8b4ef061ceb)) | ✅ |
| CI (3 OSes, MSRV, clippy pedantic, rustdoc), Dependabot, Apache-2.0 ([PR #11](https://github.com/trustgraph/trustgraph/commit/ab62914142c0336938aaa7595c06ccaa56f3a5b8)) | ✅ |
| Pure `trustgraph-core` (no I/O, enforced in CI) + shared JSON `api` ([PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f)) | ✅ |
| Monorepo: Cargo workspace (`crates/*`), pnpm workspace (`crates/trustgraph-node` today; no TypeScript packages yet), Rust-first language policy ([PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f)) | ✅ |
| Optional `random` feature: `Keypair::generate` / `generateKeypair()`, off in the core by default ([PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f)) | ✅ |
| `@trustgraph/trustgraph-wasm`: web and Node builds, 540 KiB ([PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f)) | ✅ built and tested, not published |
| `@trustgraph/trustgraph`: napi-rs, tested on Linux and macOS; Windows experimental: built and tested in CI, not tried by hand ([PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f)) | ✅ built and tested, not published |
| Shared TypeScript types; one smoke test across all JS builds ([PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f)) | ✅ |
| `lens` on 100k atoms (Node 24 LTS): 0.54 s WebAssembly, 0.43 s native ([PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f)) | ✅ |
| `trust convert --to reputon` / `--from reputon`: IETF Reputons (RFC 7071), including lens rollups; `toReputons` / `fromReputons` in JS ([doc](../formats/reputon.md)) | ✅ |
| CI: purity check, WebAssembly size budget, native addon on 3 OSes, latest Node LTS plus Node 22 ([PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f)) | ✅ |
| `did:webvh` (DIF v1.0): pure log verification (passes the DIF test suite), create, key rotation with pre-rotation, historical resolution; `did:web`; HTTPS resolver with cache and `--offline`; feeds owned by `did:web` / `did:webvh`, verified across key rotations; `verifyFeedWith` in JS ([identity](../identity.md#publishing-a-feed-as-a-didweb-or-didwebvh)) | ✅ |
| Release pipeline: dist binaries and installers, release-plz, npm publishing (native + WebAssembly), cargo-deny, coverage ([PR #24](https://github.com/trustgraph/trustgraph/commit/5a539ad6dbb5def7ebc46b1f848e34ec363a8f28)) | ✅ ready; first release waits on secrets ([releasing](../releasing.md)) |
| Signed static feeds: `trust publish` (incl. `.well-known/trust/`), `follow` / `unfollow` / `following` / `pull` over HTTPS with ETags, owner pinning and rollback protection; `buildFeed` / `verifyFeed` in JS ([docs/feeds.md](../feeds.md)) | ✅ (IPFS still to do) |
| Old repos imported with full history: protocol README → `docs/protocol/`, 2017 JSON-LD → `schema/legacy-2017/` | ✅ |

## Design principles

1. **One repo, Rust first.** Every Trust Graph project lives in this
   monorepo. Protocol logic is Rust; TypeScript is welcome where it fits (web,
   Convex, extensions) but always calls the core rather than re-implementing it.
2. **One pure core, thin wrappers.** All protocol logic lives in
   `trustgraph-core`, which does no I/O (no files, network or clock;
   randomness only through the opt-in `random` feature, which the wrappers
   turn on). The CLI, WebAssembly and Node packages only move data in and
   out. Every other component (web, CoreNexus, mobile) uses the
   same code instead of re-implementing the protocol, and no host (Convex
   included) shapes the core. See [architecture](../architecture.md).
3. **Unix pipes.** JSON/NDJSON in and out, so commands compose:
   `trust lens --rollup | trust sign | trust add`.
4. **Standards over invention.** DIDs, VC 2.0, Data Integrity, JCS, multihash.
   Trust Graph's own formats are conversions on top.
5. **Offline first, servers optional.** Creating, signing, verifying and
   exploring never need the network. Sharing is a plug-in.
6. **Agent-centric.** There is no global score, ever. Every result is from
   someone's point of view.
7. **Proven, not hoped.** Every format has spec vectors, property tests, or
   cross-implementation fixtures, and CI stays green.

## Next phases

Each phase is a few small PRs, and is done only when its acceptance criteria
pass in CI.

### 0. Finish the monorepo

One repository for every Trust Graph project, so the core and everything
built on it change together, in one PR and one CI run. The layout and
language policy shipped in [PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f). The old repos' content is now
imported with its full history, so `git log --follow` and `git blame` work on
the imported files. What remains is manual, on GitHub.

| Was | Now in this repo | Still to do (owner, on GitHub) |
|---|---|---|
| [`trustgraph/trustgraph`](https://github.com/trustgraph/trustgraph) (protocol README) | ✅ [`docs/protocol/`](../protocol/README.md), with history, marked historical. Updating it to the current formats is part of Phase 1 | Done: this monorepo was merged into `trustgraph/trustgraph` |
| [`trustgraph/trustgraph-schema`](https://github.com/trustgraph/trustgraph-schema) (2017 JSON-LD, served by GitHub Pages at `schema.trustgraph.io` and referenced as `raw.githubusercontent.com/trustgraph/trustgraph-schema/gh-pages/TrustClaim.jsonld`) | ✅ [`schema/legacy-2017/`](../../schema/legacy-2017), with history. The new v1 context goes in `schema/v1/` (Phase 1) | Archive it (archived repos keep serving GitHub Pages and raw URLs, so old links keep working), point its README here; optionally redirect `schema.trustgraph.io` to `trustgraph.net` |
| [`trustgraph/js-trustgraph-cli`](https://github.com/trustgraph/js-trustgraph-cli) | Nothing to import: `trust` replaces it, and its history up to March 2017 is shared with the protocol repo, so it came in with that import | Nothing: already archived |
| The standalone `trust` CLI repository | ✅ Merged into `trustgraph/trustgraph` with its full history | Done: archived |

- Layout (done): Rust crates in `crates/*` (one Cargo workspace), docs in
  `docs/`, JSON-LD in `schema/`. The pnpm workspace (`pnpm-workspace.yaml`)
  holds `crates/trustgraph-node`; it also matches `packages/*` for future
  TypeScript packages, and none exist yet. TypeScript calls the core through the WebAssembly or native
  package and never re-implements protocol logic.
- **Acceptance:** one `cargo test` and one CI run cover everything in the
  repo; the old repos are archived and point here.

### 1. Lock the v1 data format

**Status:** done, except hosting at `trustgraph.net` and updating the
website's value range (see [What has shipped](#what-has-shipped)).

- Publish `https://trustgraph.net/ns/v1` (JSON-LD context) and a JSON Schema
  generated from the Rust types (`schemars`), in `trustgraph-schema`.
- Document the atom and credential formats in the protocol README, replacing
  the 2017 `TrustClaim` example, and update trustgraph.net to match the
  decided value range.
- Add golden files of real atoms and credentials to the repo; CI fails if
  the bytes ever change.
- `trust convert --to reputon`: export atoms as IETF Reputons (RFC 7071), so
  existing reputation systems can read them (an idea from the early drafts).
- **Acceptance:** an off-the-shelf VC library (e.g. Digital Bazaar's
  `@digitalbazaar/vc` with the `eddsa-jcs-2022` suite) verifies a credential
  signed by `trust`.

### 2. Release and publish

**Status:** the pipeline is ready (dist, release-plz, npm publishing,
`cargo deny`, coverage); the first release waits on repository secrets
([releasing](../releasing.md)). The Convex spike and UniFFI are still to do.

- **CLI:** `cargo-dist` for prebuilt binaries and shell/PowerShell
  installers (Windows and PowerShell are experimental: built and tested in CI,
  not tried by hand). `release-plz` for versioning and the
  CHANGELOG.
- **npm, native:** add the napi-rs cross-compile matrix (the targets are
  already listed in `crates/trustgraph-node/package.json`) and publish
  `@trustgraph/trustgraph` with one small package per platform, like
  `@resvg/resvg-js`.
- **npm, WebAssembly:** publish `@trustgraph/trustgraph-wasm` from
  `scripts/build-wasm-package.sh`.
- **Crates:** publish `trustgraph-core` and `trustgraph-cli` once Phase 1 is
  frozen.
- **Convex spike:** deploy a query that imports the WebAssembly package and
  runs `lens`; confirm bundle size and cold-start time in Convex itself.
  Then use the native package from a Node action via `externalPackages`.
- `cargo deny` (licenses and advisories) and coverage (`cargo llvm-cov`) in CI.
- Later: a UniFFI wrapper for mobile, on the same core.
- **Acceptance:** `npm install @trustgraph/trustgraph` works on macOS and Linux
  (Windows experimental: built and tested in CI, not tried by hand) without a
  Rust toolchain, and a Convex deployment computes a
  lens in a query.

### 3. Share over HTTPS

**Status:** done, including `.well-known` discovery and `did:web` /
`did:webvh` feed owners ([feeds](../feeds.md)). IPFS is still to do.

- `trust publish [--out DIR]`: write your signed atoms as a static feed
  (`atoms.ndjson` plus a small signed index) that any static host can serve.
- `trust follow <url>` / `trust unfollow` / `trust pull`: fetch feeds and
  verify every atom before storing it. Use ETags so repeat pulls are cheap.
- Optional discovery via `/.well-known/trust/atoms.ndjson`, plus `did:web` so
  an organization can sign with its own domain.
- Next transport, if there is demand: IPFS (`trust publish --to ipfs`). Atom
  IDs are already SHA2-256 multihashes, the same as IPFS's.
- **Acceptance:** two machines exchange atoms through GitHub Pages, and each
  sees the other in `trust lens`.

### 4. Friendlier UX

**Status:** done ([PR #22](https://github.com/trustgraph/trustgraph/commit/7cfe069841d1b91aeaad3d60ee30c8b4ef061ceb)).

- `trust rate`: interactive prompts when stdin is a TTY (the 2022 TODO list's
  "prompts that enforce things"), using `dialoguer`.
- `--format table` for humans; JSON stays the default when piped.
- `trust lens --format dot|mermaid` to draw your trust graph.
- `trust lens --min-value / --max-value` filters, and `--explain` to show how
  much trust each hop passed along (the "falloff" idea from the early drafts).
- Named contacts (`trust contact add bob did:key:…`) so you don't paste DIDs.

### 5. Harden

- **Revocation and updates:** a newer atom from the same source replaces an
  older one (the lens already prefers the latest); add explicit revocation
  atoms and Bitstring Status Lists for credentials.
- **Key rotation:** `did:key` can't rotate. Done for `did:webvh` (rotation
  with pre-rotation, [identity](../identity.md)); `did:plc` is not supported.
- **Lens research:** compare the cascade with EigenTrust and Appleseed; study
  Sybil resistance; add `criterion` benchmarks, and an incremental lens for
  graphs well beyond 100k atoms (today: precompute rollups natively).
- **Privacy:** private atoms (encrypted to recipients) and selective sharing,
  as the protocol README calls for.

## Open decisions

| # | Question | Recommendation |
|---|---|---|
| 1 | Value range | **Decided in v1:** `-1..=1`; `0..1` data is still valid. Update the website |
| 2 | JSON-LD context URL | **Decided in v1:** `https://trustgraph.net/ns/v1`, vocabulary `https://trustgraph.net/ns#` |
| 3 | Package names | crates `trustgraph-core`, `trustgraph-cli` (binary `trust`); npm `@trustgraph/trustgraph`, `@trustgraph/trustgraph-wasm` |
| 4 | Public or private npm | Public: Convex installs native packages from npm at deploy time |
| 5 | Copyright line in LICENSE | **Done:** the LICENSE carries its copyright notice |
| 6 | Sharing transport | **Decided and shipped:** HTTPS feeds (no servers to run); add other transports only when there is demand |
| 7 | MSRV policy | Stable minus about 6 releases; raise it on purpose, never by accident |
| 8 | The existing `trustgraph/trustgraph` repo | Done: the `trust` CLI repository was merged into it with full history, and the old repo is archived |

## Appendix A: the 2022 TODO list

From `src/main.rs` (September 2022):

| 2022 TODO | Status |
|---|---|
| decide on some initial use cases | ✅ rate, sign, verify, store, query, lens ([PR #11](https://github.com/trustgraph/trustgraph/commit/ab62914142c0336938aaa7595c06ccaa56f3a5b8)) |
| make ArgGroup, make prompts that enforce things | ✅ validation in [PR #11](https://github.com/trustgraph/trustgraph/commit/ab62914142c0336938aaa7595c06ccaa56f3a5b8); interactive prompts in [PR #22](https://github.com/trustgraph/trustgraph/commit/7cfe069841d1b91aeaad3d60ee30c8b4ef061ceb) |
| call an API? write to trustgraph right now? | ✅ signed HTTPS feeds (Phase 3); publishing the packages is Phase 2 |
| what is the interface between CLI and backend? is there a backend? | ✅ The library is the interface; backends are optional plug-ins |
| spit out jsonld and optionally pipe to storages | ✅ VC 2.0 JSON-LD on stdout; `trust add` stores it |
| make separate components for cli, and pipes | ✅ pure core + CLI, WebAssembly and Node wrappers ([PR #15](https://github.com/trustgraph/trustgraph/commit/8a58704883f0cf8ceb29c8288eb2963bacc0022f)) |
