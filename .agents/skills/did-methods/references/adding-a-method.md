# Adding a DID method to `trust` without breaking core purity

> **Risk class: signing code, human-gated.** Changing what `verify` accepts as a
> verification method is a change to the verifier. Plan first; a human approves.

## Today's coupling (from the code)

- `keys.rs`: `Did` is did:key-only; `Did::from_str` rejects anything else and
  requires a fragment equal to the key; `Did::public_key()` decodes the key locally.
- `credential.rs::verify`: `let did: Did = method.parse()?;` then
  `did.public_key().verify(…)`, and returns the `Did`.
- `credential.rs::verify_atom`: compares `atom.source` (a `String`) to the signer
  `Did`'s string.
- `sign`: `verificationMethod` = `keypair.did().verification_method()`.

## Target shape (proposal; settle it in the issue)

1. **Separate "who signed" from "how to get the key".** Introduce a pure type for a
   verification method reference (DID + fragment) that parses any DID syntax, while
   did:key keeps its local decoding.
2. **Inject key material.** Add a verification entry point that takes a resolved
   key, e.g. `verify_with(secured, |vm_id| -> Option<PublicKey>)` or a DID document
   value. The existing `verify(secured)` stays as the did:key-only convenience and
   keeps its exact behaviour (all existing tests pass unchanged).
3. **Issuer check generalizes to controller check:** the verification method's DID
   (before `#`) must equal `issuer`, and the method must be listed under
   `assertionMethod` in the resolved document.
4. **Signing with a non-did:key identity:** `sign` takes the verification method ID
   as a parameter (did:webvh uses `did:webvh:…#<key-id>`); the Ed25519 math is
   unchanged.
5. **Method-specific pure logic in core** where it is pure: e.g. did:webvh log
   validation from bytes (SCID, entryHash, proof chain, pre-rotation, timestamps
   given a caller-supplied "now").
6. **I/O in the CLI crate** behind a cargo feature:

```toml
# crates/trustgraph-cli/Cargo.toml (sketch)
[features]
default = []
webvh   = ["dep:didwebvh-rs"]        # did:webvh create/rotate/publish/resolve
interop = ["dep:ssi"]                # did:web, did:jwk, did:pkh resolution; foreign VC verification
```

Whether `webvh` should become a default feature once stable is a maintainer call.

## Checklist

- [ ] `scripts/check-core-purity.sh` passes (no `std::net`, `tokio`, `reqwest`,
      `hyper`, `ureq`, `getrandom` outside `random.rs` in core's default tree).
- [ ] `cargo build -p trustgraph-core --no-default-features` and the
      `wasm32-unknown-unknown` build still work; WASM stays under the 1 MiB budget.
- [ ] `cargo build -p trustgraph-cli` with and without the feature; `cargo deny`
      for licenses (avoid EUPL/MPL in default builds).
- [ ] Existing did:key tests and W3C vectors pass **unchanged** (L2).
- [ ] New method: positive vectors from the method's spec or reference
      implementation (vendored, SHA-manifested), negative/tamper tests (wrong key,
      key not in `assertionMethod`, rotated-away key, deactivated DID).
- [ ] Differential test against an independent implementation (L5), e.g.
      `didwebvh-rs` for did:webvh logs written by `trust`.
- [ ] Resolution is offline-safe: without network, commands that don't need
      resolution still work; commands that do fail with a clear message.
- [ ] `api` additions mirrored in WASM/Node wrappers and `bindings/trustgraph.d.ts`
      (hosts fetch documents themselves and pass them in).
- [ ] trycmd transcripts for the new commands (L4); CLI UX per clig.dev.

## Caching and time

Resolved documents carry a TTL (did:webvh `ttl`, default 3600 s). Cache in the CLI
store, not in core. Any "now" the core needs (e.g. did:webvh's "not more than ~5
minutes in the future" rule) is passed in by the caller.
