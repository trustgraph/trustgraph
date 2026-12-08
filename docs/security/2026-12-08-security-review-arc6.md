# Security review: lane b arc round #6, 2026-12-08

|                 |                                                                                                                                                                                                                                                                                                          |
| --------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Date            | 2026-12-08                                                                                                                                                                                                                                                                                               |
| Commit          | `6fe839d1a9233f495ec153e68dcf0c627281d8d9` (origin/next; the fleet's base is `next`)                                                                                                                                                                                                                     |
| Reviewers       | Opus (`opus`, ids A), Sonnet (`sonnet`, ids B), both at high effort; merged by an Opus merge seat                                                                                                                                                                                                        |
| Scope           | Lane b arc security round #6: what landed in `9987ef7..6fe839d`, the files changed by PRs #424 #425 #426 (#427, lane a's core caps, read where the resolver reaches it)                                                                                                                                  |
| Weighted        | CLI `io.rs` (link count, write bits, `check_home`, `FileMode::Home`), `home.rs`, `store.rs`, `did.rs` (arc #5 S-5, S-6 fixes), `resolver.rs` (the clock-free floor, `served` always written, cache warnings), `feeds.rs` (`read_local` caps); the README and doc diffs                                   |
| Method          | Code reading (A alone; B with two slice subagents, every item re-read by B). Both ran offline proofs of `trust` built at the pin in throwaway homes on case-insensitive APFS; A also mounted a disk image with owners off. One uid only. No full gate. The merge seat re-read the code for every finding |
| Findings        | critical 0 · high 0 · medium 2 · low 3 · info 5                                                                                                                                                                                                                                                          |
| Previous report | [`2026-12-08-security-review-arc5.md`](2026-12-08-security-review-arc5.md) (`9987ef7`)                                                                                                                                                                                                                   |
| Review issue    | none (run on the director's go)                                                                                                                                                                                                                                                                          |

## Summary

No critical or high finding. Every arc #5 fix that landed holds (#419 floor, #420 local caps, #421 core caps, #415
stray key and dangling link). The top finding is a regression made by #424 itself: its hard-link refusal treats a
refused did:webvh cache entry as absent, so a local user can erase the rollback floor at will (S-1, #438, medium). The
second medium is old: macOS ACLs are invisible to the mode checks, and key files inherit a parent's allow entries
(S-2, #439). The lows are `check_home` gaps (S-3, S-4, #440) and a core memory cost (S-5, #441). S-1 should land before
the next release that ships #424.

## Findings

| Id   | Sev    | Service      | Finding                                                                                         | Found by | Issue  |
| ---- | ------ | ------------ | ----------------------------------------------------------------------------------------------- | -------- | ------ |
| S-1  | medium | CLI resolver | A hard-linked did:webvh cache entry reads as absent, so the next fetch drops the rollback floor | B1       | #438   |
| S-2  | medium | CLI home     | macOS ACLs bypass the mode checks; key files and `keys/` inherit a parent's allow entries       | A1, B4   | #439   |
| S-3  | low    | CLI home     | A home on a macOS volume with ownership ignored (`noowners`) passes every owner check           | A2       | #440   |
| S-4  | low    | CLI home     | `check_home` skips links on the home path without checking who can repoint them                 | A3, B2   | #440   |
| S-5  | low    | Core parsing | The DID key index copies the document `id` into every key reference                             | B3       | #441   |
| S-6  | info   | CLI docs     | `docs/identity.md` temp-file mode and the `cached_webvh` comment drifted after #424, #425       | A4       | #442   |
| S-7  | info   | CLI home     | A writable `keys/` or `dids/` is tightened by writers without a word; readers refuse it         | B5       | #443   |
| S-8  | info   | CLI store    | Under umask 002 a lock error no longer names the holder (lock files are `0664`)                 | B6       | #443   |
| S-9  | info   | CLI home     | `key list` skips a directory at `keys/X.json` as a "hard link"                                  | B7       | #443   |
| S-10 | info   | Core DID     | A one-element proof array loses `created` for did:webvh key selection (fails closed)            | B8       | report |

### S-1 (medium) CLI resolver: a hard-linked did:webvh cache entry reads as absent, so the next fetch drops the rollback floor

- **Found by:** B1 (sonnet only; B rated it medium and called low defensible). Re-checked by the merge seat.
- **Where:** `crates/trustgraph-cli/src/io.rs:572-586` (`check_one_link`, applied in `open_home_file_with` at
  `:158`); `resolver.rs:457-478` (`read_cache_file` returns `None` for every refusal), `:368-376` (no cached log, so
  no prior and no `served`), `:585-603` (`write_cache` renames the new log over the refused entry), `:530-549`
  (`cached` refetches a refused entry however fresh). Contract: `docs/identity.md:246` ("only replaced by a log that
  extends it").
- **Impact:** a local user who can search down to the victim's `cache/did/` (a `--home` under a `0750 staff` `~`, or
  in a shared place; the default home under `~/Library` is not reachable) adds a second hard link to the entry, from a
  directory of their own on the same volume. macOS allows linking a file one cannot read; Linux does with
  `fs.protected_hardlinks=0`. The entry's name is public (a CID of the DID). Second condition: the same attacker
  controls the DID's host and holds an update key the DID rotated out, which is the thief the floor exists to stop.
  The victim's next lookup refuses the entry, takes the host's fork with no prior, and writes it as `served`.
  Credentials the retired key signs then verify, and the honest log is refused from then on, until
  `trust did forget`. The only sign is one warning, which says to move the file aside.
- **Evidence:** B ran it with one uid. Control: the host serves a fork signed by the v1 key, and the forged credential
  is `valid:false` ("does not extend the cached one"). With a second link to the entry, the same credential is
  `valid:true` and the cache's `served` is the fork's. With the link removed and the honest log served, the result
  is still `valid:true`, and the honest log is the one refused. The link step was not run as a second user; it is the
  premise of #415 (`io.rs:565-567`).
- **Same cause, smaller:** a second link to `atoms.ndjson`, `contacts.json` or `following.json` makes every command
  that reads it fail until the victim copies the file, and the link can be re-made (B ran `query`). Denial of service
  only. Before #424 such a link did nothing.
- **Fix:** never drop the floor of a did:webvh entry that was refused, as opposed to missing or unparsable: fail the
  lookup with the refusal. Or skip the link-count check for DID cache entries: `cache_usable` already proves nobody
  else can add a name in `cache/did/`, and the entry's DID and log are verified. Append B's control-then-link test.
  Not human-gated.
- **Issue:** #438 (P2).

### S-2 (medium) CLI home: macOS ACLs bypass the mode checks; key files and `keys/` inherit a parent's allow entries

- **Found by:** A1 (medium, reproduced) and B4 (info, reproduced the home half). Re-checked by the merge seat.
- **Where:** `crates/trustgraph-cli/src/io.rs:521-535` (`check_owner`: `uid` and `mode & 0o022` only), `:560-563`
  (`check_home_file`), `:605-641` (`check_home`), `:1051-1082` (`create_temp` sets `0600` with `set_permissions`,
  which leaves an ACL in place); `home.rs:311-345` (`create_private_dir`, `0700` the same way). Contract:
  `docs/identity.md:380-384` ("takes their access away"), `README.md:169-185`.
- **Impact:** second condition: a directory above the trust home carries an inheritable ACL that allows other users
  in (set by an admin, a sharing setup, or the user long ago). Every key file `trust` writes is then `-rw-------` but
  readable by everyone through the inherited entry, and `keys/` is `drwx------` but listable. Any local user reads the
  secret keys, signs as the victim's `did:key`, and with an update key updates or deactivates the victim's
  `did:webvh`. With a write entry, they rewrite key files, `contacts.json`, `following.json`, the store and cache
  entries, and every check passes. Linux POSIX ACLs are caught by the group bits (the mask); NFSv4 and ZFS ACLs are
  not.
- **Evidence:** A ran both grants at the pin. With a read entry, `key new` wrote `keys/` and `keys/alice.json` that
  carry the inherited entry, and `key list` used them with no warning. With a write entry, `keys/alice.json` and
  `contacts.json` carry an inherited write entry, and every later command accepts them. Control: `chmod 775` on a home
  is refused, while the same grant as an ACL on a `0755` home passes. B showed a home with a write ACL accepted by
  `contact list`. Not run as a second user; the ACL semantics are the kernel's.
- **Fix:** on macOS, clear the extended ACL when `trust` makes a key file's temporary file, `keys/` or `dids/`, and
  in `check_owner` refuse an allow entry for anyone but the owner (at the least, any extended ACL on `keys/`, `dids/`
  and their files), saying `chmod -N` it. Say in `docs/identity.md` and the README what is checked. Not human-gated.
- **Issue:** #439 (P2).

### S-3 (low) CLI home: a home on a `noowners` volume passes every owner check

- **Found by:** A2 (opus only). Re-checked by the merge seat: `check_uid` (`io.rs:541-555`) and `check_home`
  (`:605-641`) compare `uid` and mode only; nothing reads the mount flags.
- **Where:** `crates/trustgraph-cli/src/io.rs:541-555`, `:605-641`; `README.md:176-181`.
- **Impact:** second condition: the home is on a volume mounted with ownership ignored (Finder's "Ignore ownership on
  this volume", common on external drives). Every file reads as owned by whoever looks, so every check passes for the
  victim and for every other local user, who can read the key files and rewrite the home. The file system offers no
  protection `trust` could restore, so the fix is to refuse.
- **Evidence:** A attached a fresh APFS image with owners off (`mount` shows `noowners`); `key new` and `key list`
  succeeded, and `ls -ln` showed uid 501 everywhere. Cross-user access is from the file system's documented
  behaviour, not shown.
- **Fix:** `statfs` the home (or its first existing ancestor) and refuse `MNT_IGNORE_OWNERSHIP`, naming the volume.
  Note it in the README. Not human-gated.
- **Issue:** #440 (P2, batched with S-4).

### S-4 (low) CLI home: `check_home` skips links on the home path without checking who can repoint them

- **Found by:** A3 (info) and B2 (low). Re-checked by the merge seat: `io.rs:619` skips every link, and the walk
  covers only the path as given and the final real path (`:613-616`).
- **Where:** `crates/trustgraph-cli/src/io.rs:597-599` (the comment "it cannot be changed in place"), `:605-641`;
  compare `check_link` (`:896-915`). Contract: `README.md:177-181`.
- **Impact:** (a) a link on the home path that sits in a directory on neither walk, such as a world-writable,
  non-sticky directory reached through an earlier link, passes; whoever can write that directory repoints the home at
  another directory the victim owns between runs. Reads and writes both follow. (b) A link another user owns in a
  sticky directory (`/tmp/x`) passes, and its owner can re-make it: reads follow on macOS, while writes are refused by
  `check_path` and Linux's `protected_symlinks` blocks the read. Gain: the victim lists, signs with or publishes a
  different home of their own than the one named, for example an empty one, so a read-only run has no DID cache and
  no `served` floor. No file of the attacker's passes the owner checks.
- **Evidence:** B ran (a) with one uid; the control (`--home shared/h`, the world-writable directory itself on the
  path) is refused. (b) was read, not run (it needs a second uid to own the link).
- **Fix:** walk the home path one component at a time, following links as `check_path_as` (`:760`) does, apply the
  owner and mode rule to every directory that holds a link, and `check_link`'s rule to a link in a sticky directory;
  correct the comment. #379 covers the write side's race. Not human-gated.
- **Issue:** #440 (P2, batched with S-3).

### S-5 (low) Core parsing: the DID key index copies the document `id` into every key reference

- **Found by:** B3 (sonnet only). Re-checked by the merge seat: `KeyPositions::new`
  (`crates/trustgraph-core/src/did/mod.rs:346-361`) calls `DidDocument::absolute` (`:277-278`,
  `format!("{}{reference}", self.id)`) for every `assertionMethod` entry and every `verificationMethod` id.
- **Where:** `crates/trustgraph-core/src/did/mod.rs:277-278`, `:346-361`. Old code, not in the arc diff.
- **Impact:** any issuer or feed owner with a `did:web` or `did:webvh` serves a long DID and a document with many
  references. The index is built before any signature check, in `verify`, `add`, `follow` and `pull`; in `pull` the
  run dies and later feeds wait. A cost an attacker can run up; no data or key is gained.
- **Evidence:** B ran `trust verify` against a loopback origin: a 7.9 KB DID with 50 000 references (0.5 MB document)
  took 812 MB, and 100 000 references (1 MB) took 1.6 GB. An 8 MiB document would need over 10 GB (extrapolated).
- **Fix:** cap the DID and document `id` length at parse (about 2 KiB), or key the maps on the fragment; cap the
  number of relationship entries. `did/mod.rs` is not human-gated. Neither #421 (closed) nor #422 (base58 in
  `keys.rs` and `credential.rs`) covers it.
- **Issue:** #441 (P2, area:core).

### Info

- **S-6 (A4):** `docs/identity.md:413-414` says the temporary files of non-key home files "get a plain new file's
  mode"; since #424 they are `FileMode::Home` (`io.rs:391-393`), never group- or world-writable. The comment at
  `resolver.rs:268-272` says a clock-refused cached log "is not used, but is still that floor", but when the new log
  is refused `store_webvh` returns it (`:418`) and it is used, as `docs/identity.md:227-229` says. Both are tighter
  or right in the code. Filed as a small docs issue: #442.
- **S-7 (B5):** `create_private_dir` (`home.rs:336-343`) silently `chmod`s a group- or world-writable `keys/` or
  `dids/` of the caller's to `0700`, where readers refuse it, and `docs/identity.md:394-397` says commands stop with
  an error. A writer erases the sign that someone could have swapped files. One-line fix (warn): #443.
- **S-8 (B6):** lock files are made with the default mode (`store.rs:170`), so `0664` under umask 002, and since
  #424 `locked_message` (`:242-247`) cannot read them through the checked open. The message drops the holder's pid,
  which `README.md:188-191` promises. One-line fix (`0644`): #443.
- **S-9 (B7):** `list_keys` (`home.rs:236-241`) runs `check_one_link` on a directory at `keys/X.json`, which has two
  or more links, and warns "has 2 hard links … copy it back" with exit 0; `docs/identity.md:398-401` says it is
  refused. One-line fix: #443.
- **S-10 (B8):** `proof_created` (`crates/trustgraph-core/src/did/proof.rs:124-126`) reads `created` only from a
  proof object, while `credential.rs:337-362` accepts a one-element array. A relayer that wraps a valid proof in
  `[…]` makes a credential after a rotation be checked against the latest document and fail. It fails closed, and a
  retired key gains nothing. Report only: the fix (take `created` from the proof the verifier selects) is more than
  one line. Read, not run.

### Known, with new evidence

- **#435 (macOS `staff` parent, design-wanted).** A: on this Mac every human local account has primary group 20
  (`staff`), and daemons do not. Such a user can rename the home aside and rename another directory the victim owns
  into its place. The DID cache and its `served` floor are then gone, and so are the `replaced-N` logs that make
  `key new --force` refuse; A rated it low-to-medium. B: the default home is under `~/Library` (`0700`), so only a
  custom `--home` or `TRUST_HOME` is exposed; `$HOME` here is `0750 staff`. B also found that a **root-owned**
  group-writable parent of any group is tolerated (`io.rs:624-626`, `/Applications` is `0775 root:admin`), while the
  README says "of yours". B rated it low. **Settled: low** (a non-default home under a `g+w` parent plus a second human
  account; the gain is that of arc #5 S-1). Evidence and rating went to #435 as a comment; its labels are unchanged.
- **#379** (check-then-create race on the home link walk) covers S-4's write side; S-4's read side is new.
- Known, not re-reported: #434 (a `write_new` crash leaving two links fails closed), #433 (umask-002 test gaps), #429
  and #430 (resolver cache), #428 (capped-read wording), #422 (base58 in core, owner-action), #400, #271.

## Settled between the reviewers

- **B1 (S-1): medium, not low.** Arc #5 rated its two-condition rollback (S-1, #419) low, where the first condition
  (a slow clock) is not the attacker's to choose. Here a local user triggers the first condition at will, the second
  is exactly the threat the floor defends against, and the guarantee is lost silently (one warning that misleads:
  it says to move the file aside, not that the floor is gone) and permanently. The rubric's "a deletion or backup
  that silently loses its guarantee" fits. The arc's own change made it. The brief's question, settled: yes, the
  nlink refusal treats a refused entry as absent (`resolver.rs:465-470` returns `None`), and the fetch then overwrites
  it, rather than stopping. Own issue (#438), not batched.
- **A1 = B4 (S-2): medium wins over info.** (The director's note named B5; sonnet's ACL finding is B4, and B5 is S-7.)
  A reproduced key files written by `trust` carrying an inherited read entry, so the gain is secret keys, and the
  `0600`/"takes their access away" promise in `docs/identity.md` is void. It needs a second condition (an inheritable
  ACL above the home), which is not a default on a personal Mac: medium, not high. B's info rating covered only a home
  with a write ACL the user set. One issue (#439).
- **A3 = B2 (S-4): low wins over info.** B ran a path (a) where the repointing directory is on neither walk, so
  `trust` uses a different home than the one named; that is a README promise broken with small gain. A's read-only
  `/tmp` path (b) is in the same issue.
- **A2 (S-3): low, batched with S-4 in #440,** not with S-2. S-2 is a medium and has its own issue; S-3 and S-4 are
  both `check_home` in `io.rs` and fit one small PR.
- **B3 (S-5): low.** Denial of service only, as arc #5 S-3 and S-4 were. A new issue, since #421 is closed and covered
  label and `updateKeys` caps, and #422 is base58 in the gated files. `did/mod.rs` is not gated, so no owner-action.
- **A4 (S-6): info, filed** as one small docs issue (#442), as the director asked; both lines are in #436's files.
- **B5, B6, B7 (S-7 to S-9): info, filed together** (#443): each fix is one line.
- **B8 (S-10): info, report only.**
- **#435: A low-to-medium, B low. Low wins** (see above).
- **Single-reviewer findings re-checked in the code at `6fe839d`:** B1 (`io.rs:572-586`, `resolver.rs:368-376`,
  `:457-478`, `:530-549`, `:585-603`), A2 (`io.rs:541-555`, `:605-641`), B3 (`did/mod.rs:277-278`, `:346-361`), A4
  (`io.rs:386-395`, `resolver.rs:264-280`, `docs/identity.md:405-416`), B5 (`home.rs:330-345`), B6 (`store.rs:163-173`,
  `:238-250`), B7 (`home.rs:228-242`), B8 (`did/proof.rs:118-126`). All were confirmed and none was dropped.

## Checked and sound

- **Hard links (#415):** `check_one_link` runs on the opened handle in every home open: `open_home_file_with`
  (`io.rs:155-162`; contacts, `following.json`, the store read, refresh, copies and append, DID cache entries),
  `open_keystore_file_unix` (`:319-333`; key files, identity records, kept keys) and `list_keys` (`home.rs:236-237`)
  (A, B). Apart from S-1 and S-9.
- **Write bits (#417):** `check_owner` refuses `mode & 0o022` on files and directories, the keystore directory, the
  cache directories (`resolver.rs:501-520`) and the home (`io.rs:609`). `create_private_dir` refuses another user's
  `keys/` or `dids/` (A, B). Apart from S-2, S-7.
- **Writers under umask 002 (#424):** A ran it: data files `0644`, keys `0600`, `keys/` and `dids/` `0700`, the home
  `0755`; the store append opens with `0o644` (`store.rs:734-741`). Lock files are the exception (S-8).
- **`check_home` (#405, #424):** run first by every command that reads the home (`commands.rs:42-44`; `id`, `info`
  and `completions` read none). It walks the given and the canonical path's ancestors and refuses another non-root
  user's directory or a world-writable, non-sticky one; a missing home is checked at its first existing ancestor
  (A, B). Apart from S-3, S-4 and #435.
- **Arc #5 S-5 and S-6 fixes:** the stray next key goes through the no-follow keystore open with a size cap
  (`did.rs:512-536`), and `did.rs:388` uses `symlink_metadata`, so a dangling link refuses `key new --force` (A, B).
- **The clock-free floor (#419, #425):** only the floor skips the clock (`resolver.rs:383`, and `floor` in
  `cached_webvh`); a fetched log and a `--log` keep the bound; the clock check is the only check skipped
  (`core did/webvh.rs:693-694`). Offline a clock-refused entry is not used (#429 is its message) (A, B).
- **`served` always written (#416):** `resolver.rs:593-598`; an entry without it is a miss (`:472`) (A, B).
- **Cache warnings (#418):** one per DID per run; `write_cache` checks `cache_usable` before making a directory (A, B).
- **Local feed caps (#420, #426):** `read_local` (`feeds.rs:299-311`) reads through `take(limit + 1)` with the web
  limits at both call sites, before any parse or digest. Arc #5 S-2 fixed (A, B).
- **Core caps (#421, #427):** `updateKeys` strings and witness ids are capped before base58, and a non-ASCII `did:web`
  label before punycode (`web.rs:199-206`). Arc #5 S-3 (webvh half) and S-4 fixed; the `did:key` and `proofValue`
  half is #422 (A, B).
- **Signing-gated files:** `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs`, `test-vectors/` and
  `schema/v1/context.jsonld` are unchanged in `9987ef7..6fe839d` (A, B).
- **Case-insensitive file systems:** the arc adds no name comparison; #400 remains (B).

## Not reviewed

- Anything that needs a second uid: S-1's link step, S-2's and S-3's cross-user access, S-4 (b), a parent another
  user owns (#433 adds a seam for its test). The paths were read; the ACL entries were shown on disk.
- Linux behaviour (`O_PATH`, `protected_symlinks`, `protected_hardlinks`, POSIX ACLs beyond the mask argument),
  FreeBSD NFSv4 ACLs, Windows.
- `http.rs`, the web half of `feeds.rs`, `jose.rs`, core JSON limits beyond #427, the WASM and Node wrappers, supply
  chain and release (all unchanged in this arc or outside lane b).
- `ReplacedIdentity::copy_kept` / `finish`, `KeptKeys`, and the `rotate` / `create` crash orders.
- Unverified subagent notes (B), not counted: each signature check scans every did:webvh version (bounded by the size
  caps); the `docs/feeds.md` retired-key sentence versus key choice by `proof.created` (#271); a home that does not
  exist at check time, made by another user before a slow command writes (close to #379).

## Since last review

Compared with [`2026-12-08-security-review-arc5.md`](2026-12-08-security-review-arc5.md) at `9987ef7`.

- **Fixed** (issue closed, and A, B or the merge seat re-read the code at `6fe839d`):
  - Arc #5 S-1 (#419), by #425: the cached log is verified without the clock bound when it is only the floor.
  - Arc #5 S-2 (#420), by #426: local feed reads are capped.
  - Arc #5 S-3 (webvh half) and S-4 (#421), by #427: `updateKeys` and witness ids capped before base58, a `did:web`
    label before punycode.
  - Arc #5 S-5 and S-6 (#415), by #424: the stray next key is opened no-follow, and a dangling key link refuses
    `--force`. #424 also closed #417 (write bits) and #405 (home parents); #425 closed #416 and #418.
- **Still open:**
  - Arc #5 S-3, the `keys.rs` / `credential.rs` half: #422 (owner-action). Open for 2 reviews.
  - 2026-12-07 S-3 and S-13: #271 (owner-action), open for 6 reviews. Not re-checked.
  - Arc #5 S-7 and S-8 (report only): open for 2 reviews. Not re-checked.
  - Arc #3 S-10 (report only), open for 4 reviews; 2026-12-08 S-8 and S-9 (report only), open for 5 reviews. Not
    re-checked.
- **New:**
  - S-1: new code (#424's link-count check, meeting #408's cache read that maps a refusal to a miss).
  - S-2: old code, newly found; #424's write-bit checks made the promise it breaks sharper.
  - S-3: old code, newly found (`check_uid`); S-4: new code (#424's `check_home`).
  - S-5, S-10: old core code, newly found.
  - S-6: new docs and comment drift from #424 and #425. S-7: old code under a new promise (#424's docs). S-8, S-9:
    new code (#424).
- **Regressed:** none. S-1 is new behaviour rather than a fix undone: before #424 a hard link to a cache entry did
  nothing, and arc #5 listed the cache-floor rules as sound.

`last: 0/0/0/5/3 → now: 0/0/2/3/5`

Last report's "not reviewed" items covered this time: origin/next past `9987ef7`, and the PRs then open (#424 to #427,
now merged, read whole). Anything needing a second uid is still read, not run.
