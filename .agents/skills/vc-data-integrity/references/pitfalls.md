# Pitfalls: Data Integrity and eddsa-jcs-2022

Each row: the mistake, why it breaks, and what guards it in trustgraph-core today
(or should).

| # | Pitfall | Consequence | Guard |
|---|---|---|---|
| 1 | Concatenating hashes in the wrong order (document first) | Signatures valid only against ourselves; fails every other implementation | `reproduces_w3c_test_vector_hashes` (vector hashData `66ab15…a1db59b7cb…2f19`) |
| 2 | Not copying `@context` into the proof | Interop failures with verifiers that expect it (spec warns explicitly) | `atom_credential_shape`, W3C signature vector |
| 3 | Not checking proof `@context` is a prefix of the document's | Non-conformant (spec Verify Proof step 4): accepts a proof whose declared context disagrees with the document's, so context-aware consumers may interpret terms differently from what was signed | `tampering_with_any_field_breaks_verification` (`@context` case) |
| 4 | Sub-second `created` | Differs across languages/serializers; JS `Date` prints milliseconds | `sign()` rounds to seconds; `proof.created` tamper test |
| 5 | Verifying the signature but not that `issuer` is the signer | Anyone can re-sign Alice's claim as "issued by Alice" | `rejects_credential_signed_by_someone_other_than_the_issuer` |
| 6 | Floats in signed JSON | JCS uses ECMAScript number formatting; Rust and JS agree only if you are careful. Trust values avoid this entirely by being decimal **strings** rounded to 9 significant figures | `value.rs` tests; `formats_numbers_like_ecmascript` |
| 7 | Treating JCS as "sort keys and minify" | Breaks on number formatting, string escaping and UTF-16 key ordering of non-ASCII keys | Use the canonicalizer crate; consider bolero differential fuzzing (L5) |
| 8 | Accepting proof arrays / proof chains silently | Ambiguity about which proof was checked | `rejects_malformed_proofs` (array case) |
| 9 | Accepting other cryptosuites "because the structure looks similar" | Downgrade or confusion attacks | `rejects_malformed_proofs` (`eddsa-rdfc-2022` case) |
| 10 | Exporting secret keys by default | Spec: `secretKeyMultibase` must not be exported by default | Only `trust key export`; keystore files `0600` |
| 11 | Using an unpublished or mutable JSON-LD context | JSON-LD processors fail or, worse, reinterpret terms later | Publish `https://trustgraph.net/ns/v1` static + immutable; version bumps get a new URL |
| 12 | Changing signed output without fixtures | Every downstream golden file and every cross-implementation fixture changes at once; old credentials may stop verifying | Golden files (roadmap Phase 1); "add a fixture, never edit one" rule |
| 13 | Relying on `ssi` to sign Trust Atoms | It has no eddsa-jcs-2022 | Keep `credential.rs`; `ssi` optional and verify-only |
| 14 | Resolving DIDs inside `trustgraph-core` | Breaks core purity (no network) and WebAssembly determinism | `scripts/check-core-purity.sh`; resolution lives in the CLI crate, keys are passed in |
| 15 | Weakening a verification assertion to make a new feature pass | A backdoored verifier | Signing code is human-gated; tests are protected oracle paths (L0/L2); mutation testing on core (L3) |
| 16 | Status list fetched during `verify` with no offline mode | Breaks the "offline first" principle and makes verification nondeterministic | Report status "unchecked" offline; fetch only on request |
