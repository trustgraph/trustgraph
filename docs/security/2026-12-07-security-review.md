# Security review: lane b arc round, 2026-12-07

|                 |                                                                                                                                                                                                                                                                                  |
| --------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Date            | 2026-12-07                                                                                                                                                                                                                                                                       |
| Commit          | `d8f415caea9e7d4132c023e93a6ce27d595549c7` (origin/next; the fleet's base is `next`)                                                                                                                                                                                             |
| Reviewers       | Opus (`opus`, ids A), Sonnet (`sonnet`, ids B), both at high effort; merged by an Opus merge seat                                                                                                                                                                                |
| Scope           | Lane b arc security round: the files changed by PRs #95 #139 #141 #142 #143 #166 #171 #213 #218 #219 #223                                                                                                                                                                        |
| Weighted        | CLI `http.rs`, `feeds.rs`, `resolver.rs`, `did.rs`, `home.rs`, `store.rs`, `io.rs`, `commands.rs`, `cli.rs`; core `record.rs`; `Cargo.toml` (ureq features). Followed into core `feed.rs`, `did/{mod,proof,webvh}.rs`, `json.rs`, `credential.rs` and ureq 3.5.0                 |
| Method          | Code reading (A with three slice subagents, B alone); loopback-only proof programs: A for A1 and A7's URI parse, B a debug build of `d8f415c` driven by a Python loopback server for B1–B7. No test suite run. The merge seat re-read the code for every single-reviewer finding |
| Findings        | critical 0 · high 0 · medium 6 · low 8 · info 7                                                                                                                                                                                                                                  |
| Previous report | none (first report)                                                                                                                                                                                                                                                              |
| Review issue    | none (run on the director's go, dir-5a7a)                                                                                                                                                                                                                                        |

## Summary

No critical or high finding. The network layer's timeouts, TLS, redirect and password handling hold, and the arc's key
file and store-lock work is sound. The top three: gzip bodies get past every HTTP size limit (S-1, any `did:web` issuer
or feed host can exhaust memory); a did:webvh log can be rolled back in the cache, undoing a rotation for a verifier
that saw it (S-2); and the DID version is chosen by `proof.created` while the atom's date is `validFrom`, so a retired
key can forward-date statements and lock a feed (S-3, owner-action: the core fix touches `credential.rs`). Do not
advertise did:webvh rotation as an answer to a stolen key until S-2 and S-3 are fixed.

## Findings

| Id   | Sev    | Service                  | Finding                                                                         | Found by     | Issue               |
| ---- | ------ | ------------------------ | ------------------------------------------------------------------------------- | ------------ | ------------------- |
| S-1  | medium | CLI network              | gzip bodies get past every HTTP size limit (feeds, DID resolution)              | A1, B1       | #269                |
| S-2  | medium | CLI resolver             | A shorter or forked did:webvh log replaces a newer verified one in the cache    | A6, B3       | #270                |
| S-3  | medium | core verify, CLI feeds   | Key picked by `proof.created`, date is `validFrom`, nothing ties them           | A3           | #271 (owner-action) |
| S-4  | medium | CLI feeds                | `pull` stores the ETag of an unverified index; one forged answer freezes a feed | B2 (+A I1)   | #272                |
| S-5  | medium | CLI store                | An unsigned copy of an atom blocks the signed record for good                   | A4, B4       | #273                |
| S-6  | medium | core did:webvh, bindings | Witness checks cost V×W×A compares and a W-clone per version                    | A2           | #274                |
| S-7  | low    | CLI feeds state          | `pull` undoes a concurrent `unfollow`/`follow`                                  | A8, B6       | #275, #248          |
| S-8  | low    | CLI identity             | `did webvh rotate` overwrites the committed next key before saving it           | A10, B note  | #276                |
| S-9  | low    | CLI output               | Control characters from a remote host reach the terminal                        | A11, B5      | #277                |
| S-10 | low    | CLI resolver             | `TRUST_DID_TEST_ORIGIN` loopback guard bypassed with userinfo                   | A7, B7       | #277                |
| S-11 | low    | core feeds               | One 256 MiB atoms line becomes a ~9 GB `Value` tree before its signature check  | A5           | #277                |
| S-12 | low    | CLI contacts             | A `contacts.json` entry named like a DID replaces that DID                      | A9           | #277                |
| S-13 | low    | core verify              | A proof set, or no `created`, picks the latest DID version                      | A12          | #271 (owner-action) |
| S-14 | low    | CLI keystore             | Two concurrent `key new NAME` without `--force` silently replace a key          | A13          | #275                |
| S-15 | info   | CLI feeds                | A local directory named like a domain wins over the domain                      | B8           | —                   |
| S-16 | info   | CLI feeds                | The redirect warning checks only the final URL                                  | A I2         | —                   |
| S-17 | info   | CLI resolver, docs       | The resolver's doc overstates the cache's integrity; `cache/did/` not 0700      | A I3, B note | —                   |
| S-18 | info   | CLI local files          | More non-atomic writes (`contacts.json`, `dids/NAME.json`, `publish` tmp files) | A I4         | #248                |
| S-19 | info   | core verify, docs        | A proof's `expires` is never enforced, and that is undocumented                 | A I5         | —                   |
| S-20 | info   | docs                     | Any `did:web` issuer makes `verify` send a blind HTTPS GET to its host          | A I6         | —                   |
| S-21 | info   | CLI feeds                | Input starting with `@` is echoed before userinfo redaction                     | B note       | —                   |

### S-1 (medium) CLI network: gzip bodies get past every HTTP size limit

- **Found by:** A1, B1 (both; both reproduced on loopback)
- **Where:** `Cargo.toml:43` (ureq `gzip`), `crates/trustgraph-cli/src/feeds.rs:373-379`, `crates/trustgraph-cli/src/resolver.rs:298-304`
- **Impact:** any `did:web`/`did:webvh` issuer named in a credential the victim verifies or adds, any feed host the
  victim follows or pulls, or anyone on the path of a plain-`http://` feed answers with `Content-Encoding: gzip`. About
  1000× of every cap is held in one `String` before anything is verified: ~8 GiB per DID fetch, ~1 GiB per index,
  hundreds of GiB per atoms file. The CLI runs out of memory; one hostile feed stops every `trust pull`. Breaks
  `docs/identity.md:139` ("an 8 MiB limit").
- **Evidence:** ureq 3.5.0 builds `ContentDecoder<LimitReader<body>>` (`ureq/src/body/mod.rs:783`), so `.limit(n)`
  counts compressed bytes. B: a 64 MiB `index.json` as 65,792 gzip bytes was accepted by `follow`; a 64 MiB `did.json`
  as 65,526 bytes verified `valid: true`. A: 65,212 gzip bytes through `.limit(1 MiB)` gave 67,108,864 decoded bytes.
- **Fix:** drop the `gzip` feature, or read through `.reader().take(limit + 1)` and fail if it fills. Loopback gzip test
  for both fetch paths.
- **Issue:** #269 (P1)

### S-2 (medium) CLI resolver: a shorter or forked did:webvh log replaces a newer verified one

- **Found by:** A6, B3 (both; B reproduced)
- **Where:** `crates/trustgraph-cli/src/resolver.rs:106-113, 145-152, 198-217, 222-227, 258-265`
- **Impact:** second condition: control of the DID's web host (or a victim who runs `trust did resolve DID --log
old.jsonl`) and a retired or pre-deactivation key. The attacker signs with the retired key, `created` after the
  rotation; the cached rotated log rejects it; the one "keys may have rotated" refetch receives the pre-rotation prefix,
  which passes the SCID and hash chain; the credential verifies and the prefix is cached, so `--offline` accepts it too.
  Undoes a rotation or deactivation for exactly the verifiers that saw it.
- **Evidence:** B: honest log → `valid: false`; truncated log with the newer cached → `valid: true`; then `verify
--offline` → `valid: true`. Store paths overwrite with no comparison to the cache.
- **Fix:** with a verified cached log, accept a new one only if it extends it (contains the cached latest `versionId`
  at the same number, same entry hashes); else keep the cache and report the rewrite. Same in `add_webvh_log`.
- **Issue:** #270 (P1)

### S-3 (medium) core verify, CLI feeds: key picked by `proof.created`, date is `validFrom`

- **Found by:** A3 (A only; re-checked by the merge seat)
- **Where:** `crates/trustgraph-core/src/did/mod.rs:340-342`, `did/proof.rs:117-119`, `credential.rs:247-261`,
  `feed.rs:148-152, 319`; `crates/trustgraph-cli/src/commands.rs:876-883`
- **Impact:** the holder of a rotated-out did:webvh key (or the key of a deactivated DID) signs with `created` before
  the rotation and `validFrom` 2099. The rating outranks every later one by the real owner for the same target and
  content (latest-wins, `record.rs:88-90`), for good; readers see a statement dated after a deactivation; and a feed
  index pulled once with `validFrom` 2099 makes the rollback check reject every genuine index until the follower
  re-follows (that part also needs the feed host). `docs/identity.md:97-103` accepts backdating with a stolen key, not
  forward-dating or a feed lock.
- **Evidence:** `document_for` uses `proof_created(secured)` only; `verify_atom_with_key` requires `validFrom` and
  never compares it with `created`; `pull_one` anchors rollback on `verified.index.updated`.
- **Fix:** for `did:web`/`did:webvh` issuers require `proof.created` and `validFrom <= created + skew`, or pick the
  document at `max(created, validFrom)`. CLI: reject an index whose `validFrom` is later than now plus a skew (routine;
  can be split out to lane b).
- **Issue:** #271 (P1, **owner-action**: the core change alters a verification rule in the human-gated
  `credential.rs`, possibly a protocol change)

### S-4 (medium) CLI feeds: `pull` stores the ETag of an unverified index

- **Found by:** B2 (B only, reproduced; re-checked by the merge seat). A's info I1 saw the same unverified branch.
- **Where:** `crates/trustgraph-cli/src/commands.rs:864-868` (also `:885`), `crates/trustgraph-cli/src/feeds.rs:308-314, 329-334, 361, 372`
- **Impact:** second condition: one pull answered by someone other than the honest host (compromised host or mirror,
  or anyone on the path of a plain-`http://` feed). An unsigned stub with the last (public) `atomsDigest` and
  `ETag: *` is reported `unchanged`, and `*` is saved. Every later pull sends `If-None-Match: *`, which a conforming
  host answers `304`: the follower silently stops receiving new ratings and `replaces` long after the attacker is gone.
  Breaks `docs/feeds.md` ("State is only updated after a feed verifies completely").
- **Evidence:** `pull_one` sets `entry.etag = fetched.etag` and returns before `feed::owner` whenever `fetch` skipped
  the atoms because `unchanged()` matched the digest; no proof or pin runs. B: two later pulls against the honest
  server with new atoms both sent `If-None-Match: *` and reported `unchanged`.
- **Fix:** keep the old ETag on the unverified branch (or verify the index first); store only RFC 9110 entity-tags,
  never `*`.
- **Issue:** #272 (P1)

### S-5 (medium) CLI store: an unsigned copy of an atom blocks the signed record for good

- **Found by:** A4, B4 (both; B reproduced)
- **Where:** `crates/trustgraph-cli/src/store.rs:220, 251, 260`; `crates/trustgraph-core/src/record.rs:38, 44, 111`;
  `crates/trustgraph-cli/src/commands.rs:306-317, 398-408`
- **Impact:** second condition: the victim `trust add`s a file the attacker supplied (README invites adding atoms
  others send you). With the owner's public atoms stripped of proofs in the store, every later `pull` drops the signed
  credentials (`added: false`); they vanish under `--signed-only`, and a stripped `replaces` correction never counts,
  so a withdrawn rating stays current in the lens. Append-only store: lasts until a hand edit.
- **Evidence:** dedup by atom id only; signed and unsigned records share the id. B: pre-seeded home `follow` adds 1 of
  2, `--signed-only` lacks the correction, `lens` shows the withdrawn rating.
- **Fix:** a verified signed record upgrades a stored unsigned one with the same id (append; prefer signed in memory
  and on load).
- **Issue:** #273 (P2)

### S-6 (medium) core did:webvh, bindings: witness checks are cubic in attacker-sized inputs

- **Found by:** A2 (A only; re-checked by the merge seat; cost computed from the code, not measured)
- **Where:** `crates/trustgraph-core/src/did/webvh.rs:440, 631, 651, 655-656, 660-672`; `crates/trustgraph-cli/src/resolver.rs:199-206`; reached from `api.rs:505, 547-551`
- **Impact:** anyone who can publish a did:webvh: a log under 8 MiB with ~10k witnesses and thousands of entries, and a
  `did-witness.json` of ~20k copies of one valid non-witness proof, cost ~2·10¹² string compares and a 10k-entry clone
  per version. The CLI hangs; so does a server calling `verifyWith`/`resolveDid` in Node or WASM with caller-supplied
  logs. The HTTP timeout bounds only I/O. Medium because it reaches the bindings a server would call.
- **Evidence:** `verify_witnesses` runs `required.witnesses.iter().filter(|w| approvals.iter().any(…))` per version;
  every verifying proof is pushed to `approvals` whoever signed it; `witnessed_by` is cloned per version.
- **Fix:** one witness → highest-approved-index map; drop non-witness approvals; share or cap the witness set; verify a
  cached log once per lookup. Core only, not human-gated.
- **Issue:** #274 (P2)

### S-7 (low) CLI feeds state: `pull` undoes a concurrent `unfollow`/`follow`

- **Found by:** A8, B6 (both; B reproduced)
- **Where:** `crates/trustgraph-cli/src/commands.rs:818-848, 721-734, 739-778`; `crates/trustgraph-cli/src/feeds.rs:430-439`
- **Impact:** no attacker directly; a hostile feed widens it by stalling a scheduled pull. An `unfollow` run meanwhile
  is undone and the feed keeps importing; a concurrent `follow` is lost; a rollback mark can move back. Two saves at
  once interleave in the fixed `following.json.tmp` and can install invalid JSON.
- **Fix:** a lock across load-modify-save, reload under it, update only pulled entries; unique temp name (#248).
- **Issue:** #275 (P2); temp-name half added to #248

### S-8 (low) CLI identity: `did webvh rotate` overwrites the committed next key before saving it

- **Found by:** A10 (low); B listed the same lines as a non-security note. Filed as a bug on the director's call.
- **Where:** `crates/trustgraph-cli/src/did.rs:173-179`; `save_identity` `crates/trustgraph-cli/src/home.rs:130-136`
- **Impact:** an error or kill between `:175` and `:178` leaves the committed next key on no disk while the published
  log commits to its hash: the DID can never rotate again, even after a compromise.
- **Fix:** write the active key and the log first, then replace `NAME.next.key.json`; write the identity atomically.
- **Issue:** #276 (P2)

### S-9 (low) CLI output: control characters from a remote host reach the terminal

- **Found by:** A11, B5 (both; B reproduced)
- **Where:** `crates/trustgraph-core/src/feed.rs:370`, `did/mod.rs:66-81`; `crates/trustgraph-cli/src/commands.rs:841, 872`, `resolver.rs:180`, `main.rs:22-33`
- **Impact:** a feed or DID host puts ESC/OSC sequences in a JSON key, the index `issuer` or a `did.json` `id`; stderr
  prints them raw, so the host can hide the "feed is now signed by …" error or fake a success line.
- **Fix:** one escaping helper at every stderr print; refuse non-ABNF characters in DID strings.
- **Issue:** #277 (P2, batch)

### S-10 (low) CLI resolver: `TRUST_DID_TEST_ORIGIN` loopback guard bypassed with userinfo

- **Found by:** A7 (low), B7 (info); both proved the parse
- **Where:** `crates/trustgraph-cli/src/resolver.rs:77-83, 272, 281-288`; `docs/cli.md:33`
- **Impact:** someone who sets one environment variable for the victim's runs (`.envrc`, CI variable) uses
  `http://localhost:@evil.example`: every DID is fetched from `evil.example` over plain http, and forged `did:web`
  credentials verify.
- **Fix:** parse the URI, require `http`, no userinfo, exact loopback host; or compile it for tests only; warn when set.
- **Issue:** #277 (P2, batch)

### S-11 (low) core feeds: one 256 MiB atoms line becomes a ~9 GB `Value` tree before its signature check

- **Found by:** A5 (A only; re-checked by the merge seat)
- **Where:** `crates/trustgraph-core/src/feed.rs:330-337`, `json.rs:114-119`; `crates/trustgraph-cli/src/feeds.rs:21`
- **Impact:** any feed owner (a fresh did:key) reaches a victim who follows or pulls once, and WASM/Node `verifyFeed`:
  ~36× memory blow-up inside the documented limit.
- **Fix:** cap line length before parsing, cap `atomCount`, consider a smaller `ATOMS_LIMIT`.
- **Issue:** #277 (P2, batch)

### S-12 (low) CLI contacts: a `contacts.json` entry named like a DID replaces that DID

- **Found by:** A9 (A only; re-checked by the merge seat)
- **Where:** `crates/trustgraph-cli/src/contacts.rs:37-44, 91-93`; README "Contacts"
- **Impact:** a copied-in `contacts.json` mapping `did:web:alice.example` to Mallory's DID makes `trust rate
did:web:alice.example` sign a rating for Mallory. Breaks README: "DIDs, URLs and anything else with a `:` or `/` are
  never replaced".
- **Fix:** bare-name lookup only for input that passes the name rule; refuse or warn on invalid names at load.
- **Issue:** #277 (P2, batch)

### S-13 (low) core verify: a proof set, or no `created`, picks the latest DID version

- **Found by:** A12 (A only; re-checked by the merge seat: `proof_created` does `secured.get("proof")?.get("created")`,
  which is `None` for an array)
- **Where:** `crates/trustgraph-core/src/did/proof.rs:117-119`; `credential.rs:340-382`; `did/webvh.rs:266-281`
- **Impact:** the "before the DID existed" check is skipped (only the current key benefits), and a genuine
  pre-rotation credential carried in a proof set fails to verify. Related to #90 (proof-array ids).
- **Fix:** take `created` from the selected eddsa-jcs-2022 proof; require it for `did:web`/`did:webvh`. Same change as S-3.
- **Issue:** #271 (folded into S-3's issue, owner-action)

### S-14 (low) CLI keystore: concurrent `key new NAME` without `--force` silently replaces a key

- **Found by:** A13 (A only; re-checked by the merge seat)
- **Where:** `crates/trustgraph-cli/src/home.rs:94-97` (`exists()`), `:250` (`fs::rename` replaces)
- **Impact:** a same-user race (scripts, parallel CI): the first key's DID was printed and may be published, its secret
  is gone. Distinct from #244.
- **Fix:** no-replace install without `--force` (hard link then unlink, or `RENAME_NOREPLACE`).
- **Issue:** #275 (P2, batch)

### Info (report only)

- **S-15 (B8):** `feeds.rs:68-71` checks `path.exists()` before the bare-domain branch, so `trust follow alice.example`
  inside a directory holding `alice.example/` follows the local feed. Weak gain (the author's own DID, a `file://` URL
  shown). Fix: require `./` for a local path that looks like a domain.
- **S-16 (A I2):** the plain-http redirect warning checks only the landed URL (`feeds.rs:346-355, 364`); an https →
  http → https chain sends one plain request unwarned. Privacy only; content is signed.
- **S-17 (A I3, B note):** `resolver.rs:4-6` and `docs/identity.md` say a tampered cache cannot make a forged
  credential verify; for `did:web` only `doc.id` is checked. `cache/did/` is created with default permissions
  (`resolver.rs:260`), and a future `fetched` time counts as fresh (`:184, 202`). Needs local write access.
- **S-18 (A I4):** plain `fs::write` for `contacts.json` (`contacts.rs:46-53`), `dids/NAME.json` (`home.rs:130-136`)
  and `publish`'s fixed `*.tmp` (`commands.rs:712-716`). Added as evidence to #248.
- **S-19 (A I5):** a proof's `expires` is parsed for format only (`credential.rs:375-382`); by design (no clock in
  core) but undocumented next to `docs/protocol.md:180-184`.
- **S-20 (A I6):** any `did:web` issuer makes `trust verify` GET its host; literal IPs are refused, internal DNS names
  are not. Inherent to `did:web`; a docs note.
- **S-21 (B note):** `feeds.rs:47-48` echoes input starting with `@` before userinfo redaction (`@user:pw@host`); the
  user's own terminal only.

## Settled between the reviewers

- A1 = B1 (S-1): same defect, same rating.
- A6 ~ B3 (S-2): A rated low, B medium. **Medium wins:** B reproduced the full path (refetch on a rejected signature
  pulls in the prefix, then `--offline` keeps it), and it undoes a documented rotation/deactivation guarantee with two
  named conditions, which is the scale's medium.
- A4 = B4 (S-5): A rated medium, B low. **Medium wins:** the gain is not weak: it silently defeats a signed `replaces`
  retraction, a documented guarantee, permanently; the second condition (adding a supplied file) is one the README
  invites.
- A7 = B7 (S-10): A low, B info. **Low wins:** a guard weaker than its written promise (`docs/cli.md:33`) with a real
  gain (forged `did:web` credentials verify), behind a strong precondition.
- A8 = B6 (S-7): same, low.
- A10 = B's non-security note (S-8): low; filed as a bug either way.
- A11 = B5 (S-9): same, low. B's `resolver.rs:180` and `feed.rs:370` sources added to A's.
- A I1 folded into B2 (S-4): the same unverified branch; B found the ETag consequence, so it rates medium.
- A I3 and B's cache note folded (S-17).
- A12 (S-13) kept as its own low but filed in S-3's issue: one fix.
- Single-reviewer findings re-checked in the code at `d8f415c` and confirmed: A2 (`webvh.rs:631, 655-656, 663-665`),
  A3 (`did/mod.rs:340-342`, `credential.rs:247-261`, `commands.rs:876-883`), A5 (`feed.rs:330-337`), A9
  (`contacts.rs:91-93`), A12 (`proof.rs:117-119`), A13 (`home.rs:94-97, 250`), B2 (`commands.rs:864-868`,
  `feeds.rs:312, 329-334`), B8 (`feeds.rs:68-71`). None dropped.

## Checked and sound

- **HTTP limits and timeouts (apart from S-1):** connect 15 s, 30 s per read/write, global 300 s per feed file and
  20 s per DID fetch, the global timer surviving redirects (`http.rs:43-56`); `TRUST_HTTP_TIMEOUT`/`TRUST_LOCK_TIMEOUT`
  reject 0, junk and non-UTF-8 (`http.rs:96-104`).
- **TLS and redirects:** ring provider per agent, webpki roots (`http.rs:66-70`); `https_only` checked on every hop
  for DIDs, at most 10 redirects; feeds over http warn (`feeds.rs:300-305, 346-366`).
- **DID to URL:** no IP literals, dot segments or empty segments (`trustgraph-core/src/did/web.rs:190-220`).
- **Passwords in feed URLs (#139, #166, #218):** refused before fetch (`feeds.rs:45-56`), redacted in every printed
  feed (`commands.rs:724-843, 887`); query strings dropped (`feeds.rs:242`); residual shapes documented
  (`feeds.rs:124-127`).
- **Feed integrity (apart from S-4):** owner pin before resolution, every atom's issuer and proof, digest and count,
  all-or-nothing store batch, state moved only after verification (`commands.rs:869-886`, `feed.rs:325-361`,
  `store.rs:250`).
- **Resolver memo and cache (#142; apart from S-2):** keyed by the exact DID, DID URLs refused, failed refetch never
  replaces a success, at most one refetch per run, never offline; cache file named by a CID of the DID with `did`
  rechecked (`resolver.rs:106-153, 238-255`); `doc.id == did` and `issuer == document.id` (`resolver.rs:179`,
  `proof.rs:104-111`).
- **Verify paths (checklist 1):** exactly one eddsa-jcs-2022 `DataIntegrityProof`, `assertionMethod` purpose, key in
  the document's `assertionMethod`, signer equals source (`credential.rs:253-259, 354-374`, `did/mod.rs:259-279`).
- **did:webvh log checks:** SCID, hash chain, version numbers, times, update keys, pre-rotation, portability, nothing
  after deactivation, `ttl` capped (`webvh.rs:405, 543-631`).
- **Key names (#171):** every name argument and `TRUST_KEY` validated; no `/`, `\`, `.`, `:`, NUL, leading `-`
  (`cli.rs:141-181, 675-725`).
- **Key files (#219):** `create_new` temp at 0600 before any byte, sync, rename, cleanup; `keys/` and `dids/` 0700
  (`home.rs:182-295`); secrets printed only by `key export`.
- **Store lock (#213):** `create_new` lock, tail re-read under it, failed batch truncated (`store.rs:68-142, 250-306`);
  `replaces` counts only verified credentials (`commands.rs:398-408`).
- **BOM (#143, #219):** stripped for JSON parsing and key import only, never from hashed bytes (`io.rs:39-80`,
  `feeds.rs:336-341`).
- **NFC/NFD (#223):** test changes only; no runtime security change.

## Not reviewed

- `jose.rs` beyond `signed_at` and `claimed_issuer` (JWT header and `alg` handling); core `keys.rs`, `canonical.rs`,
  `id.rs`, `context.rs` (outside the arc).
- `did/web.rs` past line 260 (punycode, IDNA).
- The WASM and Node wrappers' input handling (slice 6), beyond the `api.rs` entry points in S-6 and S-11.
- Supply chain (slice 5): `install.sh`, `.github/workflows/`, `deny.toml`, npm scripts (outside the arc; #181 open).
- `prompt.rs`, `core/render.rs` beyond `short_id`, the export converters.
- Windows runtime behaviour (reserved names as key names, key file ACLs, lock retry): read only.
- Proxy handling inside ureq, and whether proxy credentials can reach its error text.
- S-6's actual run time and memory (computed, not measured).

## Since last review

First report: nothing to compare. This scope's baseline: `last: — → now: 0/0/6/8/7`.
