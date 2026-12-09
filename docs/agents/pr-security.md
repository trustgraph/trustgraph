# Security review policy

This file holds the repo's facts for a security review (pr-security-review).
The reviewers read it before each review. A rule here replaces the skill's
default. A section that says "None: skip this step." keeps the skill's default.

## The system

Trust Graph: a Rust protocol library and CLI that signs and verifies W3C Verifiable Credentials (eddsa-jcs-2022),
resolves did:key, did:web and did:webvh identities, and fetches signed static feeds over HTTPS; shipped also as
WebAssembly and native Node packages.

## Reviewers

Two reviewers: `opus` (finding ids `A1`, `A2`, …) and `sonnet` (finding ids `B1`, `B2`, …), both at high effort.
No cost measured yet.

## Contract docs

- `docs/protocol.md`: the v1 format, signing and verification rules (all sections).
- `docs/identity.md`: DID methods, key rotation, resolution and caching.
- `docs/feeds.md`: feed format, owner pinning, rollback protection.
- `README.md`, "Install": what `install.sh` promises.

## Reports

`docs/security/<YYYY-MM-DD>-security-review.md`, one file per review; `docs/security/README.md` indexes them. No
baseline yet: the first review is the baseline.

## Code search

`rg -n <pattern> crates bindings tests scripts install.sh .github`

## Slices

1. Signing and verification: core `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs`, `context.rs`, `jose.rs` (vc-jwt).
2. Identity: core `did/`; CLI `did.rs`, `resolver.rs` (resolution and cache).
3. Feeds and network: core `feed.rs`; CLI `feeds.rs`, `http.rs` (`follow` / `pull`).
4. Keystore and local files: CLI `home.rs`, `store.rs`, `contacts.rs` (`TRUST_HOME`, file permissions).
5. Supply chain and release: `install.sh`, `.github/workflows/`, `deny.toml`, the npm publish script.
6. Bindings: the wasm and node wrappers' input handling.

## Checklist

1. Does every verify path reject a tampered proof, a wrong key, an unknown cryptosuite and a wrong proof purpose?
2. Is any untrusted input (JSON, DID documents, feeds) able to panic, allocate without bound or loop?
3. Are DID resolutions and feed fetches bounded in size and time, and is the cache keyed safely?
4. Can a rotated or deactivated did:webvh key still sign something that verifies?
5. Are secret keys ever logged, printed without being asked, or written with loose permissions?
6. Does `install.sh` verify what it downloads?
7. Do workflows pin actions and keep tokens to least privilege?

## Where this repo breaks

None: skip this step.
