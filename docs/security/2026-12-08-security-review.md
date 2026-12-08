# Security review: lane b arc round #2, 2026-12-08

|                 |                                                                                                                                                                                                                                                                                          |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Date            | 2026-12-08                                                                                                                                                                                                                                                                               |
| Commit          | `6a91ce26f09a4390470093f9dbfcd91f6cca812e` (origin/next; the fleet's base is `next`)                                                                                                                                                                                                     |
| Reviewers       | Opus (`opus`, ids A), Sonnet (`sonnet`, ids B), both at high effort; merged by an Opus merge seat                                                                                                                                                                                        |
| Scope           | Lane b arc security round #2: what landed in `d8f415c..6a91ce2`, the files changed by PRs #265 #280 #281 #282 #285 #286 #290 #293 #298 #299 #302 #312 #321 #322 #323                                                                                                                     |
| Weighted        | CLI `store.rs`, `resolver.rs`, `http.rs`, `feeds.rs`, `io.rs`, `commands.rs` (add, lens, publish, follow, pull), `contacts.rs`, `table.rs`, `did.rs`, `home.rs`, `main.rs`, `cli.rs`; core `record.rs` (`Supersession::keeps`), `feed.rs`, `did/mod.rs`, `did/webvh.rs`, `api.rs::graph` |
| Method          | Code reading (A with three slice subagents, B alone); offline proof runs of `trust` built at `6a91ce2` in throwaway homes with local file feeds (A for A1 and A2, B for B1–B3 and B5). No network, no test suite run. The merge seat re-read the code for every single-reviewer finding  |
| Findings        | critical 0 · high 0 · medium 3 · low 2 · info 6                                                                                                                                                                                                                                          |
| Previous report | [`2026-12-07-security-review.md`](2026-12-07-security-review.md) (`d8f415c`)                                                                                                                                                                                                             |
| Review issue    | none (run on the director's go)                                                                                                                                                                                                                                                          |

## Summary

No critical or high finding, and every fix from the last round that was re-read holds (12 of 14 filed findings, plus
S-18; S-3 and S-13 still open in #271). The arc's new rule that the store keeps every signed credential of an atom (#296, in
#299) opened the two top findings: anyone can append a junk member to a withdrawn credential's proof and revive it in
the lens and in the author's own `publish` (S-1, #341, P1), and many copies of one atom make every store command
quadratic for good (S-2, #342). Third: feed verification clones the owner's DID document for every line (S-3, #343).
Do not ship the lens's `replaces` retraction as a guarantee until S-1 is fixed.

## Findings

| Id   | Sev    | Service                    | Finding                                                                    | Found by | Issue     |
| ---- | ------ | -------------------------- | -------------------------------------------------------------------------- | -------- | --------- |
| S-1  | medium | CLI store, lens; core lens | A junk member in a proof set revives a withdrawn credential                | A1, B1   | #341 (P1) |
| S-2  | medium | CLI store                  | Many credentials for one atom make every store command quadratic, for good | A2, B2   | #342      |
| S-3  | medium | core feeds, bindings       | The owner's DID document is cloned or re-parsed for every atom line        | A3       | #343      |
| S-4  | low    | CLI identity               | `did webvh create --force` destroys the current DID's committed next key   | B3, A6   | #344      |
| S-5  | low    | CLI resolver               | A `--log` log is trusted online, without the domain, for its own `ttl`     | A4       | #344      |
| S-6  | info   | docs                       | "A signature dated after a deactivation is always rejected" overstates     | A5       | #344      |
| S-7  | info   | CLI keystore               | `write_new` fails the command on a directory sync error instead of warning | A7       | #344      |
| S-8  | info   | CLI output                 | Zero-width and other invisible format characters are not escaped           | A8       | —         |
| S-9  | info   | CLI feeds, docs            | A feed host can redirect a fetch to an internal `http://` host             | A9       | —         |
| S-10 | info   | CLI resolver               | The rollback warning advises `did forget` even for a plain truncation      | B4       | #344      |
| S-11 | info   | CLI output                 | `error` strings in stdout JSON carry C1 and bidi characters raw            | B5       | #344      |

### S-1 (medium) CLI store, lens and publish; core lens: a junk member in a proof set revives a withdrawn credential

- **Found by:** A1, B1 (both; both reproduced)
- **Where:** `crates/trustgraph-cli/src/store.rs:255-260` (`is_new`), `:265-280` (`keep`), `:403-408` (`adds_to`);
  `crates/trustgraph-cli/src/commands.rs:427-461` (`not_replaced`), `:727-744` (`publish` ships a live credential);
  `crates/trustgraph-core/src/record.rs:118-133` (`Supersession::keeps`); core `api.rs` `graph`. Root, human-gated:
  `credential.rs:271-273` (the credential ID hashes the whole document, proof set included) and `:317-361` (proofs of
  other suites are ignored, as `docs/protocol.md:181-183` requires)
- **Impact:** anyone who has a copy of a credential its issuer later withdrew (feeds are public) sends C1′, which is C1
  with its proof turned into a proof set holding one extra, foreign member. No key is needed; it verifies, has the same atom ID and a new credential
  ID that no `replaces` names. Second condition: the victim runs `trust add` on the file (the README invites it, as in
  2026-12-07 S-5). Since #299 the store keeps C1′ as another signed credential and the lens keeps the atom while any
  credential is unreplaced: the withdrawn rating is current again, with or without `--signed-only`, for good. If the
  victim is the author, `trust publish` ships C1′ in the author's own signed feed and every follower's lens counts it;
  a junk member over 64 KiB makes `publish` fail for the whole feed. The WASM and Node lens over caller-sent items has
  the same property. Breaks protocol §6 ("A replaced credential is ignored whatever its timestamp") and
  `docs/cli.md:144-152`.
- **Evidence:** both reviewers, offline: C1 rated, C2 `--replaces` C1, the lens shows only the correction;
  adding C1′ gives `added: true`, the same `id` and a new `credentialId`;
  the lens shows the withdrawn rating again; `publish` writes the two-proof C1 into `atoms.ndjson`; a fresh follower
  sees it (A: `https://wrong.example score 0.9 hops 2`). B: a 70,000-byte junk member gives `error: invalid feed: atom
1: it is longer than 65536 bytes` on `publish`.
- **Fix:** in the CLI store and core `record.rs` (not human-gated): treat credentials with the same `eddsa-jcs-2022`
  `proofValue` as one signature; key the store's extra credentials and batch by it; withdraw every credential with the
  signature `replaces` names; store and publish one per signature (or refuse any `proof` that is not a single object).
  Same in `api::graph`. Protocol §6 should name the signature, not the artifact: a design note on #90.
- **Issue:** #341 (P1). Root: #90 (evidence added).

### S-2 (medium) CLI store: many credentials for one atom make every store command quadratic, for good

- **Found by:** A2, B2 (both; both measured; two of A's slices found it independently)
- **Where:** `crates/trustgraph-cli/src/store.rs:55` (`others: HashMap<ContentId, Vec<Json>>`), `:198-208` (every
  `open` runs `keep` for every line), `:255-260` (linear whole-JSON scan), `:324-334` (linear batch check);
  `crates/trustgraph-core/src/feed.rs:367-377` (a feed may repeat an atom ID; only `build` drops repeats)
- **Impact:** the owner of any feed the victim follows or pulls once (a fresh did:key will do), or anyone whose file the
  victim `trust add`s, sends one atom as about 80–90k lines (re-signed with fresh `created` values, or S-1's keyless
  copies), all within the 64 MiB and `atomCount` caps. Every later `query`, `lens`, `add`, `rate`, `pull`, `publish` and
  `follow` costs about N²/2 compares: minutes to hours per command, until a hand edit. Unfollowing does not help.
- **Evidence:** A (debug, `add`): `query` 14.7 s at N = 2,500, 57 s at N = 5,000. B (release): `query` 0.5, 2.2, 8.7,
  35.6 s at N = 2k, 4k, 8k, 16k; a real signed 8,000-line feed: `follow` 17.4 s, then 8.5 s per `query`. Doubling N
  quadruples the time.
- **Fix:** a hash set per atom (by `proofValue` or credential ID) in `keep` and the batch; a per-atom cap with a
  warning; optionally `feed::verify_with` refuses two lines with one atom ID. S-1's rule removes the free variants, but
  an owner can still sign one atom many times, so the index is needed either way.
- **Issue:** #342 (P2)

### S-3 (medium) core feeds, bindings: the owner's DID document is cloned or re-parsed for every atom line

- **Found by:** A3 (A only; re-checked by the merge seat: `feed.rs:392` calls `owner.document_for(json)` per line;
  `did/mod.rs:331-334` returns `(**doc).clone()`; `webvh.rs:339` and `did/mod.rs:201-202` run
  `serde_json::from_value(json.clone())`)
- **Where:** `crates/trustgraph-core/src/feed.rs:369-377, 392`; `crates/trustgraph-core/src/did/mod.rs:188-204,
331-334`; `crates/trustgraph-core/src/did/webvh.rs:324-340`; `crates/trustgraph-cli/src/resolver.rs:39` (8 MiB cap)
- **Impact:** the owner of a followed or pulled feed (`did:web:evil.example` or a did:webvh) serves an 8 MiB did.json
  of about 4 million small values (kept in `extra`) and about 90k copies of one valid atom line. Every line clones about
  128 MB: tens of minutes to over an hour of CPU per pull, paid again on every pull if the last line is bad, and twice
  for a cached owner (refetch after failure, `resolver.rs:113-123`). Other followed feeds wait. A server calling
  `verifyFeedWith`/`verifyWith` hangs the same way, which makes it medium (2026-12-07 S-6's precedent); CLI only, it
  would be low.
- **Evidence:** read in the code; the cost is computed, not measured. The per-line call already existed at `d8f415c`
  and was missed then.
- **Fix:** `document_for` returns a borrowed document for `Document`; parse each did:webvh version's document once
  (memoised in `DidLog`); optionally cap unknown members. Core only, not human-gated. Related: #309.
- **Issue:** #343 (P2)

### S-4 (low) CLI identity: `did webvh create --force` destroys the current DID's committed next key

- **Found by:** B3 (low, reproduced), A6 (info); see "Settled"
- **Where:** `crates/trustgraph-cli/src/did.rs:144-149` (`NAME.next` replaced at `:146`, before `publish` at `:148`
  and `save_identity` at `:149`), `:236` (`rotate` deletes `NAME.next` when the new DID has no pre-rotation);
  `home.rs:153-155`
- **Impact:** no attacker. With `--prerotate`, a failed or killed `create --force` leaves the old identity current but
  deletes the only copy of the key its log commits to: the DID can never rotate again, even after a compromise. On
  success, the replaced DID (still published) loses its committed key the same way. Same shape as 2026-12-07 S-8
  (#276), which fixed `rotate` only.
- **Evidence:** B: `create --prerotate`, then `create --domain example.org --prerotate --force -o adir` fails with "Is
  a directory"; `rotate` then fails: "update key … was not committed to in the previous nextKeyHashes".
- **Fix:** write the new next key to a pending name, publish and save, then rename; move the old `NAME.next` aside
  rather than overwrite or delete it.
- **Issue:** #344 (P2, batch)

### S-5 (low) CLI resolver: a `--log` log is trusted online, without the domain, for its own `ttl`

- **Found by:** A4 (A only, from the identity slice; re-checked by the merge seat: `add_webvh_log` caches with
  `fetched: Timestamp::now()` at `resolver.rs:238`; freshness reads `log.parameters().ttl` at `:210-212`; `webvh.rs:463`
  allows up to `1 << 31`)
- **Where:** `crates/trustgraph-cli/src/resolver.rs:209-212, 234-241, 334`; `crates/trustgraph-core/src/did/webvh.rs:458-465`
- **Impact:** Mallory builds her own log for `did:webvh:<her SCID>:bigbank.com` with `"ttl": 2147483648`; the victim
  resolves it with `--log` on her file (`docs/identity.md:183, 197`). Every online `verify`, `add` or
  `pull` then uses it for about 68 years, and bigbank.com is never asked, so atoms under a DID naming bigbank.com verify
  although that host never served the log. Social engineering for a naming spoof (bigbank's real DID is untouched); it
  breaks "Tied to a domain: Yes" (`docs/identity.md:28`). An honest issuer's large `ttl` also delays when a rotation or
  deactivation is seen online.
- **Fix:** cache a `--log` entry as not yet checked against the domain (`fetched` at the epoch); cap the cache TTL (for
  example 1 day); say in `docs/identity.md` that `--log` proves the history, not the domain.
- **Issue:** #344 (P2, batch)

### Info

- **S-6 (A5):** `docs/identity.md:113` says "A signature dated after a deactivation is always rejected". That holds
  only against a log that already holds the deactivation: a cached pre-deactivation log is used for its `ttl` online
  and at any age offline, and only a failed signature triggers a refetch (`resolver.rs:113-123, 334`;
  `webvh.rs:324-336`). Reword; S-5's TTL cap narrows the gap. In #344.
- **S-7 (A7):** `write_new` returns `sync_parent`'s error directly (`io.rs:236, 261`), not through `synced()`
  (`io.rs:193-204`). On a file system that cannot sync a directory, `key new`/`key import` install the key, then exit
  with an error and never print the DID; a retry says the key exists. `docs/identity.md:294-296` promises a warning.
  One-line fix, in #344.
- **S-8 (A8):** `escape_controls` (`io.rs:86-92`) handles Cc and the bidi controls but not invisible format characters
  (U+200B–U+200D, U+2060, U+FEFF, U+2028/2029, tag characters U+E00xx): `https://bank.example\u{200b}` shows like the
  real one in tables. Hardening, no broken promise; escaping ZWJ has a cost (emoji names). Report only. The dot/mermaid
  bidi part is #327 (closed since).
- **S-9 (A9):** feed agents are built with `https_only(false)` (`feeds.rs:315`), so a feed host can redirect a fetch
  to `http://192.168.0.1/…`: a blind GET without credentials. The feed version of 2026-12-07 S-20; `docs/feeds.md`
  covers the https → http warning but not redirects to internal hosts. Report only (a docs note).
- **S-10 (B4):** the rollback warning (`resolver.rs:293-301`) advises `trust did forget` even when the host served a
  strict prefix of the cached log; a user who follows it accepts the rolled-back log. When the cached log extends the
  fetched one, leave out the advice. One condition, in #344.
- **S-11 (B5):** `trust pull`'s stdout JSON `error` (`commands.rs:940-942`; also `trust verify`'s, `resolver.rs:434,
475`) carries C1 and bidi characters from a feed host raw; serde_json escapes only C0 and the stderr line is escaped.
  Reproduced by B. Pass the field through `escape_controls`; in #344.

### Known, not re-reported

- `key import` of a whole key file, and a corrupt key file on every load (`home.rs:215-217`), print the secret: #104
  (the load path added as evidence).
- Unescaped contact names in the `trust rate` prompt: #328, and `lens` dot/mermaid bidi: #327 (both closed since).
- Link following in `did publish -o` and `publish -o DIR`: #333, #332. Windows lock and ACL behaviour: #334.
- The proof-set credential ID: #90, S-1's root.

## Settled between the reviewers

- A1 = B1 (S-1): same defect, same rating, both reproduced. B's 64 KiB `publish` failure added to A's path.
- A2 = B2 (S-2): same, medium. Both measured; B's release-build numbers and real 8,000-line feed added to A's.
- B3 + A6 (S-4): B rated low, A info. **Low wins:** B reproduced a permanent loss of the ability to rotate on a plain
  write failure, the same consequence 2026-12-07 S-8 rated low. A6's success-path variant (the replaced DID's key)
  folded in.
- A3 (S-3), A4 (S-5), A5, A7, A8, A9, B4, B5: one reviewer each. The merge seat re-read the cited lines at `6a91ce2`
  for all of them and confirmed each (`feed.rs:392`, `did/mod.rs:201-202, 331-334`, `webvh.rs:339, 463`,
  `resolver.rs:210-212, 238, 293-301`, `io.rs:86-92, 236, 261`, `feeds.rs:315`, `commands.rs:940-942`). None dropped.
- B's two notes without an attacker path (`--signed-only` judges only the record's own credential, `commands.rs:381-395`;
  `rotate` takes no lock, `did.rs:162-237`) are not counted; the first is a correctness note for #341's fix to cover.

## Checked and sound

- **HTTP body limits (2026-12-07 S-1, #280):** every body goes through `http::read_body` (`http.rs:122-134`), whose
  `take(limit + 1)` counts decoded bytes (ureq 3.5.0 `as_reader()`); callers `feeds.rs:399`, `resolver.rs:401`.
- **did:webvh cache rollback (S-2, #281, #322):** `extends` compares every cached `versionNumber` and `versionId`
  (`resolver.rs:504-511`); fetch, TTL expiry, refetch and `--log` all go through `store_webvh` under `<cid>.json.lock`
  (`:266-310`); a rejected fork returns the cached log (`:155-158`); `verify_witnesses` fails the whole log rather than
  truncating it (`webvh.rs:759-840`).
- **Future-dated index (S-3 CLI half, #282):** an index more than 300 s ahead is refused before any state is stored; a
  stored future date is ignored (`commands.rs:1000-1020`).
- **ETag (S-4, #281):** the unchanged branch keeps nothing (`commands.rs:984-989`); only RFC 9110 entity-tags are
  stored or sent (`feeds.rs:316, 366-376, 393-398`); the ETag is set only after full verification (`commands.rs:1027`).
- **Signed upgrade (S-5, #285):** an unsigned record never takes a signed one's place, in either order and within a
  batch (`store.rs:255-280, 403-408`); unsigned atoms cannot `replaces` (`commands.rs:406`). Apart from S-1 and S-2.
- **Witness cost (S-6, #286, #302, #312):** at most 256 witnesses and 16 proofs per entry (`webvh.rs:45, 53, 495-504,
631`); a linear witness check that skips non-witness proofs first; a cached log verified once per lookup
  (`resolver.rs:204-229`).
- **Local state races (S-7, S-14, #293):** `Following::update` holds a `create_new` lock across load, change and save;
  `save_pulled` replaces only entries still as found; `follow`/`unfollow` run under the lock (`commands.rs:814-868,
957-970`); a key without `--force` is installed by hard link and never replaces a file (`home.rs:93-110`,
  `io.rs:229-262`).
- **Rotate order (S-8, #290):** every key stays on disk; a retired key is never replaced by a different one; recovery
  picks up `retired-N` and `next.pending` (`did.rs:162-249`).
- **Terminal escapes (S-9, #298, #321):** DIDs with control characters are refused (`did/mod.rs:66-71`); the final
  error line, pull errors and stored-check warnings are escaped (`main.rs:35`, `commands.rs:390, 409-412, 449-452,
939`); table cells and names are escaped (`table.rs:13-46`). Apart from S-8 and S-11.
- **Test origin (S-10, #298):** `is_loopback_origin` requires `http`, an exact loopback host, no `@`, no path
  (`resolver.rs:492-499`).
- **Feed line limits (S-11, #298, #323):** line length (64 KiB) and line count (`atomCount ≤ 1,000,000`) are checked
  before any line is parsed (`feed.rs:337-365`).
- **Contacts (S-12, #298, #321):** only name-shaped input is looked up bare; invalid names label nothing; the load
  warning escapes them (`contacts.rs:41-47, 91-122`, `cli.rs:729-731`).
- **Atomic writes (S-18, #265, #293, #322):** `contacts.json`, `dids/NAME.json`, `following.json`, the DID cache and
  `publish` outputs go through `write_atomic` (`io.rs:129-186`); temp files are `create_new`, unique, 0600 for secrets,
  synced and cleaned up (`io.rs:280-317`); `keys/` and `dids/` are 0700 (`home.rs:225-255`).
- **Store locks:** `create_new`, never follow a symlink, removed only by the run that made them, stale locks reported
  not deleted; a failed batch is cut back (`store.rs:82-169, 355-371`).
- **`did forget`:** DID URLs refused; the cache path is a CID of the DID (`did.rs:99-106`, `resolver.rs:345-356`).
- **`publish`:** each shipped credential is re-verified against the key's own DID document (`commands.rs:745-755`).
  S-1's copy passes, because its signature is genuine.
- **Signing-gated files:** `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs`, `test-vectors/`, `schema/`, `deny.toml`,
  `install.sh` are unchanged in `d8f415c..6a91ce2`. New dependencies: `libc` (Unix errno constants) and `flate2` (tests
  only), both already in the graph; serde gains `rc`.

## Not reviewed

- Core `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs` beyond the proof-set and credential-ID lines in S-1
  (human-gated, outside the arc); `jose.rs`, `context.rs`.
- `did/web.rs` past parsing (whether percent-encoding escapes bidi characters in a path segment).
- The WASM and Node wrappers beyond the `api.rs` entry points in S-1 and S-3; `api.rs` beyond `graph`.
- Core did:webvh changes from lane a (#286, #302, #312) beyond A's verify paths; #309 not re-checked.
- Supply chain (`install.sh`, workflows, `deny.toml`, `check-action-pins.sh`, `check-ci-checks.sh`, `pack-wasm.mjs`).
- S-3's real run time (computed); S-2 measured only up to N = 16,000; whether core `graph.lens` is itself super-linear
  in credentials per atom.
- The `convert` output formats (CSV, labels) for bidi characters; the arc's new tests; Windows runtime behaviour.
- origin/next past `6a91ce2`.

## Since last review

Compared with [`2026-12-07-security-review.md`](2026-12-07-security-review.md) at `d8f415c`.

- **Fixed** (issue closed and the code re-read at `6a91ce2` by A or B):
  - 2026-12-07 S-1 (#269) by #280.
  - S-2 (#270) by #281, with the lock of #322.
  - S-4 (#272) by #281.
  - S-5 (#273) by #285.
  - S-6 (#274) by #286, with #302 and #312.
  - S-7 (#275) and S-14 (#275) by #293.
  - S-8 (#276) by #290.
  - S-9, S-10, S-11, S-12 (#277) by #298, with #321 and #323.
  - S-18 (#248) by #265, #293 and #322.
- **Still open:**
  - S-3 (#271, owner-action, P1): open for 2 reviews. The CLI half (a future-dated index) is fixed by #282 and sound;
    the core half (key picked by `proof.created`, date is `validFrom`) is unchanged in human-gated `credential.rs`.
  - S-13 (#271): open for 2 reviews, same issue.
- **New:**
  - S-1 and S-2: new code. #299 (#296) made the store keep every signed credential per atom.
  - S-3: old code newly found (the per-line call existed at `d8f415c`).
  - S-4: old code (the `create --force` path), newly found; the same shape as the old S-8.
  - S-5, S-6: the `--log` route and TTL freshness are old code. #281 rewired them, and this review found them.
  - S-7: new code (`write_new`, #293).
  - S-8: old code; the escaping helper is new (#298, #321).
  - S-9: old code, the feed side of the old S-20.
  - S-10: new code (the warning, #281).
  - S-11: old code. #321 escaped the stderr line, not stdout.
- **Regressed:** none. S-1 and S-2 break the lens and store guarantees that 2026-12-07 S-5's fix restored, but through
  a different path (signed against signed, not unsigned against signed), so they are counted as new.
- **Not re-checked:** S-15, S-16, S-17, S-19, S-20, S-21 (info, no issue).

`last: 0/0/6/8/7 → now: 0/0/3/2/6`

Last report's "not reviewed" items covered this time: none in full. The WASM and Node wrappers were reached only
through the `api.rs` entry points of S-1 and S-3, and `did/web.rs` only for parsing.
