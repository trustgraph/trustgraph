# Security review: lane b arc round #3, 2026-12-08

|                 |                                                                                                                                                                                                                                                                                                                                   |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Date            | 2026-12-08                                                                                                                                                                                                                                                                                                                        |
| Commit          | `52c80ef04e4fb3095d7c54f3b951f1c9d92d6103` (origin/next; the fleet's base is `next`)                                                                                                                                                                                                                                              |
| Reviewers       | Opus (`opus`, ids A), Sonnet (`sonnet`, ids B), both at high effort; merged by an Opus merge seat                                                                                                                                                                                                                                 |
| Scope           | Lane b arc security round #3: what landed in `6a91ce2..52c80ef`, the files changed by PRs #335 #337 #338 #340 #346 #351 #357 #365 #373 #376 #377 #380 #383                                                                                                                                                                        |
| Weighted        | CLI `io.rs` (`-o` link walk, checked reads, `write_new`), `home.rs` (owner checks), `did.rs` (`webvh create`, `rotate`, kept keys), `store.rs` (signature index, copy notes), `resolver.rs`, `commands.rs` (`lens`, `publish`, `supersession`), `cli.rs`; core `record.rs`                                                        |
| Method          | Code reading (A with two slice subagents, B alone); offline proof runs of `trust` built at `52c80ef` in throwaway homes on a case-insensitive APFS volume (A for A1, A2, A4, A6; B for B1–B5, with a loopback test origin). B ran `cargo test -p trustgraph-cli`. No full gate. The merge seat re-read the code for every finding |
| Findings        | critical 0 · high 0 · medium 1 · low 5 · info 4                                                                                                                                                                                                                                                                                   |
| Previous report | [`2026-12-08-security-review.md`](2026-12-08-security-review.md) (`6a91ce2`)                                                                                                                                                                                                                                                      |
| Review issue    | none (run on the director's go)                                                                                                                                                                                                                                                                                                   |

## Summary

No critical or high finding. Every filed finding of the last report is fixed, and each fix the reviewers re-read holds
(proof-set copies are one signature, the store index and caps, `-o` and home link walks, owner checks on key files,
`create --force` ordering, case-insensitive names). The one medium is new code from #365: `replaces` atoms that name a
noted proof-set copy make every `trust lens` recompute signatures, hours per run for good (S-1, #388). The lows are key
loss through the owner's own concurrent `rotate` or `key --force` (S-2, S-3), a `--log` fork that outranks the
domain's log (S-4), and a shared `--home` whose cache, contacts and `keys/` another user can plant (S-5, S-6).

## Findings

| Id   | Sev    | Service             | Finding                                                                             | Found by | Issue |
| ---- | ------ | ------------------- | ----------------------------------------------------------------------------------- | -------- | ----- |
| S-1  | medium | CLI store, lens     | `replaces` naming a noted copy makes every `trust lens` run for hours, for good     | B1       | #388  |
| S-2  | low    | CLI identity        | Two `did webvh rotate` runs at once can lose the committed next key for good        | A1       | #389  |
| S-3  | low    | CLI keystore        | `key new/import --force` silently replaces a did:webvh identity's only update key   | A2       | #389  |
| S-4  | low    | CLI resolver        | A forked log given with `--log` is kept over the log the DID's domain serves        | A3, B4   | #391  |
| S-5  | low    | CLI resolver        | A shared `--home`'s `cache/did/` and `contacts.json` can be planted by another user | B2       | #391  |
| S-6  | low    | CLI keystore        | A foreign `keys/` or `dids/` is refused only on writes; links in it are followed    | B3       | #390  |
| S-7  | info   | CLI resolver        | A cache entry dated in the future is fresh online until the clock reaches it        | A4       | #391  |
| S-8  | info   | CLI resolver output | Resolver warnings print a remote DID raw; a DID may carry bidi controls             | A5       | #391  |
| S-9  | info   | CLI store output    | Skipped-line warnings for the store files print control characters raw              | A6       | #391  |
| S-10 | info   | CLI store           | A deeply nested proof-set member is stored as `added: true`, then never loads       | B5       | —     |

### S-1 (medium) CLI store, lens: `replaces` atoms that name a noted copy make `trust lens` run for hours, for good

- **Found by:** B1 (Sonnet only; re-checked by the merge seat: `held_copy` at `store.rs:589-595` maps each held
  credential through `credential_signature`, `:764-769`, on every call, with no cache)
- **Where:** `crates/trustgraph-cli/src/store.rs:589-595` (`held_copy`), `:764-769` (`credential_signature`);
  `crates/trustgraph-cli/src/commands.rs:430-441` (`supersession`, one `held_copy` and one `credential_id` per atom
  with a `replaces`), `:418` and `:623` (both `lens` modes); `crates/trustgraph-core/src/record.rs:59-85`
  (`issuer_proof`, one verifier call per proof-set member). New in this arc (#365).
- **Impact:** the owner of any feed the victim follows or pulls once (a fresh did:key will do), or anyone whose file
  the victim `trust add`s. Each atom naming the copy costs 17 × ~21,500 verifier calls (~84 ms), paid again by every
  later `trust lens`, with or without `--signed-only`: a 64 MiB feed of ~80,000 such atoms gives ~1.9 h per `lens`
  (extrapolated). Unfollowing does not help; only a hand edit does. `query`, `add`, `publish` are not slowed. Breaks
  `store.rs:111-115` ("one feed cannot make every later command slow"). Second condition: the victim takes the feed
  or file; the same shape and rating as 2026-12-08 S-2.
- **Evidence:** (1) 17 signings of one atom, each with ~21,500 `{}` proof-set members (lines under 64 KiB); (2) one
  more copy of the 17th signing with a different proof set, refused and noted; (3) many atoms with `replaces` naming
  that copy. B, release build, `trust add`: 50 / 200 / 800 atoms of kind (3) → `lens` 4.17 / 16.42 / 67.27 s, against
  0.19 / 0.20 / 0.23 s when `replaces` names an unknown ID; `query` ~0.1 s. The feed route was read, not run.
- **Fix:** compute each held credential's signature once (`keep` already has it): keep a map from atom and signature to credential
  and make `held_copy` a lookup; in `supersession`, resolve each distinct `replaces` ID once. A CLI cap on
  proof-set members would bound the rest. Not human-gated.
- **Issue:** #388 (P2)

### S-2 (low) CLI identity: two `did webvh rotate` runs at once can lose the committed next key for good

- **Found by:** A1 (Opus only; re-checked by the merge seat: `did.rs:193-269` takes no lock, `rg lock did.rs` finds
  none)
- **Where:** `crates/trustgraph-cli/src/did.rs:193-269`: reads the log, then writes `NAME.retired-N` (`:251-257`),
  `NAME.next.pending` (`:259`), `keys/NAME.json` (`:261`), `dids/NAME.json` (`:262`) and `NAME.next` (`:265`)
- **Impact:** no attacker; the second condition is the owner running two rotations of one key at once. When the writes
  interleave, the saved log commits to run B's next key while `NAME.next` holds A's and the pending file is gone.
  Under pre-rotation the DID can never rotate again, even after a compromise: the consequence of 2026-12-07 S-8 and
  2026-12-08 S-4 (both low).
- **Evidence:** A, 40 raced `rotate` pairs on a `--prerotate` identity: in one, the log's `nextKeyHashes` named a key
  held in no file, and the next `rotate` failed ("update key … was not committed to in the previous
  nextKeyHashes"). The last report's "Settled" noted "`rotate` takes no lock" without a path; this is that note with a
  reproduced loss.
- **Fix:** hold `crate::store::lock(&home.identity_path(name))` across `rotate` and `did webvh create`, re-reading the
  identity under it; refuse a `NAME.next.pending` this run did not write.
- **Issue:** #389 (P2, batch)

### S-3 (low) CLI keystore: `key new NAME --force` / `key import NAME --force` replaces a did:webvh identity's only update key

- **Found by:** A2 (Opus only; re-checked by the merge seat: `commands.rs:86-89, 109-114` call `save_key(…, force)`,
  `home.rs:93-97` replaces the file, and neither reads `dids/NAME.json`)
- **Where:** `crates/trustgraph-cli/src/commands.rs:86-89`, `:109-114`; `crates/trustgraph-cli/src/home.rs:93-97`
- **Impact:** no attacker; the owner forces a new key on a name with a did:webvh identity, as `docs/identity.md:185`
  advises for did:web. The only secret in the log's `updateKeys` is gone and not copied aside; `rotate` refuses
  (`did.rs:201-215`). Without pre-rotation the DID can never be updated or deactivated again. The class of 2026-12-08
  S-4: a `--force` path that destroys key material an identity needs.
- **Evidence:** A: `key new alice; did webvh create --key alice --prerotate; key new alice --force` → `rotate` fails
  "key `alice` is not an update key".
- **Fix:** refuse `--force` when the identity's `updateKeys` lists the old key, or copy it aside to
  `dids/NAME.retired-N.key.json` first (where `rotate` looks, `did.rs:208`); say in `docs/identity.md` that the did:web
  advice is not for did:webvh.
- **Issue:** #389 (P2, batch)

### S-4 (low) CLI resolver: a forked log given with `--log` is kept over the log the DID's domain serves

- **Found by:** A3, B4 (both; B reproduced it; see "Settled")
- **Where:** `crates/trustgraph-cli/src/resolver.rs:244-258` (`add_webvh_log` caches it as never
  fetched, `Timestamp::UNIX_EPOCH`), `:302-327` (`store_webvh` keeps any cached log a fetched one does not extend)
- **Impact:** a thief of a rotated-out update key signs a fork from before the rotation and gets the victim to run
  `trust did resolve DID --log fork.jsonl`. Every later online lookup fetches the domain's log, refuses it with a
  warning and uses the fork until `trust did forget`: the thief's signatures verify, the issuer's are rejected.
  `docs/identity.md:233-237` says such a log "proves the DID's history, not that its domain serves it … online, the
  first lookup still fetches the log from the domain"; it fetches, then lets the unserved log win.
- **Evidence:** B, offline with a loopback origin: the thief's credential `valid: true` and the issuer's `valid: false`
  online, with the warning; a fresh home gave the reverse.
- **Fix:** in `store_webvh`, a log fetched from the domain replaces a never-fetched entry (epoch `fetched`), extending
  it or not, with a warning naming the dropped log; keep the rollback guard for logs the domain served.
- **Issue:** #391 (P2, batch)

### S-5 (low) CLI resolver: another user of a shared `--home` can plant `cache/did/` and `contacts.json`

- **Found by:** B2 (Sonnet only; re-checked by the merge seat: `read_cache`, `resolver.rs:337-343`, and
  `Contacts::load`, `contacts.rs:38`, read with no owner check; `check_owner` is called only in `home.rs` and
  `did.rs`)
- **Where:** `crates/trustgraph-cli/src/resolver.rs:337-343`, `:201` (a future `fetched` is always fresh, S-7), `:4-6`
  (the claim "a tampered cache can't make a forged credential verify"); `crates/trustgraph-cli/src/contacts.rs:38`
- **Impact:** second condition: the victim's `--home` or `TRUST_HOME` is in a directory another local user can write
  (the #378 scenario, which `docs/identity.md:330` guards for `keys/` and `dids/`). The attacker plants
  `cache/did/<CID of did:web:bank.example>.json` with their key and `"fetched": "2099-…"`: `verify`, `add`, `pull` and
  `lens --signed-only` accept their credentials as `did:web:bank.example`, online, without asking the domain. A planted
  `@bob` in `contacts.json` makes `rate --target @bob` sign trust in the attacker. A did:web document is not
  self-certifying, so re-verifying the cache does not help; a planted did:webvh log still needs a real update key.
- **Evidence:** B ran the planted entry with the test origin at a closed port: `"valid":true,"issuer":"did:web:bank.example"`,
  and `add` stored it. The other-uid part is read, not run.
- **Fix:** on Unix, `check_owner` the cache directory and entries (skip a foreign one and fetch), `contacts.json`,
  `following.json` and `atoms.ndjson`, or once the home directory; correct the module comment.
- **Issue:** #391 (P2, batch)

### S-6 (low) CLI keystore: a `keys/` or `dids/` another user owns is refused only on writes, and links in it are followed

- **Found by:** B3 (Sonnet only; re-checked by the merge seat: the directory owner check is only in
  `create_private_dir`, `home.rs:278-309`, called by writers; `load_key_file`, `:252-270`, opens with `File::open`,
  which follows a link, and checks the target's owner)
- **Where:** `crates/trustgraph-cli/src/home.rs:198-220` (`list_keys`), `:252-270` (`load_key_file`), `:278-309`;
  `docs/identity.md:330` ("An existing `keys/` or `dids/` that another user owns is refused on Unix"). New promise and
  code (#380, #383).
- **Impact:** in a shared `--home` where the attacker made `keys/`, `keys/default.json` is a symlink to a key the
  victim owns elsewhere (their personal keystore). `sign`, `rate`, `publish`, `key show`/`export`, `did show` accept
  it: the victim signs and publishes with their personal identity believing it is this home's. No secret is read. The
  doc promise is broader than the code.
- **Evidence:** B: a `keys/default.json` symlink to another home's key made `trust key show` report that key's DID.
  A `keys` that is itself a link to a victim-owned directory also passes (`:300-301` follows it).
- **Fix:** check the directory owner on reads too (via `symlink_metadata`, refusing a link), and refuse links for the
  files in `keys/` and `dids/` (`O_NOFOLLOW`, as `io::read_keeping_checked` does); or narrow the doc to writes.
- **Issue:** #390 (P2). Same readers as #384 and #385 (open PR #387).

### Info

- **S-7 (A4):** `resolver.rs:201` (did:web) and `:219-222` (did:webvh): `Timestamp::now().duration_since(c.fetched)`
  is negative for a future date, so always below the TTL. A cache filled while the clock ran ahead is used online for
  as long as it ran ahead, breaking "never longer than a day" (`docs/identity.md:199`). A reproduced it with an entry
  dated 2036. One-line fix (a negative age is stale), in #391; it also removes S-5's future-date step.
- **S-8 (A5):** `resolver.rs:297`, `:311-318`, `:319-326`, `:391` print `{did}` without `escape_controls`; `Method::of`
  refuses only `char::is_control` (`trustgraph-core/src/did/mod.rs:73-75`), so a bidi control (U+202E) in a did:webvh
  path reaches the stderr warning raw. Read only. Same family as 2026-12-08 S-8 and S-11. In #391.
- **S-9 (A6):** `store.rs:293-297` (`Store::open`) and `:500-504` (`load_copies`, #371) print serde's error text,
  which quotes an unknown key raw; the same file escapes its other warnings. A reproduced `\033]0;PWNED\a` from the
  copies file on every command. Needs write access to the store, which already changes the data. In #391.
- **S-10 (B5):** `store.rs:337-338` parses a record line strictly, and the batch writes the credential one level
  deeper than it was read (`:680-684`). A credential with a proof-set member nested just under serde_json's depth limit
  is stored with `added: true`, then every command skips the line (`recursion limit exceeded`) and the atom is gone,
  and a later pull appends it again. Affects only the sender's own atom. Report only (the fix is a parse-back check or
  a depth limit, not one line).

### Known, not re-reported

- The `-o` and trust-home check-then-create race: #379. FIFOs in `keys/` or `dids/`: #385. Identity records without an
  owner check: #384. Kept keys loaded after publish: #386. The first-16 signature cap: #366. A `replaces` from another
  tool naming a copy: #369.
- The core key pick by `proof.created`: #271 (owner-action). A secret echoed on a bad key: #104.

## Settled between the reviewers

- **A3 = B4 (S-4): A rated low, B info. Low wins.** B kept it at info because `docs/identity.md:211-215` documents a
  fork cached first and `did forget` as the way out. But that bullet is about a fork from the host; the `--log`
  bullet (`:233-237`, written by #351 for 2026-12-08 S-5, low) promises the domain is asked online, and the code
  asks, then keeps the unserved log. A doc promise the code breaks, with a stolen key and social engineering: low,
  as S-5 was. B's run and both fixes are folded in; they agree (a never-fetched entry yields to the domain's log).
- **A4 and B2 (S-7, S-5):** both use `resolver.rs:201`, a future `fetched` is always fresh. Kept apart: B2's path is
  a planted cache (needs a writable shared home), A4's a clock that ran ahead (no attacker). One fix line closes
  A4 and B2's future-date step; B2 still needs the owner checks.
- **A5, A6 (S-8, S-9) and earlier control-character findings:** 2026-12-07 S-9 (#277) escaped the final error line,
  pull errors and table cells; 2026-12-08 S-8 (zero-width characters, report only) and S-11 (stdout `error` fields,
  #344, fixed by #351) covered other sites. These are new sites, not regressions: the resolver warning lines were not
  in S-11's scope, and `load_copies` is new code (#371). Info, as S-11 was.
- **B3 (S-6) and #384:** B suggested folding it into #384. Kept as its own issue (#390): #384 is identity records, and
  B3 is the directory check and link following on reads. Both touch the readers of open PR #387.
- **Single-reviewer findings re-checked in the code at `52c80ef`:** A1 (`did.rs:193-269`), A2 (`commands.rs:86-89,
109-114`, `home.rs:93-97`), A4 (`resolver.rs:201, 219-222`), A5 (`resolver.rs:297, 311-326, 391`, `did/mod.rs:73-75`),
  A6 (`store.rs:293-297, 500-504`), B1 (`store.rs:589-595, 764-769`, `commands.rs:430-441`), B2 (`resolver.rs:337-343`,
  `contacts.rs:38`), B3 (`home.rs:198-309`), B5 (`store.rs:337-338, 680-684`). All confirmed; none dropped.

## Checked and sound

- **Proof-set signature identity (#341, #346):** `record::issuer_proof` (`record.rs:54-77`) keeps the one member that
  reaches the key lookup, matching the verifier's "exactly one eddsa-jcs-2022 member" (`credential.rs:353-358`);
  `@context` is pinned (`credential.rs:135`). Store (`store.rs:756-769`), core lens (`record.rs:217-240`,
  `api.rs:417-430`), `not_replaced` and `publish` (`commands.rs:808-819`) all use `record::signature`. Base58 is
  canonical at 64 bytes and ed25519-dalek is built without `legacy_compatibility` (A).
- **No cross-issuer withdrawal:** `supersession()` keeps the replacing atom's source (`commands.rs:430-441`);
  `Supersession::names` is keyed by the credential's own source (`record.rs:187-203`); a copy note's key is the copy's
  own credential ID (`store.rs:435-436`).
- **Store index and caps (#342, #357, #370, #371):** at most 16 others per atom with a hash-set check
  (`store.rs:795-807`); copy notes capped per signature when read and written (`:454-462, 481-514, 524-583`); a
  non-UTF-8 copies line kept byte for byte; notes written under the lock before the append, a failed append cut back
  (`:651-719`). Apart from S-1 and S-10.
- **`publish` (#354, #365):** ships the issuer-signed form, re-verified against the key's own document
  (`commands.rs:808-834`); `--replaces` is rewritten only to a form of the same signature (`:451-482`).
- **`-o` and home link walk (#335, #350, #372, #376):** `check_path_as` (`io.rs:325-386`) checks every link in every
  component, past missing directories and `..`, with loop limits; every writer and the trust home's own directories
  check first (`home.rs:278-309`, `resolver.rs:286, 383`, `store.rs:664-666`). The race is #379.
- **Checked reads (#363, #381):** regular files only, `O_NOFOLLOW | O_NONBLOCK`, owner checked on the opened handle,
  capped (`io.rs:183-211`); key files owner-checked on the handle (`home.rs:252-270`, `did.rs:348-370`). Apart from S-6.
- **`did webvh create` ordering (#351, #373, #377):** the stray next key is read before any write and copied with
  `write_new` 0600 (`did.rs:136-137, 168, 382-395`); `NAME.next.created` saved before `-o` and never replaced
  (`:156-162`); removed only when a read shows the `-o` file lacks the log (`:446-480`); interrupted `rotate` resumes
  from `retired-N`, `next.pending`, `next.created` (`:202-235`). Apart from S-2 and #386.
- **Case-insensitive file systems (#382):** key and contact names are ASCII without dots (`cli.rs:726-734`);
  `strip_key_name` and `free_replaced_stem` ignore ASCII case (`did.rs:404-438`); every copy aside is `write_new`
  (`io.rs:594-627`), which fails on a case variant; B's case tests pass on APFS. Apart from S-3.
- **Round #2 lows (#344, #351):** TTL capped at a day (`resolver.rs:47, 219-222`), apart from S-7; `--log` cached as
  never fetched (`:252`), apart from S-4; no `forget` advice for a plain truncation (`:308-318`); stdout `error` fields
  escaped (`commands.rs:1016`, `resolver.rs:460, 498`); `write_new` sync errors are warnings (`io.rs:547-567`).
- **Document indexes (#343, #347, #362):** `document_for` returns a borrowed document (`did/mod.rs:489-491`); indexes
  keyed by address while an `Rc` holds the owner (`resolver.rs:515-585`).
- **Escaping (#337, #336):** the `rate` prompt lists only name-shaped, escaped contacts (`prompt.rs:36-51`); DOT and
  Mermaid escape control and bidi characters (`render.rs`).
- **Windows cache lock (#338):** an access-denied error with no lock file is retried only for `DENIED_GRACE`, with
  bounded waits (`store.rs:157-199`). #340 only bumps rustix to 1.1.6.
- **Signing-gated files:** `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs`, `test-vectors/`, `schema/`,
  `deny.toml`, `install.sh` are unchanged in `6a91ce2..52c80ef`.

## Not reviewed

- Lane a's core changes beyond what the CLI calls: #347, #353 (`did/proof.rs`, `webvh.rs`, `feed.rs`) and #362's
  `jose::verify_indexed` equivalence with the plain path, including proof sets on the feed path. #336 (`render.rs`) only
  for escaping.
- Supply chain: `check-action-pins.rb`, `check-action-pins.sh` and their test (#331, #349, #359), workflows,
  `install.sh`.
- Core `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs` beyond proof selection (human-gated); whether ed25519-dalek
  lets a third party make a second valid `proofValue` for one signature.
- `http.rs` and the fetch code in `feeds.rs`; the WASM and Node wrappers beyond `api::graph`.
- Anything needing a second uid (S-5 and S-6's other-user part is read, not run); Windows runtime behaviour,
  including file-name aliasing and ACLs; races between `create --force` and `create`/`rotate` (S-2's lock would cover
  them).
- S-1's feed route and S-4's and S-8's `did/web.rs` parsing end to end; the arc's new tests beyond running them.
- origin/next past `52c80ef`.

## Since last review

Compared with [`2026-12-08-security-review.md`](2026-12-08-security-review.md) at `6a91ce2`.

- **Fixed** (issue closed and the code re-read at `52c80ef` by A, B or the merge seat):
  - 2026-12-08 S-1 (#341) by #346, with the follow-ups in #357 and #365 (#354).
  - S-2 (#342) by #357.
  - S-3 (#343) by #347 (lane a): `document_for` now borrows (`did/mod.rs:489-491`).
  - S-4, S-5, S-6, S-7, S-10, S-11 (#344) by #351, with #373 and #377 for the `create --force` keys. S-6's sentence
    now reads "rejected by a log that holds the deactivation" (`docs/identity.md:139-140`).
- **Still open:** S-8 (zero-width characters not escaped, `io.rs:89-92`) and S-9 (feed redirects to `http://`,
  `feeds.rs:315`), both report only, open for 2 reviews. From 2026-12-07: S-3 and S-13 (#271, owner-action), open
  for 3 reviews.
- **New:**
  - S-1: new code (#365's `held_copy`).
  - S-2: old code (`rotate`), newly found with a path; noted without one last time.
  - S-3: old code (`key new/import --force`), newly found; same class as last S-4.
  - S-4: new code: #351 cached `--log` as never fetched and wrote the doc promise, but did not change which log wins.
  - S-5: old code (cache and contacts reads), newly found.
  - S-6: new code and promise (#380, #383).
  - S-7: old code; the day cap is new (#351).
  - S-8: old code (resolver warnings).
  - S-9: one old site (`Store::open`) and one new (#371's `load_copies`).
  - S-10: old code.
- **Regressed:** none.

`last: 0/0/3/2/6 → now: 0/0/1/5/4`

Last report's "not reviewed" items covered this time: none in full. `did/web.rs` parsing was read for S-8 (bidi
characters pass `Method::of` and `parse_segment`); the WASM and Node wrappers only through `api::graph`.
