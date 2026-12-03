---
name: did-methods
description: DID methods and DID resolution for Trust Graph's `trust` CLI, covering did:key (current), did:webvh (first integration; did.jsonl log, SCID, entryHash, key rotation and pre-rotation, witnesses, didwebvh-rs crate), did:web, did:plc (Bluesky), did:peer, did:jwk, did:pkh, did:webs, did:dht, DID Core 1.1, DID Resolution CR and universal resolver fallback. Use when adding an identity type, key rotation, publishing identities over HTTPS, resolving a foreign DID, changing `Did`/verificationMethod handling in keys.rs, adding `trust key new --method`, `trust key rotate`, `trust resolve`, or deciding where resolution code lives without breaking trustgraph-core purity (no I/O in core).
---

# DID methods for Trust Graph

Specs: DID v1.1 is a **CR Snapshot (5 Mar 2026)**, still CR in Oct 2026, rebased on
Controlled Identifiers v1.0 (Rec). DID Resolution v1 is a **CR Snapshot (6 Aug 2026)**;
DID URL dereferencing is "at risk"; Rec not expected before Q1 2027. Stable enough to
build on; emit Controlled-Identifier-shaped documents.

## Where Trust Graph is today

- Only **did:key** with Ed25519 (`keys.rs`): `Did` wraps a validated `did:key:z6Mk…`;
  `verification_method()` = `did:key:<mb>#<mb>`; `credential::verify` parses
  `verificationMethod` straight into a `Did` and takes the public key from it. No
  resolution, no network. Zero-infra and deterministic: **keep it the default.**
- did:key cannot rotate (roadmap Phase 5 "Harden: key rotation").
- `trust key new|list|show|export|import` manages identities; `trust id` means
  *content IDs*, so new identity commands go under `trust key` (see `standards-map`).

## Method comparison

| Method | Status (Dec 2026) | Rotation | Needs | Rust | Trust Graph use |
|---|---|---|---|---|---|
| **did:key** | W3C CCG draft (not re-verified) | No | nothing | in-house (`keys.rs`) | Default identity |
| **did:webvh** | DIF Ratified v1.0; DIF/ToIP Recommended (Jun 2026); 8 implementations in the W3C DID test suite | Yes, verifiable history, pre-rotation, witnesses | HTTPS host | `didwebvh-rs` 0.8.5, Apache-2.0, DIF, very active | **First integration**: rotation + HTTPS publishing |
| **did:web** | widely deployed | Silent (no history) | HTTPS host | `did-web` 0.5.1 (spruceid) | Resolve foreign; emit `did.json` alongside webvh |
| **did:plc** | Bluesky; governance not re-verified | Yes (PLC directory) | plc.directory | no crate; plain HTTP | Resolve: rate Bluesky accounts, verify ATProto label signers |
| **did:peer** | DIF (not re-verified) | n/a | nothing | Affinidi `did-peer` 0.7.5 | Resolve only, if demanded |
| **did:jwk** | not re-verified | No | nothing | `did-jwk` 0.4.0 (spruceid) | Resolve only |
| **did:pkh** | not re-verified | No | nothing | `did-pkh` 0.5.0 (spruceid) | Resolve only (blockchain accounts) |
| did:webs (KERI) | ToIP | Yes (KEL) | KERI stack (EUPL) | — | Universal resolver only |
| did:dht | not re-verified | — | Mainline DHT | no crate; `pkarr` 9.0.0 (MIT) exists | Universal resolver only |

## did:webvh in one screen

(Full detail: `references/did-webvh.md`.)

- DID: `did:webvh:{SCID}:{domain}[%3Aport][:path:segments]`, method version
  `did:webvh:1.0`. v1.0 allows **only SHA-256 and `eddsa-jcs-2022`**: the same
  cryptosuite `trust` already implements.
- Log: `did.jsonl` at `https://domain/.well-known/did.jsonl` (no path) or
  `https://domain/path/segments/did.jsonl`, served as `text/jsonl`. Each line:
  `versionId` (`<n>-<entryHash>`), `versionTime`, `parameters`, `state` (the DID
  document), `proof` (Data Integrity proof by an active `updateKeys` key).
- SCID = base58btc SHA-256 multihash of JCS(first entry with `{SCID}` placeholders).
- Rotation: new entry with new `updateKeys`; with pre-rotation (`nextKeyHashes`),
  new keys must hash to a previously committed value.
- Witnesses: `did-witness.json` beside the log, `threshold` + weighted `did:key`
  witnesses, published before the log update.
- did:web compatibility: also publish `did.json` generated from the latest state
  (loses the verifiable history).

## Rule: resolution never lives in trustgraph-core

`trustgraph-core` does no I/O (enforced by `scripts/check-core-purity.sh`: no
`std::net`, no `tokio`, `reqwest`, `hyper`, `ureq`…). So:

- **Core** stays pure: it verifies a proof given **already-resolved key material**
  (e.g. a verification-method ID → public key mapping, or a DID document value
  passed in), validates a did:webvh log given its bytes, and builds/signs log
  entries given keys and timestamps. did:key keeps resolving locally (pure).
- **CLI crate** (`trustgraph-cli`) does HTTP fetches, caching, universal-resolver
  calls, and writes `did.jsonl`/`did.json` files. Each method sits behind a cargo
  feature (e.g. `webvh`, `interop` for ssi-based methods) so the default build
  stays small.
- **WebAssembly/Node wrappers** get the same pure functions; hosts fetch documents
  themselves (`fetch` in JS) and pass them in.

How to do this step by step: `references/adding-a-method.md`.

## Universal resolver fallback

`trust resolve <did> --universal-resolver <url>` for anything not native
(did:webs, did:dht, did:ion…). The operator of that URL sees every DID you resolve
and controls the answer, so: off by default, explicit URL, print which resolver
answered, never use it for did:key/did:webvh, and treat its output as untrusted
input (verify proofs on the resolved document where the method has them).

## References

- `references/did-webvh.md`: log format, parameters, SCID and entryHash, rotation,
  witnesses, resolution, proposed `trust` UX, open questions about `didwebvh-rs`.
- `references/adding-a-method.md`: core/CLI split, cargo features, verifier
  generalization, tests, and risk class.
- `references/other-methods.md`: did:web, did:plc, did:peer, did:jwk, did:pkh
  resolution notes.
