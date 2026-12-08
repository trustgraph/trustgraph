# Security review: lane b arc round #4, 2026-12-08

|                 |                                                                                                                                                                                                                                                            |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Date            | 2026-12-08                                                                                                                                                                                                                                                 |
| Commit          | `8dba37f58c18db46359ac38b6ec1bdc71fc6811b` (origin/next; the fleet's base is `next`)                                                                                                                                                                       |
| Reviewers       | Opus (`opus`, ids A), Sonnet (`sonnet`, ids B), both at high effort; merged by an Opus merge seat                                                                                                                                                          |
| Scope           | Lane b arc security round #4: what landed in `52c80ef..8dba37f`, the files changed by PRs #387 #393 #396 #398 #401                                                                                                                                         |
| Weighted        | CLI `io.rs` (`open_home_file`, `read_json_file`), `home.rs` (`read_keystore_file`, `lock_identity`), `did.rs` (identity lock, `save_key` refusal, copies before `-o`), `resolver.rs` (cache owner checks, future dates, `warn`), `store.rs`, `contacts.rs`, `commands.rs` (`supersession`), `feeds.rs`, `cli.rs`; `README.md` and `docs/identity.md` promises |
| Method          | Code reading (A alone; B with two slice subagents); offline proof runs of `trust` built at `8dba37f` in throwaway homes on a case-insensitive APFS volume, with a loopback test origin for the resolver (A for A1, A2; B for B1–B5). A ran `cargo test -p trustgraph-cli`. One uid only. No full gate. The merge seat re-read the code for every finding |
| Findings        | critical 0 · high 0 · medium 2 · low 1 · info 2                                                                                                                                                                                                            |
| Previous report | [`2026-12-08-security-review-arc3.md`](2026-12-08-security-review-arc3.md) (`52c80ef`)                                                                                                                                                                     |
| Review issue    | none (run on the director's go)                                                                                                                                                                                                                            |

## Summary

No critical or high finding. Every fix of the last report that landed holds where the reviewers re-read it (signature
index, identity lock, owner checks on opened handles, future cache dates, escaped warnings). The two mediums share one
cause, old code under a new promise: the trust home's root files are opened through a link at their own name, and only
the link's target owner is checked. In a `--home` another local user can write, a planted link makes `trust` copy a
secret key into a world-readable file (S-1, #409) or append records to any file the victim can write, a shell startup
file included (S-2, #410). The low is the key loss arc #3 S-3 named, through a two-step path #396 missed (S-3, #411).
Nothing here must block a release that does not promise shared homes; #409 and #410 should land before any doc
invites one.

## Findings

| Id  | Sev    | Service          | Finding                                                                                                  | Found by    | Issue          |
| --- | ------ | ---------------- | -------------------------------------------------------------------------------------------------------- | ----------- | -------------- |
| S-1 | medium | CLI home files   | A link planted at `contacts.json` or the copies file is followed; a secret key can land in a `0644` file | B1, A2      | #409           |
| S-2 | medium | CLI store        | The store append follows a planted `atoms.ndjson` link into any file the victim can write                | B2, A2      | #410           |
| S-3 | low    | CLI identity     | `did web create --force`, then `key new --force`, destroys a did:webvh DID's only update key             | A1, B3      | #411           |
| S-4 | info   | CLI identity     | `key --force` treats any key-load failure as "not an update key"                                         | B4          | #411           |
| S-5 | info   | CLI resolver     | A cached log dated ahead of the local clock counts as absent, so an older log replaces it                | B5          | #403 (comment) |

### S-1 (medium) CLI home files: a link planted at `contacts.json` or `atoms.ndjson.copies` is followed; a secret key can land in a `0644` file

- **Found by:** B1 (rated high), A2's read half (rated low); see "Settled". Re-checked by the merge seat.
- **Where:** `crates/trustgraph-cli/src/io.rs:126-149` (`open_home_file`: `options.open(path)` follows a link, then
  `check_owner` on the opened target); `contacts.rs:42` (load), `:60` (save, `write_atomic(…, FileMode::Default)`);
  `feeds.rs:441-442` (`Following::load`); `store.rs:555-609` (`save_copies` keeps unparsed lines as they are and writes
  them with the default mode); `home.rs:38-42` (`KeyFile`, a JSON object of strings). Contract: `README.md:170-173`,
  new in #398.
- **Impact:** second condition: the victim's `--home` / `TRUST_HOME` is a directory another local user can write
  (group-writable, not sticky: the #378 scenario). That user cannot plant a file they own any more (#398), but can
  plant a link they own, aimed at a regular file the victim owns; the owner check passes.
  - A key file loads as a contact book without error. The victim's next `contact add` or `contact rm` there replaces
    the link with a new `0644` file (umask 022) holding the secret key, in a directory the attacker can read;
    `contact list` prints it.
  - The copies file, linked to any victim-owned file, is rewritten into the shared home with the default mode on the
    next refused proof-set copy, which a feed can supply.
  - Read redirect (A2): a linked `contacts.json` or `following.json` whose target the attacker wrote (a file they sent)
    aims `@bob` at the attacker's DID, the arc #3 S-5 contacts path #398 meant to close, or picks the feeds `pull`
    fetches.
- **Evidence:** B, run: `contact add` in a home whose `contacts.json` was a link to another home's key file left a
  `-rw-r--r--` `contacts.json` holding `secretKeyMultibase`; a linked copies file holding a `0600` file's lines became
  `-rw-r--r--` after two `add`s. A, run: a linked `contacts.json` made `--target @bob` resolve to its DID. The foreign
  owner of the link is read, not run (one uid).
- **Fix:** do not follow a link at the final component in `open_home_file` (`O_NOFOLLOW`, refusing a link with an
  error naming it), or `symlink_metadata` first and refuse a link another user owns; then the readers never reach the
  write. Narrow `README.md:170-173` only if some links stay followed. Not human-gated.
- **Issue:** #409 (P2). Touches `io::open_home_file`, which open PR #407 refactors (#404).

### S-2 (medium) CLI store: the append follows a planted `atoms.ndjson` link into any file the victim can write

- **Found by:** B2 (rated high), A2's write half (rated low); see "Settled". Re-checked by the merge seat, including
  the shell step with a hand-made record line.
- **Where:** `crates/trustgraph-cli/src/store.rs:719-723` (`create(true).append(true).open(&self.path)`: no link,
  owner, type or non-blocking check), `:732-735` (the rollback open, the same); `:698-700` checks only the directory.
  The earlier read (`store.rs:258-262`, through `open_home_file`) checks the link's target.
- **Impact:** second condition as S-1. A link at `atoms.ndjson` aimed at a file the victim can write gets the record
  lines of the victim's next `add` or `pull` appended; a dangling link creates its target. When the target is a zsh
  startup file, zsh runs a command substitution inside a JSON string of the appended line before it fails on the
  line, so an atom the victim stores (from a feed the attacker publishes, or a file they send) runs code as the
  victim at their next shell. Without any attacker atom, the target is corrupted (a key file stops loading).
- **Evidence:** B, run: `atoms.ndjson` linked to a stand-in startup file; `trust add` reported `added: true`, and
  sourcing the file in `zsh -f` created the marker the atom named. A dangling link created its target; a linked key
  file stopped loading. A, run: an append landed in a linked victim file. A found no code path because a record line
  is not a useful command; B's and the merge seat's runs show zsh expands inside it anyway.
- **Fix:** open for append and for the rollback with `O_NOFOLLOW | O_NONBLOCK`, then check on the handle that it is a
  regular file the caller owns before writing. Old code, newly found; distinct from #379 (no race). Not human-gated.
- **Issue:** #410 (P2). Same shape as #409; one PR may take both.

### S-3 (low) CLI identity: `did web create --force`, then `key new --force`, destroys a did:webvh DID's only update key

- **Found by:** A1, B3 (both; both reproduced it on APFS). Re-checked by the merge seat.
- **Where:** `crates/trustgraph-cli/src/did.rs:364-380` (`refuse_to_replace_an_update_key` reads only the current
  `dids/NAME.json`; a did:web identity returns `Ok` at `:365`); `:213-240` (`web_create` replaces any identity with
  `--force`); `:687-711` (`copy_kept` copies the record and its `next` / `retired-N` keys, never `keys/NAME.json`).
  Docs: `docs/identity.md:147-151`, `:203-209`. New code: #396.
- **Impact:** no attacker; the owner's own two documented steps. A did:webvh identity without `--prerotate` has one
  update key, `keys/NAME.json`. `did web create --key NAME --force` moves the did:webvh identity aside but leaves its
  key in `keys/NAME.json`; the did:web key change the docs then describe (`key new NAME --force`) sees a did:web
  identity and replaces it. The did:webvh DID, still published and verifying, can never be updated or deactivated
  again: arc #3 S-3's consequence, which #396 closed for the direct path only.
- **Evidence:** A and B, run: `key new`, `did webvh create`, `key new --force` (refused, as #396 intends), `did web
  create --force`, `key new --force` (succeeds); afterwards no file under the home holds the log's update key.
- **Fix:** have `copy_kept` also copy `keys/NAME.json` aside (`NAME.replaced-N.key.json`, `write_new`, `0600`) when the
  replaced log lists it in `updateKeys`, or make the refusal read the `replaced-N` logs too; say which in
  `docs/identity.md:147-151`. Not human-gated.
- **Issue:** #411 (P2, batch with S-4)

### Info

- **S-4 (B4):** `did.rs:371` (`let Ok(old) = home.load_key(name) else { return Ok(()) };`). A key file whose secret is
  intact but does not load (mode `000`, owned by root after a restore, a wrong `did` field, an I/O error) is replaced
  with no refusal and no copy, though `docs/identity.md:147-151` says `--force` refuses. The code comment calls this
  deliberate ("loses nothing `trust` could use"), but the owner could still recover that key. B reproduced it with
  `chmod 000`. Fix: pass only when the file does not exist. Small, in `refuse_to_replace_an_update_key`, so it rides
  with S-3 in #411.
- **S-5 (B5):** `resolver.rs:309` (`(Some(now), _) => verify_webvh(&now).ok()`) and `:630-633` (`verify_webvh` passes
  `Some(Timestamp::now())`). When the local clock is behind the cached log's last version by more than 5 minutes, the
  cached log counts as no prior, and whatever the host serves is written with no extension check and no warning,
  against `docs/identity.md:231`. Path: a clock set back or a fresh VM, and a host serving the pre-rotation log. B
  reproduced it with a loopback origin. Open PR #408 (head `3b8fe32`) rewrites this line but keeps the clock bound, so
  the evidence went to #403 as a comment rather than a twin. Fix: compare against the prior verified without the
  clock bound.

### Known, not re-reported

- Links and foreign owners in `keys/` and `dids/` on reads: #390 (open PR #407). A FIFO in a local feed: #402. The
  `read_keystore_file` duplicate: #404. `--log` fork over the domain's log (arc #3 S-4): #403 (open PR #408). `cache/`
  and home parents not owner-checked: #405 (A2's linked-`cache/` route belongs there; #408 refuses a linked `cache/`).
  Double warnings and writes into a foreign `cache/did`: #406. The `.REPLACED-` infix: #400. The link-walk race: #379.
  The core key pick by `proof.created`: #271 (owner-action). A secret echoed on a bad key: #104.

## Settled between the reviewers

- **A2 = B1 + B2 (S-1, S-2): A rated low, B high. Medium wins, for both.** Both need a `--home` another local user can
  write, the second condition arc #3 S-5 and S-6 named; B's own note says a merger who counts it as one says medium.
  The rubric's high needs "a realistic path" with no such condition, and medium is "a real defect that needs a second
  condition". The gain is above arc #3's lows (a secret key; code as the victim), so not low. B re-checked in code:
  `KeyFile` is a map of strings (`home.rs:38-42`), so a key file loads as contacts, and `write_atomic` replaces the
  link with a default-mode file. A's "no code-execution path" is superseded: B's run and the merge seat's hand-made
  line both show zsh runs a command substitution inside an appended JSON string. Split in two issues because the
  opens differ (`open_home_file` for reads, the store's own append open).
- **A1 = B3 (S-3): both low.** Folded; A's fix (copy `keys/NAME.json` aside, or read the `replaced-N` logs) and B's
  agree.
- **B4 (S-4) kept at info:** documented as deliberate in the code comment, but the doc promise is unconditional; batched
  with S-3 because it is the same function.
- **B5 (S-5) and #403:** #403 is which log wins between a `--log` fork and the domain; B5 is a clock bound that drops
  the prior. Different defect, same line in `store_webvh`, which #408 edits; filed as a comment on #403, not a twin.
- **Single-reviewer findings re-checked in the code at `8dba37f`:** B4 (`did.rs:371`), B5 (`resolver.rs:309, 378,
  630-633`; #408's diff keeps `verify_webvh(&now.entry)`). Both confirmed; none dropped.

## Checked and sound

- **Identity lock (#396, arc #3 S-2):** every writer of an identity or its keys takes `dids/NAME.json.lock` and holds
  it to the end: `did webvh create` (`did.rs:123`), `did web create` (`:223`), `rotate` (`:254`, before
  `load_identity`), `key new/import --force` (`:354`). The lock is `create_new` (`store.rs:164`), so a link at its name
  is never followed. Case variants share one lock file on a case-insensitive volume. No nested locks (A, B).
- **`key --force` refusal (#396, arc #3 S-3):** fails closed on an invalid identity log (`did.rs:365-370`); checks the
  latest `updateKeys` (`:372`), also as `ALICE` for `alice` on APFS (B, run). Apart from S-3 and S-4.
- **`rotate` resume after a crash at each write (`did.rs:306-330`):** with the lock, no committed key is lost (A).
- **`create --force` order (#387, #386, #394):** kept keys load before any write; copies are new files made before
  `-o`; a failure removes only this run's copies; old kept keys are removed only after `save_identity` (A, B).
- **Owner checks on opened handles (#387, #398):** `read_keystore_file` (`home.rs:288-312`) and `open_home_file`
  (`io.rs:126-149`) check regular-file and owner on the handle they read, open non-blocking on Unix, and refuse a
  directory. Identity records go through it. Apart from S-1 (link at the name) and #390.
- **DID cache (#398, arc #3 S-5, S-7):** a future `fetched` is stale online (`resolver.rs:613-616`); a foreign-owned
  entry or `cache/did` is skipped and refetched (`:348-365`). Apart from S-5, #403, #405, #406.
- **Warning escaping (#398, arc #3 S-8, S-9):** resolver warnings through `warn` (`resolver.rs:621-626`); store and
  copies skipped-line warnings escaped (`store.rs:320-323`); contact-name warnings escaped (`contacts.rs:43-49`).
- **Signature index (#393, arc #3 S-1):** `held_copy` is two lookups (`store.rs:619-629`); `own_signatures` stays
  aligned with `records`; `supersession` hashes each distinct `replaces` ID once (`commands.rs:432-457`), pinned by
  #397's test; no cross-issuer withdrawal (A, B).
- **Lock-holder read (#395):** read through `open_home_file` (`store.rs:238-241`), so a FIFO lock file is refused.
- **Signing-gated files:** `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs`, `test-vectors/`, `schema/` are
  unchanged in `52c80ef..8dba37f`.

## Not reviewed

- Anything needing a second uid: S-1's and S-2's foreign-owned link, and the foreign-owner paths of #398's checks
  (read, and covered by the crate's `AsUser` tests). Linux behaviour (`fs.protected_symlinks` stops S-1 and S-2 only in
  a sticky, world-writable directory); Windows.
- The store's per-open cost of `others` lines with very large proof sets (A); the resolver keeping every distinct
  did:web document of a run in memory, 8 MiB each with no total cap (B, unconfirmed, not measured).
- The store append opening a FIFO swapped in after `Store::open` (a race, #379's class).
- `http.rs`, the fetch code in `feeds.rs`, core `did/`, the WASM and Node wrappers, supply chain: unchanged in this arc
  or out of its scope.
- origin/next past `8dba37f`; open PRs #407 and #408 beyond their scope text (S-5 checked against #408's diff only).

## Since last review

Compared with [`2026-12-08-security-review-arc3.md`](2026-12-08-security-review-arc3.md) at `52c80ef`.

- **Fixed** (issue closed and the code re-read at `8dba37f` by A, B or the merge seat):
  - arc #3 S-1 (#388) by #393.
  - S-2 (#389) by #396.
  - S-3 (#389) by #396 for the direct path; the two-step path is new S-3 (#411).
  - S-5 (#391) by #398 for files another user owns; a link they own is new S-1 and S-2 (#409, #410); `cache/` and the
    home parents are #405.
  - S-7, S-8, S-9 (#391) by #398.
- **Still open:**
  - arc #3 S-4: #391 closed, but the fix was split out to #403 (open PR #408); not on next, open for 2 reviews.
  - arc #3 S-6: #390 (open PR #407), open for 2 reviews.
  - arc #3 S-10 (report only): open for 2 reviews; not re-checked.
  - 2026-12-08 S-8 and S-9 (report only): open for 3 reviews; not re-checked.
  - 2026-12-07 S-3 and S-13: #271 (owner-action) still open, for 4 reviews; not re-checked.
- **New:**
  - S-1, S-2: old code (link following in the home-file reader and the store append), newly found; the promise they
    break (`README.md:170-173`) is new in #398.
  - S-3: new code (#396's refusal) with a gap; the class of arc #3 S-3.
  - S-4: new code (#396, `did.rs:371`).
  - S-5: old code (the clock bound in `verify_webvh` on the prior log), newly found.
- **Regressed:** none.

`last: 0/0/1/5/4 → now: 0/0/2/1/2`

Last report's "not reviewed" items covered this time: none in full. Anything needing a second uid is still read, not
run.
