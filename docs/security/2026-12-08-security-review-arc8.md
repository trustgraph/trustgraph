# Security review: lane b arc round #8, 2026-12-08

|                 |                                                                                                                                                                                                                                                                                                     |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Date            | 2026-12-08                                                                                                                                                                                                                                                                                          |
| Commit          | `97058d3dec5cca8a3eb51745a7eb1a8e4c38e4ed` (origin/next; the fleet's base is `next`)                                                                                                                                                                                                                |
| Reviewers       | Opus (`opus`, ids A), Sonnet (`sonnet`, ids B), both at high effort; merged by an Opus merge seat                                                                                                                                                                                                   |
| Scope           | Lane b arc security round #8: what landed in `21bfb77..97058d3`, the lane b PRs #471 (`resolver.rs`, `docs/identity.md`) and #467 (test setup only); lane a's #466 and #474 read only where the resolver reaches them                                                                               |
| Weighted        | CLI `resolver.rs` (#471: the refused-entry advice, the `lstat` that fails closed, the run budget `MEMO_BUDGET`, bounded `did.json` echoes, one read of a refused entry), its callers in `commands.rs` (`lens`, `current_unchecked`), `test_fs.rs` and the #467 hunks                                |
| Method          | Code reading. Both built `trust` at the pin and ran it in throwaway homes on case-insensitive APFS, one uid; B also against loopback servers (`TRUST_DID_TEST_ORIGIN`) and ran the resolver unit tests (50 passed). No full gate. The merge seat re-read the code for every single-reviewer finding |
| Findings        | critical 0 · high 0 · medium 1 · low 2 · info 1                                                                                                                                                                                                                                                     |
| Previous report | [`2026-12-08-security-review-arc7.md`](2026-12-08-security-review-arc7.md) (`21bfb77`)                                                                                                                                                                                                              |
| Review issue    | none (run on the director's go)                                                                                                                                                                                                                                                                     |

## Summary

No critical or high finding. Every arc #7 fix that landed holds (S-1, S-4, S-5 by #471 for #468; S-2, S-3 by #471 for
#469). The top finding, S-1 (medium, evidence on #481, now P1), is in #471's new run budget: once a run has spent it,
`trust lens` ignores an honest issuer's `replaces`, so a withdrawn rating counts again, with exit 0 and a stderr warning
only. S-2 and S-3 (low, #484) are gaps in #471's refused-entry advice and echo bounds. Nothing else must wait on a fix;
#439 (macOS ACLs, medium) is still open.

## Findings

| Id  | Sev    | Service      | Finding                                                                                             | Found by | Issue  |
| --- | ------ | ------------ | --------------------------------------------------------------------------------------------------- | -------- | ------ |
| S-1 | medium | CLI lens     | A spent run budget makes `trust lens` ignore an honest issuer's `replaces`, so a withdrawal is lost | B1       | #481   |
| S-2 | low    | CLI resolver | The refused-entry advice says to copy the entry back, also when another user owns or can write it   | A1       | #484   |
| S-3 | low    | CLI resolver | A redirect's `Location` header is echoed whole, memoised and not counted                            | B2       | #484   |
| S-4 | info   | CLI resolver | The run budget counts JSON bytes, not memory; a did:webvh version's parsed copy is not counted      | A2, B3   | report |

### S-1 (medium) CLI lens: a spent run budget makes `trust lens` ignore an honest issuer's `replaces`

- **Found by:** B1 (sonnet only). Re-checked by the merge seat: `current_unchecked` (`commands.rs:409-422`) resolves
  offline, in store order, the issuer of each record with `replaces`; a failed `resolve` in `StoredCheck::problem`
  (`:350-353`) becomes a problem, the `replaces` is dropped with `eprintln!` only, and `lens` goes on (`:645`).
  `charge` (`resolver.rs:350-363`) fails any lookup past `MEMO_BUDGET` (`:67`).
- **Where:** `crates/trustgraph-cli/src/resolver.rs:350-363`, `:67`; `crates/trustgraph-cli/src/commands.rs:350-353`,
  `:409-422`, `:645`. Contract: `docs/protocol.md` §6 (consumers must apply explicit replacement).
- **Impact:** an issuer who was rated and then had the rating withdrawn gets it counted again in the victim's default
  `trust lens` (no `--signed-only`), and in any `--rollup` the victim signs from it. A withdrawal silently loses its
  guarantee.
- **Evidence:** the second condition: the attacker's own signed atom carrying any `replaces` is already in the
  victim's store ahead of the withdrawal (an `add` or a followed feed; it can be planted long before), and the
  attacker's `did.json`, cached when it was added, is padded to just under the budget. That document is charged first;
  the honest issuer's lookup then fails the budget and their withdrawal is ignored. B ran it at the pin: without the
  attacker's atom the lens lists only the honest issuer; with it, the withdrawn rating comes back (`score 1.0`), exit
  0, one stderr warning naming the budget. One issuer is enough, as `weight` counts compact JSON and a long-written
  number weighs more than it costs to send. Not reachable before #471 (no budget). The `did:webvh` variant was read,
  not run. Also read: `pull` uses one `Resolver` for every feed (`commands.rs:63`), so a hostile feed followed first
  can fail later `did:web`/`did:webvh` feeds and new withdrawals never arrive (loud).
- **Fix:** the property: using up the budget must never make a `replaces` or a revocation be ignored while the run
  still exits 0. #481's option (a) (evict and re-resolve on a miss; here a re-resolve is a cache read) meets it, as
  does resolving for the supersession check without keeping the document; failing those, a budget refusal in
  `current_unchecked` fails the run. #481's option (c) (report loudly) does not. Test with a small `TEST_MEMO_BUDGET`:
  a withdrawal stays withdrawn. Not human-gated.
- **Issue:** #481 (evidence added as a comment; raised from P2 to P1).

### S-2 (low) CLI resolver: the refused-entry advice says to copy the entry back, also when another user owns or can write it

- **Found by:** A1 (opus only). Re-checked by the merge seat: the message at `resolver.rs:676-682` is one text for
  every refusal, and the `lstat` at `:664-665` that would tell the reasons apart is already in hand.
- **Where:** `crates/trustgraph-cli/src/resolver.rs:664-682`; `docs/identity.md:240-250`. Inner texts it wraps:
  `io.rs:549` (mode), `io.rs:574` (owner).
- **Impact:** a local user who could write the victim's did:webvh cache entry (it is group- or world-writable, or they
  own a file at its path) and holds an update key the DID rotated out writes a valid fork log into it. `trust` refuses
  the entry, as it should, but the advice says to restore it as one file you own, "which keeps that log". A victim who
  does so pins the fork as the floor: the honest log is then refused, offline and online, as not extending it, until
  `trust did forget`.
- **Evidence:** A ran the mode variant at the pin: two rotations from one v1 give an honest and a fork v2; after `chmod
g+w`, writing the fork into the entry and following the advice, `did resolve --offline` returns the fork and `did
resolve --log honest.jsonl` keeps it with a "does not extend the cached one" warning. The owner variant needs a
  second uid and was read only. With only a second hard link (arc #6/#7 S-1's actor) the content is still the
  victim's, and the advice is right. Low, not medium: it needs write access to the entry, a rotated-out key and the
  victim following the advice; `trust` writes entries `0644` into an owner-checked `cache/did`.
- **Fix:** choose the advice from the `lstat`: caller-owned and not writable by others (so the refusal is the link
  count): today's text. Otherwise: the content may be another user's; do not copy it back; remove it with
  `trust did forget` and resolve from a host or issuer log you trust, knowing the floor is gone. Match
  `docs/identity.md`. Add a test (append-only). Not human-gated.
- **Issue:** #484 (P2, batched with S-3).

### S-3 (low) CLI resolver: a redirect's `Location` header is echoed whole, memoised and not counted

- **Found by:** B2 (sonnet only). Re-checked by the merge seat: `fetch` maps the transport error through
  `crate::http::error` (`resolver.rs:864-865`), which passes ureq's error whole (`http.rs:144`); `resolve` keeps the
  formatted error in the memo (`resolver.rs:338-341`) and `charge` counts only successes.
- **Where:** `crates/trustgraph-cli/src/resolver.rs:864-865`, `:338-341`, `:350-363`; `crates/trustgraph-cli/src/http.rs:135-146`.
- **Impact:** an issuer's host answers `did.json` with a redirect whose malformed `Location` is tens of KB. The error
  carries it whole, is printed for every credential of that issuer, and is held to exit for each distinct DID. Output,
  disk or memory a host can run up; a cost only. A gap in arc #7 S-3's bounding, which covered only the `did.json`
  echoes.
- **Evidence:** B measured 12.0 MB of stdout from 200 credentials (125 KB of input), and 356 MB peak RSS over 5000
  distinct DIDs (3.2 MB of input). ureq's header limit caps one copy, so growth is linear.
- **Fix:** bound the transport error text in `fetch`, or cap the string at the memo insert at a few KB (long enough
  for the refused-entry advice). Do not charge errors to the budget: that feeds S-1. Not human-gated.
- **Issue:** #484 (P2, batched with S-2).

### Info

- **S-4 (A2, B3):** `weight` (`resolver.rs:162-191`) counts compact JSON bytes. A did:webvh `Version` keeps `state` and
  a parsed `document` (`crates/trustgraph-core/src/did/webvh.rs:178`, `:186`) but is charged for `state` once (A), and
  the index clones a document again (`resolver.rs:1025`). B measured two `did:web` issuers of dense `{"":0}` items:
  5 KB of input reached 3.50 GB peak RSS, within the budget. The bound holds (arc #7 S-2 was unbounded: 7.4 GB at 10
  credentials), and `MEMO_BUDGET`'s comment and `docs/identity.md:275-279` already say a document takes many times
  its size in memory. Report only: A's one-line fix (count `state` twice) lowers the effective budget, which makes S-1
  easier until #481 lands; B's fix (keep less: no `extra`/`service`, not both `state` and `document`) is more than a
  line. The note went to #481 so its fix does not shrink the budget to compensate.

### Known, not re-reported

#481 (now carries S-1), #480, #472 (PR #482 open), #439 (macOS ACLs, medium), #435, #400, #379, #369, #366, #283,
#271, #422, #464, #465, #360, #309.

## Settled between the reviewers

- **B1 (S-1): medium, evidence on #481, not a twin.** Same root cause as #481 (a spent budget fails later lookups),
  but #481 described only skipping honest issuers (a denial). B1 is the reverse effect in the default lens: only the
  withdrawal is dropped, so a withdrawn rating counts again. Medium per "Severity": a real defect with a named second
  condition (the attacker's replacing atom stored ahead of the withdrawal), and a withdrawal that silently loses its
  guarantee. So #481 rises from P2 to P1, with the fix property stated on the issue.
- **A2 and B3 (S-4): one info finding.** Both say the budget weighs JSON bytes, not memory; A names the uncounted parsed
  copy, B measures the peak. Not #481's fix area (that one is what happens when the budget is spent, not how it is
  weighed), so report only, with a note on #481.
- **A1 and B2 (S-2, S-3): low each, one area:cli batch issue (#484).** Both are gaps in #471's own changes in
  `resolver.rs` (the advice; the echo bounds). No open issue covered either (#468 and #469 are closed).
- **No severity disagreement and no finding dropped.** Single-reviewer findings re-checked by the merge seat at
  `97058d3`: B1 (`commands.rs:340-353`, `:400-422`, `:630-645`; `resolver.rs:55-86`, `:320-363`), A1
  (`resolver.rs:655-690`), B2 (`resolver.rs:855-870`; `http.rs:135-146`).

## Checked and sound

- **Arc #7 S-4 (#471): a refusal never becomes a miss.** Only `NotFound` from `lstat` is a miss; any other error fails
  closed, a regular file fails closed (`resolver.rs:137-142`, one `lstat` at `:664-665`). An unsearchable `cache/did`
  fails closed and names the directory (`:668-674`; test `:2533-2562`) (A, B).
- **The `lstat`/open race:** changing the entry between the open and the `lstat` needs write access to `cache/did`,
  which `cache_usable` refuses to another user (`:719-737`); `trust`'s own renames leave a regular file, still refused;
  a renamed-over inode has `nlink` 0 (A, B).
- **No refusal turns into success in the resolver:** `cached` (`:765`) and `store_webvh` under the lock (`:536`)
  propagate it, so `--log` is refused too (A, B). S-1 is in how a caller reads a refusal.
- **Arc #7 S-5 (#471):** a failed first lookup returns before the refetch branch (`:288-298`) and is memoised, so a
  refused entry is read once per run; a failed signature still refetches (A, B; test `:2438-2456`).
- **Arc #7 S-1 (#471), hard-link case:** the advice names no `--log` step and gives `forget` only with its cost
  (`:676-682`; tests `:2397-2418`, `:2566-2580`); `docs/identity.md:240-251` matches. Apart from S-2 (A, B).
- **Arc #7 S-3 (#471):** the `did.json` parse error and `doc.id` are bounded (`:389-393`); core's `DidDocument` and
  did:webvh errors bound their own echoes or echo validated values; `bounded` cuts at a char boundary (`:146-151`).
  Apart from S-3 (A, B).
- **Arc #7 S-2 (#471) accounting:** every outcome entering the memo goes through `charge`, cached and fetched alike,
  a refetch included; `weight` covers every variable-size `Version`/`Parameters` field but `document` (S-4); shared
  lists are deduplicated by address while all are alive; the counting writer cannot fail and the sums saturate. The
  one uncharged insert, `add_webvh_log`, takes one user-given log per `did resolve` (`did.rs:447-454`) (A, B).
- **`--signed-only`:** an issuer's outcome is memoised, so all of its records pass or all are skipped; no withdrawal is
  lost there (B, run).
- **Test seams:** `TEST_MEMO_BUDGET` and its read are `cfg(test)` (`resolver.rs:73-86`); `mod test_fs` is `cfg(test)`
  (`main.rs`); every #467 hunk in `io.rs`, `contacts.rs`, `store.rs`, `prompt.rs` is test-only. The only release seam
  is still the loopback-only `TRUST_DID_TEST_ORIGIN` (A, B).
- **#474 on the resolver's paths:** the `jose` errors it reaches bound their source, issuer, document id, `alg` and
  parse text (B).
- **Signing-gated files:** `credential.rs`, `keys.rs`, `canonical.rs`, `id.rs`, `test-vectors/` and
  `schema/v1/context.jsonld` are unchanged in `21bfb77..97058d3` (A, B).

## Not reviewed

- Anything that needs a second uid: S-2's owner variant, the hard-link and foreign-owner refusals (read, not run).
- S-2's online path, S-1's `did:webvh` variant and the `pull` ordering note, S-4's did:webvh copies: read, not run.
- Linux and Windows (`refused_in_place` on a Windows sharing violation).
- Lane a's #466 (`AssertionKeys`) and #474 beyond the resolver's paths.
- `feeds.rs`, `http.rs` beyond `error` and `read_body`, the WASM and Node wrappers, supply chain.

## Since last review

Compared with [`2026-12-08-security-review-arc7.md`](2026-12-08-security-review-arc7.md) at `21bfb77`.

- **Fixed** (issue closed, and the code re-read at `97058d3`):
  - Arc #7 S-1, S-4, S-5 (#468), by #471: the advice keeps the floor for a hard link, the `lstat` fails closed, a
    refused entry is read once (A, B; merge seat for `:655-690`). S-1's advice is still wrong for other refusals: S-2.
  - Arc #7 S-2, S-3 (#469), by #471: a run budget bounds the memo; `did.json` echoes are bounded (A, B; merge seat for
    `:320-363`). The budget opened S-1; S-3 and S-4 are what it left.
- **Still open:**
  - Arc #6 S-2 (#439, medium, design-wanted): macOS ACLs. Open for 3 reviews.
  - #435 (staff-group parent, design-wanted): open for 3 reviews.
  - Arc #7 S-7 (on #379): not re-checked.
  - Arc #5 S-3, the `keys.rs` / `credential.rs` half: #422 (owner-action). Open for 4 reviews. Not re-checked.
  - 2026-12-07 S-3 and S-13: #271 (owner-action). Open for 8 reviews. Not re-checked.
  - Arc #7 S-6 and S-8, arc #6 S-10, and older report-only items: not re-checked.
- **New:**
  - S-1: new code (#471's budget), new effect of the cause #481 filed during #471's review.
  - S-2: new code (#471's advice text).
  - S-3: old code (`fetch`'s error pass-through), newly found; the gap #471's bounding left.
  - S-4: new code (#471's `weight`), and old memory costs newly measured within it.
- **Regressed:** none. S-1 is a new defect in new code, not a regression of a fix or a "checked and sound" item.

`last: 0/0/0/3/5 → now: 0/0/1/2/1`

Last report's "not reviewed" items covered this time: `jose.rs` where the resolver reaches it (#474). Anything needing
a second uid is still read, not run.
