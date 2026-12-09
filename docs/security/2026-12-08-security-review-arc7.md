# Security review: lane b arc round #7, 2026-12-08

|                 |                                                                                                                                                                                                                                                                                                                                                                                               |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Date            | 2026-12-08                                                                                                                                                                                                                                                                                                                                                                                    |
| Commit          | `21bfb778fc3b7f05eeed401be534d920cc9b8441` (origin/next; the fleet's base is `next`)                                                                                                                                                                                                                                                                                                          |
| Reviewers       | Opus (`opus`, ids A), Sonnet (`sonnet`, ids B), both at high effort; merged by an Opus merge seat                                                                                                                                                                                                                                                                                             |
| Scope           | Lane b arc security round #7: what landed in `6fe839d..21bfb77`, the lane b PRs #436 #437 #445 #448 #449 #458 #463 (lane a's core `did/` changes read only where the resolver reaches them)                                                                                                                                                                                                   |
| Weighted        | CLI `resolver.rs` (#445: a refused did:webvh entry fails the lookup; #436: the offline clock message), `io.rs` (#448, #458, #463: the `check_home` walk, `noowners`, `in_the_way`), `home.rs` (`create_private_dir`, `list_keys`), `store.rs` (lock and append modes); the `did.rs`, `feeds.rs`, `http.rs` diffs                                                                              |
| Method          | Code reading (A read the hot files whole; both ran two slice subagents and re-read each note). Both ran `trust` built at the pin in throwaway homes on case-insensitive APFS, and on an APFS image mounted `noowners`; B ran the resolver costs through a loopback origin. A ran 96 unit tests. One uid only. No full gate. The merge seat re-read the code for every single-reviewer finding |
| Findings        | critical 0 · high 0 · medium 0 · low 3 · info 5                                                                                                                                                                                                                                                                                                                                               |
| Previous report | [`2026-12-08-security-review-arc6.md`](2026-12-08-security-review-arc6.md) (`6fe839d`)                                                                                                                                                                                                                                                                                                        |
| Review issue    | none (run on the director's go)                                                                                                                                                                                                                                                                                                                                                               |

## Summary

No critical, high or medium finding. Every arc #6 fix that landed holds: S-1 (#438, by #445), S-3 and S-4 (#440, by
#448), S-5 (#441, by #447), S-6 (#442), S-7 to S-9 (#443, by #449). The top finding, S-1 (low, #468), is in #445's
own message: a refused did:webvh cache entry's error offers `trust did forget`, which drops the floor #445 keeps. S-2
and S-3 (low, #469) are old resolver costs a `did:web` host runs up: gigabytes of memory, or a multi-MiB error per
credential. Nothing must wait on a fix; #439 (macOS ACLs, medium) is still open.

## Findings

| Id  | Sev  | Service      | Finding                                                                                  | Found by | Issue  |
| --- | ---- | ------------ | ---------------------------------------------------------------------------------------- | -------- | ------ |
| S-1 | low  | CLI resolver | A refused did:webvh cache entry's error offers `trust did forget`, which drops the floor | A1, B4   | #468   |
| S-2 | low  | CLI resolver | The run memo keeps every resolved document, with no total bound                          | B1       | #469   |
| S-3 | low  | CLI resolver | A hostile `did.json` gives a multi-MiB error, repeated for every credential              | B2       | #469   |
| S-4 | info | CLI resolver | The `lstat` that tells a refused entry from a miss fails open                            | A2       | #468   |
| S-5 | info | CLI resolver | A refused cache entry is read again for every credential                                 | B5       | #468   |
| S-6 | info | CLI resolver | An unparsable or unverifiable did:webvh entry is replaced silently, losing its floor     | A3       | report |
| S-7 | info | CLI home     | A `..` after a missing component leaves the home itself unchecked for one run            | B3       | #379   |
| S-8 | info | CLI resolver | A linked `cache/did` has only its target directory checked, not its path or volume       | B6       | report |

### S-1 (low) CLI resolver: a refused did:webvh cache entry's error offers `trust did forget`, which drops the floor

- **Found by:** A1 (low) and B4 (info), both.
- **Where:** `crates/trustgraph-cli/src/resolver.rs:502-507` (the refusal arm in `cache_file` and its message),
  `:614-621` (`forget`), `:390-391` (no cached entry, so no prior and no `served`); the unit test that pins the
  wording, `:2179-2183`. Docs: `docs/identity.md:240-245`.
- **Impact:** the arc #6 S-1 actor: a local user who can search down to the victim's `cache/did/` (a `--home` or
  `TRUST_HOME` under a `0750 staff` `~` or in a shared place; the default home under `~/Library` is out of reach),
  adds a second hard link to an entry, and also controls the DID's host and holds an update key the DID rotated out.
  Since #445 the victim's lookup fails closed, as it should. But the error names one command, `trust did forget
{did}`. A victim who runs it removes the entry; the next online lookup takes the host's fork with no prior and
  writes it as `served` (`:444-450`). That is arc #6 S-1's outcome, one step later.
- **Evidence:** both read it end to end. `did_forget_drops_a_cached_log_the_honest_one_does_not_extend`
  (`tests/did.rs:665-696`) shows that after `forget` the next lookup takes whatever the host serves. #344 removed the
  same advice from the "older copy" warning for this reason (`resolver.rs:416-417`; `tests/did.rs:271-272` asserts it
  is absent there). The safe fix (copy the file back as one) is said only in the inner `io.rs:629-637` text. The link
  step was not run as a second user; it is the premise of #415 and arc #6 S-1.
- **Same cause:** the refusal repeats while the attacker keeps a link, so every lookup of that DID fails. That denial
  of service is the trade-off #445 chose (fail closed); noted only.
- **Fix:** for a regular-file entry refused for its owner, mode or link count, say to copy it back as one file, which
  keeps the log a new one must extend; drop the bare `forget` advice, or keep it only with the warning that it drops
  the rollback protection. Match `docs/identity.md`. Add a test (append-only). Alternative (arc #6's other fix): skip
  the link-count check for DID cache entries, which also removes the denial of service. Not human-gated.
- **Issue:** #468 (P2, batched with S-4 and S-5).

### S-2 (low) CLI resolver: the run memo keeps every resolved document, with no total bound

- **Found by:** B1 (sonnet only). Re-checked by the merge seat: `resolved` (`resolver.rs:127`) is filled at `:210`
  and never evicted.
- **Where:** `crates/trustgraph-cli/src/resolver.rs:127`, `:210`; `crates/trustgraph-core/src/did/mod.rs`
  (`DidDocument::extra` keeps every unknown member).
- **Impact:** an attacker hands a victim a few credentials naming distinct `did:web` issuers on the attacker's host.
  Each `did.json` is just under the size cap, padded with a large unknown member. The issuer is resolved before any
  signature check, and `trust verify` holds every document until exit. Denial of service only.
- **Evidence:** B measured about 0.7 GB per issuer; 10 credentials (about 6 KB of input) reached 7.43 GB peak in
  10.6 s. `add` and `--signed-only` use the same memo (read, not measured). Arc #4 and #5 listed this as "unconfirmed,
  not measured"; no issue covered it (#464 is core's per-signature id copy; #309, #360 and #422 are other core costs).
- **Fix:** a total byte budget for the memo, past which a document is dropped after use or the lookup fails; and/or
  drop `extra` and `service` from documents kept for verification. Not human-gated.
- **Issue:** #469 (P2, batched with S-3).

### S-3 (low) CLI resolver: a hostile `did.json` gives a multi-MiB error, repeated for every credential

- **Found by:** B2 (sonnet only). Re-checked by the merge seat: `resolver.rs:240` formats `doc.id` whole, `:237`
  wraps the parse error whole, and `:210` memoises the error string for every later credential.
- **Where:** `crates/trustgraph-cli/src/resolver.rs:237`, `:240`, `:210`.
- **Impact:** the issuer's host serves a `did.json` whose `id` (or a duplicate key) is megabytes long; each
  credential of that issuer prints a copy. Output, disk or a log pipeline fills. A cost only.
- **Evidence:** B measured 839 MB of output from 128 KB of input (200 credentials, a 4 MiB `id`) in 31 s. #431 and
  #446 bounded these echoes in core; these two CLI sites were not covered.
- **Fix:** cut `doc.id` and the wrapped error to a bounded length (core's `bounded`), or cap the string before it is
  memoised. Not human-gated.
- **Issue:** #469 (P2, batched with S-2).

### Info

- **S-4 (A2):** after `read_json_file` refuses the entry, a second `lstat` by path (`resolver.rs:502`) decides
  between failing the lookup and treating the entry as absent (`:508-513`); an `lstat` error makes the refusal a
  miss. Only the owner can cause one today (`check_cache_dirs`, `:544-561`). Fix: decide from the `fstat` already made
  on the opened handle (`io.rs:237-243`), or fail closed on any error but `NotFound`. Batched into #468: same arm.
- **S-5 (B5):** `with_resolved` (`resolver.rs:166-173`) bypasses the memo whenever `fetched` lacks the DID, and a
  refused entry never reaches a fetch (`:249`, `:265`). So each credential of that issuer re-opens the entry and
  re-runs `explain_own_did`, and `docs/identity.md:265` ("looked up at most once per run") does not hold. No network
  fetch, nothing gained. A one-line fix (record the DID in `fetched` when bypassing): batched into #468.
- **S-6 (A3):** a did:webvh entry that parses but fails `verify_webvh_floor` (`resolver.rs:398`), does not parse
  (`:501`), or has no `served` (`:515-518`) is replaced by the next fetch with no warning, losing its floor and
  `served`. Only the owner's `trust` writes these bytes, atomically, and refusals are never `InvalidData`, so no
  attacker path today; a future stricter core check would silently empty the floor of every entry it newly rejects.
  `docs/identity.md:225-247` is silent on it. Report only: the fix (a warning per DID, a docs line) is more than one
  line.
- **S-7 (B3):** `check_home_as` (`io.rs:685-693`) skips the home's own checks when it is `NotFound`, and the walk
  (`:706-723`) is lexical past a missing component, so a home spelled `X/missing/../shared` never checks `shared`.
  B ran it: `contact add` and `key new` write into a `0777` `shared`; the plain spelling is refused, and so is the next
  run. The attacker cannot choose the home string. It is the path-versus-handle gap of #379's walk (not its race), so
  the evidence went to #379 as a comment; a directory-fd walk closes both.
- **S-8 (B6):** `check_cache_dirs` (`resolver.rs:544-565`) lets `cache/did` be a link and owner-checks only its
  target, not the link's path or volume. Only a user who links `cache/did` into a shared place or onto a `noowners`
  volume themselves is exposed. Old behaviour (#406); the README promises only the home's path. Report only: refusing
  a linked `cache/did` changes behaviour #406 allowed.

### Known, not re-reported

#439 (macOS ACLs, medium), #435 (staff-group parent), #379 (check-then-create race), #400, #422, #454, #464, #271,
#366, #369, #283, #104.

## Settled between the reviewers

- **A1 = B4 (S-1): low wins over info.** The message is the one command a blocked user is likely to run, and running
  it gives exactly the rollback #445 exists to stop. The project already treats `forget` advice in that place as a
  defect (#344 removed it from the "older copy" warning, and a test pins its absence). Low, not medium: it needs the
  victim to choose the advice, on top of arc #6 S-1's two conditions.
- **A2 (S-4) and B5 (S-5) batched with S-1 (#468):** all three are the refused-entry path #445 added (S-4 is the same
  arm, `resolver.rs:502`; S-5 is its caller), and S-5's fix is one line. One small PR.
- **B1 and B2 (S-2, S-3): low each, one batch issue (#469)**, kept apart from #468 as the director asked: they are
  old code and a different fix (resolver cost bounds), though in the same file. No existing issue covered either.
- **B3 (S-7): info, evidence on #379** rather than a new issue; its fix needs the walk to return the real final path.
- **A3 (S-6) and B6 (S-8): info, report only.**
- **No severity disagreement besides S-1, and no finding dropped.** Single-reviewer findings re-checked by the merge
  seat at `21bfb77`: B1 (`resolver.rs:127`, `:200-213`), B2 (`:232-242`), B3 (`io.rs:678-725`), B5 (`resolver.rs:160-176`,
  `:240-252`), B6 (`:544-565`), A2 (`:492-519`), A3 (`:492-519`).

## Checked and sound

- **The arc #6 S-1 fix (#445):** a refused regular-file did:webvh entry fails the lookup in `cached`
  (`resolver.rs:580-609`, the bypass taken first so no state leaks, `:589`), in `store_webvh` under the lock (`:383`),
  in `add_webvh_log` (`:308-315`) and in the `with_resolved` refetch; nothing is fetched and the entry is unchanged
  (test `:2165-2192`). A `did:web` entry is still skipped and refetched (A, B).
- **Cache write errors and `served` (#445):** a lock or directory error only skips the write and the floor is still
  read; a lock timeout fails the lookup (`:373-381`). `served` is always written for did:webvh, an accepted log must
  contain it, and it only moves forward (`:409-413`, `:448`, `:657-659`) (A).
- **#436:** offline, a clock-refused entry says the log is dated ahead of the clock (`:599-602`); only the clock check
  is skipped for the floor (A).
- **Cache keying:** names are a lowercase base32 CID (`crates/trustgraph-core/src/id.rs:100-106`), so a
  case-insensitive file system cannot collide two DIDs; the entry's `did` must match (`resolver.rs:518`) (A, B).
- **Test seams (#437, #448, #458):** `TEST_UID`/`AsUser`, `TEST_NOOWNERS`/`Noowners`, `SYNC_ERROR` and the pre-open
  hooks are `cfg(test)` (`io.rs:806-853`, `:1088-1125`, `:1317`); the CLI has no cargo features; `TRUST_TEST_LOCK_AT`
  is read only in an `#[ignore]` test. The only release-build seam is the old loopback-only `TRUST_DID_TEST_ORIGIN`
  (`resolver.rs:57`, `:135-141`); entries fetched under it outlive the variable in the cache (A, B).
- **The `check_home` walk (#448, #456):** `walk_path` (`io.rs:1011-1077`) resolves links physically, checks a link's
  directory with the owner rule and the link with the sticky rule, and the lexical and canonical sets only add checks
  (A). Apart from S-7, #379 and #435.
- **`noowners` (#448, #456):** checked on the home and every existing directory on the given, canonical and walked
  paths, before the owner rule; a `statfs` error refuses (`io.rs:688-689`, `:736-737`, `:813-818`). Both ran it on a
  real `noowners` image: a home on it, under it, through a link into it, through a link that sits on it, and with
  `..` around it, are all refused; a home elsewhere passes (A, B).
- **Message-only `stat`s (#458, #463):** `in_the_way` (`io.rs:892-913`), `refuse_home_open` (`:226-231`) and
  `refuse_a_link` (`:341-346`) only pick the message and always return an error; no caller reads `NotADirectory` as
  success, and `save_key` no longer says "key already exists" for a link in the way (`home.rs:109-117`) (A, B).
- **`create_private_dir` (#458, #463):** a dangling link on the home path is never created through
  (`home.rs:955-968`); another user's `keys/` or `dids/` is refused (`:349`); a writable one of the caller's is
  tightened with a warning (`:352-364`) (A, B).
- **Modes under umask 002 and 000:** key files `0600` exactly (`io.rs:1345-1360`); every other home file, the store
  append and lock files `0644` (`store.rs:172-179`, `:742-745`); directories `0755`, `keys/` and `dids/` `0700`;
  temporary and lock files `O_EXCL` (A, B).
- **`list_keys` (#449):** a directory at `keys/X.json` is no longer called a hard link; `load_key` refuses it
  (`home.rs:239-246`) (A, B).
- **Capped reads (#437):** `read_capped` (`io.rs:502-506`) is the one capped read for HTTP bodies, local feeds and the
  stray next key, each reading at most `limit + 1` bytes before any parse (A, B).
- **Signing-gated files:** `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs`, `test-vectors/` and
  `schema/v1/context.jsonld` are unchanged in `6fe839d..21bfb77` (A, B).

## Not reviewed

- Anything that needs a second uid: S-1's link step, the sticky-directory link rule against another user's link, a
  parent another user owns. The paths were read; the unit tests' `AsUser` seam covers the owner rule.
- Volumes that report ownership other than `noowners` (`smbfs`, `afpfs`, `webdav`, macFUSE `defer_permissions`).
- Linux (`O_PATH`, `protected_hardlinks`, POSIX ACLs), FreeBSD and Windows.
- Lane a's core `did/` changes (#441, #446, #447, #459, #460, #461) beyond where the resolver reaches them; the merge
  seat re-read only #447's `index_key` (`did/mod.rs:299-302`).
- `jose.rs`, the web half of `feeds.rs`, the WASM and Node wrappers, supply chain.
- `ReplacedIdentity::copy_kept` / `finish`, `KeptKeys`, and the `rotate` / `create --force` crash orders.
- S-6's and S-8's cache reads, S-1's message after a real `forget`, and gzip bodies for S-2 were read, not run.

## Since last review

Compared with [`2026-12-08-security-review-arc6.md`](2026-12-08-security-review-arc6.md) at `6fe839d`.

- **Fixed** (issue closed, and the code re-read at `21bfb77`):
  - Arc #6 S-1 (#438), by #445: a refused did:webvh entry fails the lookup and keeps its floor (A, B).
  - Arc #6 S-3 and S-4 (#440), by #448, with follow-ups #455 to #457 by #458: `noowners` refused, the home path
    walked one component at a time (A, B; both ran `noowners`).
  - Arc #6 S-5 (#441), by #447: the key index keys on a slice of the reference and no longer copies the document id
    (`did/mod.rs:294-302`; merge seat).
  - Arc #6 S-6 (#442), by #445: the docs and the comment (A).
  - Arc #6 S-7, S-8, S-9 (#443), by #449: a writable `keys/` warns, lock files `0644`, a directory at `keys/X.json`
    is not a hard link (A, B).
- **Still open:**
  - Arc #6 S-2 (#439, medium, design-wanted): macOS ACLs. #451 documented it as an interim. Open for 2 reviews.
  - #435 (staff-group parent, low, design-wanted): open for 2 reviews.
  - Arc #6 S-10 (report only): `proof_created` still reads `created` from a proof object only
    (`crates/trustgraph-core/src/did/proof.rs:127-129`; merge seat). Open for 2 reviews.
  - Arc #5 S-3, the `keys.rs` / `credential.rs` half: #422 (owner-action). Open for 3 reviews. Not re-checked.
  - 2026-12-07 S-3 and S-13: #271 (owner-action). Open for 7 reviews. Not re-checked.
  - Arc #5 S-7 and S-8, arc #3 S-10, 2026-12-08 S-8 and S-9 (report only): not re-checked.
- **New:**
  - S-1, S-4, S-5: new code (#445's refusal path and its message).
  - S-2, S-3: old resolver code, newly measured (S-2 was listed as unconfirmed in arc #4 and #5).
  - S-6: old code (#408's `unparsable` and `served` rules), newly found.
  - S-7: code from #424, not closed by #448's walk; newly found.
  - S-8: old code (#406), newly found.
- **Regressed:** none.

`last: 0/0/2/3/5 → now: 0/0/0/3/5`

Last report's "not reviewed" items covered this time: origin/next past `6fe839d` and its seven lane b PRs, read
whole; `http.rs`'s capped read (#437). Anything needing a second uid is still read, not run.
