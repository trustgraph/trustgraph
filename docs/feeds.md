# Feeds

A **feed** is one agent's signed Trust Atoms, published as two static files
that any web host can serve: GitHub Pages, Netlify, an S3 bucket, or a
folder on a file share. There is no server to run and no API. Integrity
comes from signatures, not from the host or the transport, so a feed can be
mirrored or cached anywhere.

`trust publish` writes a feed, `trust follow` and `trust pull` read them. The
format and its verification live in
[`trustgraph_core::feed`](../crates/trustgraph-core/src/feed.rs) (pure, no
I/O) and are exposed to JavaScript as `buildFeed`, `verifyFeed` and
`verifyFeedWith`.

A feed's owner can be any DID `trust` resolves: a `did:key` (the default),
or a [`did:web` or `did:webvh`](identity.md#publishing-a-feed-as-a-didweb-or-didwebvh),
so an organisation can sign its feed with its own domain, and a `did:webvh`
owner can rotate keys without losing its followers or its older atoms.

The format is part of the [v1 protocol](protocol.md#7-feeds). Indexes
written before v1 (`"type": "TrustFeedIndex"`, with `owner`, `updated` and
a `Qm…` digest) are rejected with a message saying the owner needs to run
`trust publish` again.

## Layout

A feed is a directory with two files:

```text
feed/
├── index.json      # a signed TrustFeedCredential: owner, published, count and CID of atoms.ndjson
└── atoms.ndjson    # signed Trust Atom credentials, one per line
```

A site can publish its feed at a well-known location, so it can be found
from the domain alone:

```text
https://example.com/.well-known/trust/index.json
https://example.com/.well-known/trust/atoms.ndjson
```

`atoms.ndjson` always sits next to `index.json`: a reader replaces the last
path segment of the index URL with `atoms.ndjson`.

## `atoms.ndjson`

One signed Trust Atom credential per line (W3C VC 2.0 with an
`eddsa-jcs-2022` Data Integrity proof), exactly as `trust atom --sign`
produces and `trust add` stores. Every atom's issuer (its `source`) must be
the feed's owner: a feed only carries its owner's own statements. To pass on
what others say, sign rollups (`trust lens --rollup | trust sign`).

Blank lines are ignored. Duplicate atoms are dropped when publishing.
A line may be at most 64 KiB, and a feed at most 1,000,000 atoms; `trust`
reads at most 64 MiB of `atoms.ndjson` and 1 MiB of `index.json` from any
feed, web or local, and refuses a larger file with an error naming it.

## `index.json`

The index is a **feed credential**: a W3C VC 2.0 credential of type
`TrustFeedCredential`, in the same strict v1 profile as Trust Atom
credentials ([protocol §7](protocol.md#7-feeds)) and signed by the same
code. This one is the golden vector
[`test-vectors/v1/feed/index.json`](../test-vectors/v1/feed/index.json):

```json
{
  "@context": [
    "https://www.w3.org/ns/credentials/v2",
    "https://trustgraph.net/ns/v1"
  ],
  "type": [
    "VerifiableCredential",
    "TrustFeedCredential"
  ],
  "issuer": "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2",
  "validFrom": "2026-10-09T09:00:00Z",
  "credentialSubject": {
    "id": "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2",
    "atomCount": 3,
    "atomsDigest": "bafkreiapssb2dyzrnvcj6bkrydxsswxtezff4fqksksrhftd77uscir5ha"
  },
  "proof": {
    "type": "DataIntegrityProof",
    "cryptosuite": "eddsa-jcs-2022",
    "created": "2026-10-09T09:00:00Z",
    "verificationMethod": "did:key:z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2#z6MkrJVnaZkeFzdQyMZu1cgjg7k1pZZ6pvBQ7XJPt4swbTQ2",
    "proofPurpose": "assertionMethod",
    "@context": [
      "https://www.w3.org/ns/credentials/v2",
      "https://trustgraph.net/ns/v1"
    ],
    "proofValue": "zc2kGHF53KwMeQait1A6mwSFfqJXMpUALnmrFNZz4QC86ysyyYWNiJYDUJMeHdtT99o3FRFDiDqW2m1L6cKsgbsz"
  }
}
```

| Member | Meaning |
|---|---|
| `@context` | Exactly `["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"]`, as for atoms. The v1 context defines `TrustFeedCredential`, `atomCount` and `atomsDigest`, so JSON-LD tools find no undefined terms |
| `type` | Exactly `["VerifiableCredential", "TrustFeedCredential"]` |
| `issuer` | The owner: the DID (`did:key`, `did:web` or `did:webvh`) that signs the index and issued every atom |
| `validFrom` | When the feed was published (RFC 3339, whole seconds). Passed in by the publisher; the core never reads a clock |
| `credentialSubject.id` | The owner again: a feed is its owner's statement about itself |
| `credentialSubject.atomCount` | Number of non-blank lines in `atoms.ndjson` |
| `credentialSubject.atomsDigest` | The CIDv1 (`bafkrei…`) of the exact bytes of `atoms.ndjson`, like every Trust Graph ID. A legacy `Qm…` digest is accepted when reading |
| `proof` | An `eddsa-jcs-2022` Data Integrity proof by the owner, made with the same code that signs atoms. Its `verificationMethod` is one of the owner's keys: `did:key:z6Mk…#z6Mk…`, or an `assertionMethod` of the owner's DID document such as `did:webvh:Qm…:example.com#key-2` |

Nothing else is allowed. Because the index is an ordinary Verifiable
Credential, off-the-shelf VC libraries verify it too (CI checks this with
Digital Bazaar's, in [`tests/js/interop.mjs`](../tests/js/interop.mjs)).

The index is small and changes whenever the atoms do, so it is the only file
a reader needs to poll.

## Verifying a feed

A feed is accepted only if **all** of these hold. One failure rejects the
whole feed, and nothing from it is stored.

1. The index is a v1 feed credential (exact `@context` and `type`, a DID
   `issuer`, a `validFrom`, and nothing else).
2. Its proof verifies, and was made by the `issuer`: with one of the
   `assertionMethod` keys of the owner's DID document. A `did:key` is its
   own document; a `did:web` or `did:webvh` owner is resolved first (see
   below).
3. The CID of the bytes of `atoms.ndjson` equals `atomsDigest`.
4. Every line of `atoms.ndjson` is a signed v1 Trust Atom credential whose
   proof verifies and whose issuer is the owner.
5. The number of atoms equals `atomCount`.

No line may be over 64 KiB, and `atomCount` may be at most 1,000,000.
Both, and the count of non-blank lines against `atomCount` (5), are
checked before any line is parsed or its signature checked.

The digest check (3) catches any change to the atoms file after the index
was signed. The per-atom check (4) means even a re-signed index can't vouch
for a forged or foreign atom.

For a `did:webvh` owner, every signature (the index's and each atom's) is
checked against the version of the owner's DID document in force when it
was made (its proof's `created`, or its `validFrom` if later), exactly as
for single atoms. So atoms signed before a key rotation stay valid in later
feeds, and a key retired by a rotation can no longer sign a newer index,
even one that claims an old `created`.

In the core, `feed::verify` (JS `verifyFeed`) handles `did:key` owners with
no I/O. For other owners, the caller reads `feed::owner(index)`, resolves
it, and passes the result to `feed::verify_with` (JS
`verifyFeedWith(index, atoms, resolved)`, where `resolved` is the owner's
DID document or `{didLog, didWitness?}`, as for `verifyWith`).

## Following feeds with `trust`

```sh
trust follow https://alice.github.io/trust/   # → …/trust/index.json
trust follow alice.example                     # → https://alice.example/.well-known/trust/index.json
trust follow ./alice-feed                      # a local directory (or file://), handy for testing
trust following [--format table]               # the feeds you follow, and what was last pulled
trust pull                                     # fetch every feed you follow
trust pull https://alice.github.io/trust/      # fetch one (followed or not)
trust unfollow alice.example
```

How a location is resolved:

| You type | Index fetched |
|---|---|
| `example.com` (bare domain) | `https://example.com/.well-known/trust/index.json` |
| `https://example.com` or `https://example.com/` | `https://example.com/.well-known/trust/index.json` |
| `https://host/some/dir` or `https://host/some/dir/` | `https://host/some/dir/index.json` |
| `https://host/some/feed.json` | as given |
| A local directory or `file://` URL | `DIR/index.json`, or `DIR/.well-known/trust/index.json` if only that exists |

A local feed's `index.json` or `atoms.ndjson` that is not a regular file
(a FIFO, a device, a directory) is refused, with an error naming it:
`trust pull` never waits on a FIFO there. Its owner is not checked, since a
local feed may be another user's.

Feeds are always given by location. Contacts (`@bob`) name people, not
feeds, so `trust follow @bob` is an error; `trust following --format table`
does show each feed's owner by contact name when you have one for their DID.

Plain `http://` URLs are accepted too, since signatures, not TLS, protect the
content; bare domains always use HTTPS. Every fetch over plain http prints a
`warning:` on stderr, since anyone on the network can see which feeds you
read, or block them; that includes an `https://` feed that redirects to
`http://` (the warning names where it landed). A URL with a user name or password
(`https://user:pw@host/`) is refused: feeds are public, so `trust` sends no
credentials. Its errors show such a URL as `https://***@host/`, even when
the password holds a raw `/`, `?` or `#` (unless what comes before it reads
as a port, as in `user:12/34@host`)
or a raw `@` and then a raw `/`
(`user:p@ss/word@host`), or the input is no URL at all
(`https:/user:pw@host/`), and it is never stored. An empty port is the
default one, so `https://example.com:/@alice` is the feed
`https://example.com/@alice/index.json`, but only when exactly `/` comes
between the empty port and the last `@`: `https://first.last:/pw@host/`,
`https://first.last:/pw/@host/` and `https://first.last:#pw/@host/` are
refused as a user name and password. On Windows, `file://C:/x/@y` is the path
`C:/x/@y`, and `file://C:\x\@y` the path `C:\x\@y` (a drive, when the last
`@` comes right after a `/` or `\`); elsewhere there are no drives, so they
and `file://u:/pw/@host/x` are refused the same way. A feed an older `trust`
stored with a password (one caught as above) is never pulled, and shows the
same way in `trust following`, `trust pull` and `trust unfollow`, `"feed"`
fields on stdout included: everything up to its last `@` is hidden, so an
`@` in its path hides its host too
(`https://***@alice/index.json`), since that much could be the password.
`trust unfollow` finds it by its URL without the password, or, typed with
`***`, as `trust following` shows it, unless two followed feeds differ only in
theirs. It takes a local path as typed, `:`, `@` and `://` included: only
input that starts with a scheme (`https://`) is a URL. Proxies are taken from the usual
`HTTPS_PROXY` / `NO_PROXY` environment variables.

**Timeouts.** A feed fetch fails (`… URL: timed out (…)`, exit code 1) when the host takes more than 15 s to connect, or
stalls: sends nothing, and takes nothing, for 30 s at a time. A slow host
that keeps sending is not a stall: each file has up to 5 minutes in all.
Set `TRUST_HTTP_TIMEOUT` to a whole number of seconds to change the 30 s
(it applies to DID fetches too, which have 20 s in all). `trust pull`
reports a feed that timed out and goes on to the next one.

`trust` keeps what it learns about each feed in `following.json` in its home
directory (`trust info` shows where):

- **Caching.** The index's `ETag` is sent back as `If-None-Match`, so an
  unchanged feed costs one small `304 Not Modified` request. If a host sends
  no `ETag`, an index with the same `atomsDigest` as last time is still
  recognised, and `atoms.ndjson` is not downloaded again. Digests are
  compared as IDs, so a `Qm…` digest remembered by an older `trust` matches
  the same digest written `bafkrei…`. Only a verified index updates what is
  remembered: an index with last time's digest is not verified, so its
  `ETag` is not kept, and the last verified one is sent again. An `ETag`
  that is not an entity tag (`"…"` or `W/"…"`), such as `*`, is never
  stored or sent.
- **Owner pinning.** The owner's DID is recorded on the first pull. A later
  index signed by anyone else is rejected (unfollow and follow again to
  accept a new owner). A different owner is rejected before it is resolved.
  A `did:webvh` key rotation does not change the DID, so it keeps the pin.
- **Resolving owners.** A `did:web` or `did:webvh` owner is resolved over
  HTTPS with the same resolver and on-disk cache as `trust verify` (see
  [identity](identity.md#verifying-atoms-from-didweb-and-didwebvh-issuers)).
  If a feed does not verify against a cached copy (for example, the owner
  has just rotated keys), the DID is fetched again, once per run, and the
  feed checked again.
- **`--offline`.** No feed is fetched over the network; local feeds still
  work, with their owners resolved from the cache only.
- **No rollbacks.** An index whose `validFrom` is older than the last one
  pulled is rejected, so an old copy of a feed can't be replayed.
- **No future dates.** An index whose `validFrom` is more than 5 minutes
  ahead of your clock is rejected by `trust follow` and `trust pull`, before
  anything is stored. Otherwise one forward-dated index would become the
  date every later index must beat, and lock out the owner's honest updates.
  A future date already stored in `following.json` (by a `trust` from
  before this check) is ignored on the next pull, with a note on stderr.

State is only updated after a feed verifies completely. Atoms already pulled
stay in the store after `trust unfollow` (the store is append-only).

## Publishing with `trust`

```sh
trust publish --out feed                       # feed/index.json, feed/atoms.ndjson
trust publish --out site --well-known          # site/.well-known/trust/…, plus site/.nojekyll
trust publish --as work                        # publish another key's atoms (same as --key)
```

`trust publish` writes every signed atom in your store whose source is your
DID: the key's `did:web` or `did:webvh` if it has one (`trust did show`),
otherwise its `did:key`. The index is signed with the key's current
`assertionMethod` entry. For a `did:webvh`, publish the DID's log
(`did.jsonl`) next to the feed, for example both on the same GitHub Pages
site, and republish the log after `trust did webvh rotate`. Unsigned atoms
are skipped (with a note on stderr). The store is a plain file, so each
stored credential is verified again first, against the key's own DID
document (no network): if one fails or no longer matches its stored atom,
`trust publish` names it in an `error:`, writes no feed and exits 1. With
`--well-known` it also creates an empty `.nojekyll` at the site root, because
GitHub Pages (Jekyll) does not serve directories that start with a dot.

## Not yet

- Incremental feeds (paging or appending for very large feeds), and
  revocation of published atoms.
- Other transports, such as IPFS. Atom and credential IDs, and
  `atomsDigest`, are already CIDv1s, though IPFS chunks files larger than
  one block, so a large `atoms.ndjson` would get a different CID there.
