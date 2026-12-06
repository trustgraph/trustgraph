# Other DID methods: resolution notes

Statuses of did:peer, did:jwk, did:pkh, did:dht and did:plc governance were **not
re-verified** in the 2026-12-02 research. Crate data is from that date.

## did:web

- Resolves by HTTPS GET of `did.json` (`/.well-known/did.json` for a bare domain).
  No history, no rotation proof: whoever controls the web server controls the DID.
- Crate: `did-web` 0.5.1 (spruceid, Apache-2.0, 2026-06-02), part of the `ssi`
  family; or a small in-house fetch + parse in the CLI crate.
- Trust Graph use: resolve foreign did:web issuers; *emit* `did.json` next to a
  did:webvh log for compatibility. The roadmap's Phase 3 mentions did:web "so an
  organization can sign with its own domain"; did:webvh does that with history.

## did:plc (Bluesky / AT Protocol)

- AT Protocol accounts use did:plc and did:web. Labels carry `src` = labeler DID;
  the label signing key is the `#atproto_label` verification method, the labeler
  endpoint is service `#atproto_labeler` (type `AtprotoLabeler`).
- No `did_plc` crate found; resolve with an HTTP GET to the PLC directory
  (`https://plc.directory/<did>`), or via `atrium-api` 0.26.0 (MIT).
- Trust Graph use: atoms whose `target` is a Bluesky account; verifying signatures on
  imported ATProto labels. Note ATProto label keys are typically not Ed25519
  (assume secp256k1/P-256 until checked), so verifying labels is separate from the
  eddsa-jcs-2022 path.

## did:peer

- Pairwise/peer DIDs, resolved from the identifier itself (no network).
- Crate: Affinidi `did-peer` 0.7.5 (Apache-2.0, 2025-11-03).
- Trust Graph use: only if TSP/DIDComm-style peer relationships appear. Low priority.

## did:jwk

- The DID is a base64url-encoded JWK; resolves locally.
- Crate: `did-jwk` 0.4.0 (spruceid, Apache-2.0).
- Trust Graph use: resolve foreign issuers that use JOSE keys.

## did:pkh

- Blockchain account addresses as DIDs; resolves locally to a verification method
  tied to the chain's key type.
- Crate: `did-pkh` 0.5.0 (spruceid, Apache-2.0).
- Trust Graph use: atoms about wallet accounts. Low priority.

## did:webs, did:dht, did:ion and the rest

- did:webs is KERI-backed did:web (ToIP KERI suite; Rust stack EUPL-1.2). did:dht
  publishes signed records to the Mainline DHT (`pkarr` 9.0.0, MIT, exists; no
  `did-dht` crate).
- Use `--universal-resolver <url>` for these. Treat responses as untrusted.

## Resolution output shape

DID Resolution v1 (CR, 6 Aug 2026) returns a DID document plus resolution metadata
and document metadata. For `trust resolve`, print the DID document as JSON (one per
line, like other commands) and put metadata under `--verbose` or a wrapper object;
decide in the issue. DID URL dereferencing is "at risk" in the CR: don't depend on it.
