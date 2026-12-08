# Security review: lane b arc round #5, 2026-12-08

|                 |                                                                                                                                                                                                                                                                                                                                                   |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Date            | 2026-12-08                                                                                                                                                                                                                                                                                                                                        |
| Commit          | `9987ef73c45e8a96415d8cb0de904bfdf08bb681` (origin/next; the fleet's base is `next`)                                                                                                                                                                                                                                                              |
| Reviewers       | Opus (`opus`, ids A), Sonnet (`sonnet`, ids B), both at high effort; merged by an Opus merge seat                                                                                                                                                                                                                                                 |
| Scope           | Lane b arc security round #5: what landed in `8dba37f..9987ef7`, the files changed by PRs #407 #414 #413 #408                                                                                                                                                                                                                                     |
| Weighted        | CLI `io.rs` (no-follow home and keystore opens, `read_keeping_checked`), `home.rs`, `store.rs` (append and rollback opens), `did.rs` (`key --force` refusal over `replaced-N` logs), `resolver.rs` (the `served` rule, `cache_usable`), `feeds.rs` (`read_local`); `docs/identity.md` and `README.md` promises                                    |
| Method          | Code reading (A alone; B with two slice subagents). A ran a throwaway unit test at the pin with a loopback origin (A1). B ran offline proofs of `trust` built at the pin in throwaway homes on case-insensitive APFS, and `cargo test -p trustgraph-cli --release`. One uid only. No full gate. The merge seat re-read the code for every finding |
| Findings        | critical 0 · high 0 · medium 0 · low 5 · info 3                                                                                                                                                                                                                                                                                                   |
| Previous report | [`2026-12-08-security-review-arc4.md`](2026-12-08-security-review-arc4.md) (`8dba37f`)                                                                                                                                                                                                                                                            |
| Review issue    | none (run on the director's go)                                                                                                                                                                                                                                                                                                                   |

## Summary

No critical, high or medium finding. Both reviewers re-read the code for every arc #4 fix that landed (#413's no-follow
home opens and store append, #414's refusal over `replaced-N` logs, #407's keystore opens, #408's `served` rule), and
every one holds. The top finding is old: arc #4 S-5, the clock bound on the cached did:webvh log. Its tracker (#403)
was closed by #408, but the code still has the clock bound, and both reviewers reproduced the rollback, which now also
rewrites `served` (S-1, #419). The remaining lows are resource-cost and doc-promise gaps: an uncapped local feed read
(S-2, #420), quadratic base58 and punycode parsing in core (S-3 and S-4, #421 and #422, part owner-action), and a link
followed at the stray next key (S-5, #415). Nothing here blocks a release.

## Findings

| Id  | Sev  | Service      | Finding                                                                                     | Found by | Issue      |
| --- | ---- | ------------ | ------------------------------------------------------------------------------------------- | -------- | ---------- |
| S-1 | low  | CLI resolver | A cached did:webvh log dated ahead of the clock is dropped as the rollback floor (arc4 S-5) | A1, B4   | #419       |
| S-2 | low  | CLI feeds    | A followed local feed's files are read with no size cap                                     | A2, B3   | #420       |
| S-3 | low  | Core parsing | Base58 decode has no length cap: quadratic CPU per `updateKeys`, `did:key` or `proofValue`  | B1       | #421, #422 |
| S-4 | low  | Core parsing | Punycode runs on a `did:web` label of any length (quadratic) before the 63-char check       | B2       | #421       |
| S-5 | low  | CLI identity | A link at the stray next key `dids/NAME.next.key.json` is followed; the docs say refused    | B6       | #415       |
| S-6 | info | CLI identity | A dangling link at `keys/NAME.json` passes the update-key refusal                           | B5       | #415       |
| S-7 | info | CLI identity | The replaced-identity scan ignores case on a case-sensitive file system too                 | A3       | report     |
| S-8 | info | CLI resolver | A `--log` suffix the domain never served is reported as the host being stale                | B7       | report     |

### S-1 (low) CLI resolver: a cached did:webvh log dated ahead of the clock is dropped as the rollback floor

- **Found by:** A1 (low), B4 (info, carried over); both reproduced it. Re-checked by the merge seat.
- **Where:** `crates/trustgraph-cli/src/resolver.rs:373` (`(Some(now), _) => verify_webvh(&now.entry).ok()…`),
  `:375` (`served` comes only from that prior), `:511` (`cached` drops the same entry), `:776-779` (`verify_webvh`
  passes `Some(Timestamp::now())`). Contract: `docs/identity.md:238` ("only replaced by a log that extends it") and
  `:276`.
- **Impact:** two conditions. First, the victim's clock is more than 5 minutes behind the cached log's last
  `versionTime` (clock set back, a fresh VM, a dead RTC). Second, a host serves an older or forked log: a stale mirror,
  or a compromised host holding an update key the DID rotated out. The cached log then fails "as of now" and counts as
  no prior. The served log is taken with no warning and written to the cache as `served`. Once the clock is right, the
  honest log no longer keeps `served` and is refused, so the rollback stays. Credentials the rotated-out key signs then
  verify.
- **Evidence:** both reviewers ran it, using a future-dated v2 in the cache to stand in for a slow clock. A: a fork of
  v1 served by a loopback origin was taken, the cache body and `served` became the fork's, and there were no warnings.
  B: re-giving v1 left one cached version, `served` gone and stderr empty, while the control with a past-dated v2 kept
  both versions and warned.
- **Fix:** verify the cached prior without the clock bound when it is only the rollback floor (it was verified as of
  its fetch when written, and the entry is owner-checked). Keep the bound for the newly fetched log. In `cached`, treat
  an entry that fails only the clock check as a refetch prior. Not human-gated.
- **Issue:** #419 (P2). New issue, since #403 is closed and its S-5 comment was not fixed; a pointer was left on #403.
  This is neither #416 (pre-#408 entries with no `served`) nor #418 (double warnings).

### S-2 (low) CLI feeds: a followed local feed's files are read with no size cap

- **Found by:** A2, B3 (both). Re-checked by the merge seat.
- **Where:** `crates/trustgraph-cli/src/feeds.rs:297-306` (`read_local`: `read_to_string`, no `take`), called at
  `:314` and `:316`. The web caps are `INDEX_LIMIT` (`:19`, 1 MiB) and `ATOMS_LIMIT` (`:22`, 64 MiB), and only the
  web path applies them.
- **Impact:** a local user whose feed the victim follows (`docs/feeds.md` allows another user's) replaces
  `atoms.ndjson` with a huge or sparse file. The victim's next `pull` reads all of it before any digest or signature
  check. An out-of-memory kill stops the whole `pull`. Denial of service only.
- **Evidence:** B ran it: a 512 MiB sparse file took the process to about 516 MiB resident before the digest failed.
  #402 added the regular-file and non-blocking checks only.
- **Fix:** read through `take(limit + 1)` with the web limits and refuse past them, naming the file. Say in
  `docs/feeds.md` that the limit applies to any feed. Not human-gated.
- **Issue:** #420 (P2).

### S-3 (low) Core parsing: base58 decode has no length cap

- **Found by:** B1 only. The merge seat re-read the code: no length check comes before `bs58::decode` at
  `keys.rs:247` or `credential.rs:403`, or before `PublicKey::from_multibase` at `did/webvh.rs:444`.
- **Where:** `crates/trustgraph-core/src/did/webvh.rs:444` (each `updateKeys` string),
  `crates/trustgraph-core/src/keys.rs:244-250` (`decode_multibase`, behind `did:key` parsing at `:209-218`),
  `crates/trustgraph-core/src/credential.rs:401-405` (`proofValue`).
- **Impact:** a cost an attacker can run up. A did:webvh host serves a log, under the 8 MiB body limit, whose first
  entry holds one very long `updateKeys` string. Every lookup decodes it before the entry is rejected, and the 20 s
  HTTP timeout does not bound CPU. The failed log is not cached, so every later `pull` pays again and the feeds after
  it wait. A long `did:key` or `proofValue` in a feed line costs under a second per line, multiplied by the line count.
- **Evidence:** B ran `did resolve --offline --log`: 50k characters took 0.43 s, 100k 1.7 s, 200k 6.9 s and 400k
  27.8 s, four times per doubling. Extrapolated to 8 MiB, about 3 hours (not run).
- **Fix:** refuse before decoding. A Multikey is about 48 characters and a signature at most 89. The `updateKeys` cap
  in `webvh.rs` is not human-gated (#421). The cap in `keys.rs` and `credential.rs` is human-gated, so #422 is
  owner-action. Signed bytes, IDs and test vectors do not change.
- **Issue:** #421 (webvh path, P2), #422 (keys.rs and credential.rs, P2, owner-action).

### S-4 (low) Core parsing: punycode runs on a `did:web` label of any length

- **Found by:** B2 only. The merge seat re-read the code: `to_ascii_host` calls `punycode` at
  `did/web.rs:197`, and its nested loop over the input is quadratic. The 253- and 63-character checks run only after it
  (`:202`, `:207`).
- **Where:** `crates/trustgraph-core/src/did/web.rs:190-208`, `:268`.
- **Impact:** a cost an attacker can run up. A `did:web` issuer with one long non-ASCII label, in a credential, a feed
  index or a log's `state.id`, spins during parsing before any fetch. `with_resolved` retries, so the parse runs twice.
- **Evidence:** B ran one `trust verify`: 16k code points took 0.4 s, 32k 1.6 s, 64k 6.5 s and 128k (a 513 KB file)
  25.4 s.
- **Fix:** refuse a label over 63 characters before calling `punycode`, since the encoding is never shorter. Not
  human-gated.
- **Issue:** #421 (P2, batched with S-3's webvh half).

### S-5 (low) CLI identity: a link at the stray next key is followed; the docs say refused

- **Found by:** B6 only (B rated it info). The merge seat re-read the code: `read_a_stray_next_key`
  (`did.rs:510-531`) reads through `io::read_keeping_checked`, which follows links and checks the owner of each link
  and of the target.
- **Where:** `crates/trustgraph-cli/src/did.rs:524`. Contract: `docs/identity.md:382-385` ("no symbolic link is
  followed there either: … a key file … that is one, is refused"). `docs/identity.md:98-99` says only "a link the
  checks refuse", so the two doc passages disagree.
- **Impact:** a doc promise the code breaks, with small gain. It needs a link already inside the caller's `dids/`,
  which is `0700` on use. The owner checks stop another user's target from being copied.
- **Evidence:** B ran it: `did webvh create --force` for a key with no identity followed the link, copied its target to
  `dids/NAME.replaced-1.next.key.json` (`0600`) and removed the link.
- **Fix:** refuse a link there (a no-follow open like `open_keystore_file_unix`), or narrow `docs/identity.md:382-385`.
  Not human-gated.
- **Issue:** #415 (comment; link and owner handling in the keystore opens, the same PR batch).

### Info

- **S-6 (B5):** `did.rs:387` uses `fs::metadata`, which follows a link, so a dangling link at `keys/NAME.json` reads as
  "no key file". `key new NAME --force` then replaces it with no refusal, though the name has a did:webvh log. B ran
  it; nothing is disclosed. The fix is one line (`fs::symlink_metadata`), so it went to #415 with S-5.
- **S-7 (A3):** `replaced_identity_stems` (`did.rs:422-443`, via `strip_key_name` at `:581`) ignores ASCII case
  everywhere. On Linux, `key new alice --force` also reads `dids/Alice.replaced-N.json`, the file of the different
  key `Alice`, and if that log does not verify it refuses `alice`. That fails closed on the caller's own files, so no
  attacker gains anything. The fix (ignore case only where the file system does, or skip another key's invalid log) is
  more than one line, so this is report only.
- **S-8 (B7):** `resolver.rs:390-398`. A log given with `--log` that the domain never served, one version past the
  domain's, is kept over the domain's shorter log, as documented. The warning then says the host served "an older
  copy" and does not name `trust did forget`. Report only: this is a message fix, and the precedence is documented.

### Known, not re-reported

- A user who can write the trust home directory can rename `dids/` or `cache/` away, or swap in an older `cache/`
  (B). #405's text does not cover renames. A mode check on the home (#417) closes the case where the home is
  group-writable, and #405 closes the case where a parent is writable. Evidence went to #405 and #417 as comments.
- Hard links (#415), group- or world-writable home files (#417), pre-#408 cache entries (#416), double warnings and an
  untested `write_cache` check (#418), home parents (#405), the `.REPLACED-` infix (#400), the link-walk race (#379),
  did:webvh proofs × entry size (#309), the key pick by `proof.created` (#271, owner-action), a secret echoed on a bad
  key (#104).

## Settled between the reviewers

- **A1 = B4 (S-1): A rated it low, B info. Low wins.** The code breaks the doc promise at `docs/identity.md:238`. Both
  runs show the rollback, and A's shows it also rewrites `served`, which makes it permanent. That is more than arc #4's
  info. It still needs two conditions (a slow clock and a hostile or stale host), and its gain is that of arc #4's
  lows, so it is not medium. #403 stays closed; S-1 is a new issue (#419), as the director asked. #416 and #418 are
  different defects in the same function.
- **A2 = B3 (S-2): both low.** Folded into one issue. A's "say so in `docs/feeds.md`" is in #420.
- **B1 (S-3): low, not medium.** B's slice subagent proposed medium because one hostile feed stalls `pull` for every
  feed after it. The rubric's medium is "a real defect that needs a second condition" with a loss of data, keys or a
  guarantee. Here the attacker gains no data or key, the victim can unfollow, and the cost ends when the input does.
  That is "a cost an attacker can run up": low. The fix is split by gating: the `webvh.rs` cap closes the worst path
  (about 3 hours per 8 MiB log) without the owner, in #421, and the caps in `keys.rs` and `credential.rs` are #422
  (owner-action). They were not batched in one issue, because an owner-action label would have parked the ungated half.
- **B2 (S-4): low**, batched with S-3's ungated half in #421 (same area, same kind of cap).
- **B6 (S-5): raised from info to low.** The merge seat re-read `docs/identity.md:382-385`. It promises a key file in
  `dids/` that is a link is refused, and the code follows it. The rubric puts "a doc promise the code breaks with small
  gain" at low. Filed on #415, since that issue already asks for the sibling opens in `did.rs` to be checked.
- **B5 (S-6): info, filed anyway.** The fix is one line, and it touches the same function family as S-5.
- **A3 (S-7), B7 (S-8): info, report only.** Neither fix is one line.
- **Single-reviewer findings re-checked in the code at `9987ef7`:** B1 (`webvh.rs:444`, `keys.rs:247`,
  `credential.rs:403`), B2 (`web.rs:190-208`, `:287-300`), B5 (`did.rs:387`), B6 (`did.rs:510-531`,
  `docs/identity.md:98-99, 382-385`), B7 (`resolver.rs:383-416`), A3 (`did.rs:422-443`, `:576-584`). All were
  confirmed and none was dropped.

## Checked and sound

- **No-follow home opens (#413, arc #4 S-1):** `open_home_file_with` → `open_regular_with` (`io.rs:151-157`,
  `:193-215`) sets `O_NOFOLLOW | O_NONBLOCK`. It maps every open failure through `refuse_home_open` (`:222-227`), and
  checks the file type and owner on the handle. Contacts (`contacts.rs:42`), `following.json` (`feeds.rs:453`), the
  store read, `refresh` and the copies file (`store.rs:264-269`, `:344`, `:568`) and DID cache entries all go through
  it. A live or dangling link is refused before any save (A, B).
- **Store append and rollback (#413, arc #4 S-2):** `store.rs:734-736` and `:750-752` open with the same checks before
  any write. A dangling link gets `ELOOP`. A FIFO with no reader gets `ENXIO`, and one with a reader is refused on
  `fstat`. A directory is refused. The lock is `create_new` (`store.rs:170`) (A, B).
- **Keystore opens (#407, arc #3 S-6):** `open_keystore_file_unix` (`io.rs:289-328`) opens `keys/` and `dids/` with
  `O_DIRECTORY|O_NOFOLLOW`, then `openat` with `O_NOFOLLOW|O_NONBLOCK`. It checks type and owner on the handle, and the
  directory's owner even when the file is missing. `list_keys` skips a link or another user's file
  (`home.rs:229-235`). Apart from S-5 (A, B).
- **`key --force` refusal (#414, arc #4 S-3, S-4):** it holds the identity lock (`did.rs:354`), and reads the current
  log and every `NAME.replaced-N.json` (`alice`, `Alice` and `ALICE` all refused on APFS, B, run). It fails closed on
  an invalid log or a key file that will not load. The multi-step paths A walked each keep every update key on disk.
  Apart from S-6 and S-7.
- **The `served` rule (#408, arc #3 S-4):** `resolver.rs:331-426`. `keeps_served` matches a hash-chained
  `versionId`, so it pins the whole prefix. `served` only moves forward along logs that keep it. A domain fork of a
  domain log is refused. A given log must extend both S and C. The read, check and write all happen under the per-DID
  lock. Apart from S-1, S-8 and #416 (A, B).
- **Cache directories (#408, #405 in part, #406):** `cache_usable` runs before any directory is made
  (`resolver.rs:344-351`, `:550`). A linked `cache/` and a home another user owns are refused. `cache_path` is a CID of
  the DID, and `entry.did == did` is checked (A, B).
- **Local feed reads (#407, #402):** a FIFO or device is refused on the handle. Owners are deliberately not checked,
  as documented. Apart from S-2.
- **Fetch bounds:** the 8 MiB body and 20 s total limits hold, and entry proofs and witnesses are capped. Apart from
  S-3, S-4 and #309 (B).
- **Secrets:** no new path prints, loosens or destroys a key, and new copies are `0600` (#104 aside) (B).
- **Signing-gated files:** `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs`, `test-vectors/` and
  `schema/v1/context.jsonld` are unchanged in `8dba37f..9987ef7`. The only dependency change is `rustix` gaining its
  `fs` feature (A).

## Not reviewed

- Anything that needs a second uid (links, files and directories another user owns). Those paths were read, and the
  crate's `AsUser` tests cover them. Linux behaviour (`O_PATH` branch, `fs.protected_symlinks`,
  `fs.protected_hardlinks`). Windows.
- `http.rs` (redirects, private addresses), the web-fetch half of `feeds.rs`, `jose.rs` key selection, core JSON
  limits, and core `did/` beyond the clock check and S-3 and S-4. All are unchanged in this arc.
- `ReplacedIdentity::copy_kept` / `finish` and `KeptKeys` (unchanged in this arc).
- The WASM and Node wrappers. S-3 and S-4 would also block a JS host; that was read, not run.
- Supply chain and release.
- Total memory across many resolved DIDs in one run (arc #4, still unconfirmed).
- Older report-only items: arc #3 S-10, 2026-12-08 S-8 and S-9.

## Since last review

Compared with [`2026-12-08-security-review-arc4.md`](2026-12-08-security-review-arc4.md) at `8dba37f`.

- **Fixed** (issue closed, and A, B or the merge seat re-read the code at `9987ef7`):
  - Arc #4 S-1 (#409) and S-2 (#410), by #413: no-follow opens for home files and the store append. Hard links are
    still open (#415), and so are write bits (#417).
  - Arc #4 S-3 and S-4 (#411), by #414: the refusal reads the `replaced-N` logs and refuses a key file that does not
    load. A dangling link is still open (new S-6).
  - Arc #3 S-4 (#403), by #408: the `served` rule.
  - Arc #3 S-6 (#390), by #407: the keystore opens refuse links and other users' files on reads.
  - #402 (FIFO in a local feed) and #404 by #407; #406 by #408.
- **Still open:**
  - Arc #4 S-5 is now S-1 (#419). #403 was closed, but the line still has the clock bound. Open for 2 reviews.
  - 2026-12-07 S-3 and S-13: #271 (owner-action), still open after 5 reviews. Not re-checked.
  - Arc #3 S-10 (report only): open for 3 reviews. 2026-12-08 S-8 and S-9 (report only): open for 4 reviews. Not
    re-checked.
- **New:**
  - S-2: old code, newly found. The cap was never on the local path; #407 (#402) rewrote `read_local` without adding
    it.
  - S-3, S-4: old core code, newly found.
  - S-5: old code (`read_keeping_checked`) under a promise that #407 made new in `docs/identity.md`.
  - S-6: new code (#414's `fs::metadata` check).
  - S-7: new code (#414's case-insensitive scan).
  - S-8: new code (#408's warning text).
- **Regressed:** none.

`last: 0/0/2/1/2 → now: 0/0/0/5/3`

Last report's "not reviewed" items covered this time: origin/next past `8dba37f`, and open PRs #407 and #408 (now
merged, read whole). The store append's FIFO swap after `Store::open` is now refused on the handle (`store.rs:734`).
Anything needing a second uid is still read, not run.
