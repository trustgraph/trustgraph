# Identity: which DID to sign with

## TL;DR

Every Trust Atom is signed by a DID. Trust Graph supports three methods:

- **`did:key`** is the default. It needs no setup and no network, but you
  can never change its key.
- **`did:webvh`** is for when you want to **rotate keys**, or to sign as an
  **organization on its own domain**. It adds one file to publish.
- **`did:web`** is for organizations that already publish a `did.json`.

```sh
trust key new                                   # did:key, as before
trust did webvh create --domain example.com     # now the same key signs as did:webvh:…:example.com
# publish ./did.jsonl at https://example.com/.well-known/did.jsonl
trust did webvh rotate                          # new key; republish did.jsonl
```

## Which method when

| | `did:key` | `did:webvh` | `did:web` |
|---|---|---|---|
| Setup | None | Host one file (`did.jsonl`) | Host one file (`did.json`) |
| Verifying needs | Nothing | The log (fetched once, then cached; or carried with you) | The document (fetched over HTTPS) |
| Key rotation | No | **Yes**, with pre-rotation | Yes, by editing the file, with no history |
| Old signatures after rotation | n/a | **Stay valid** (checked against the key in force then) | Break |
| Tied to a domain | No | Yes (can be portable) | Yes |
| If the web server is hacked | n/a | Attacker can't forge history without your key | **Attacker controls your identity** |
| Status | W3C CCG draft | DIF Ratified v1.0, DIF/ToIP Recommended | W3C CCG draft |

Recommendations:

- **People** start with `did:key`. Move to `did:webvh` when you have a domain
  (a GitHub Pages site will do) and want to be able to rotate keys.
- **Organizations** use `did:webvh` on their own domain. It also resolves
  as a `did:web` for older tools (see [parallel did:web](#a-parallel-didweb)).
- **`did:web`** only if you already have one, or a tool you rely on only
  speaks `did:web`.
- Other methods (`did:plc`, `did:jwk`, `did:peer`) are fine as *targets*
  of atoms, but `trust` doesn't resolve or sign with them.

## did:webvh

A `did:webvh` DID looks like `did:webvh:QmSCID…:example.com:dids:alice`. Its
history is a log, `did.jsonl`, with one line per version of its DID
document. The log is self-certifying:

- the **SCID** in the DID is the hash of the first version, so nobody can
  swap in a different history;
- every version is **hash-chained** to the one before it and **signed** by a
  key the previous version authorized, so only the key holder can change
  keys;
- with **pre-rotation**, each version also commits to the hash of the *next*
  key, so even a stolen current key can't take the DID over.

`trust` verifies all of this itself, in `trustgraph-core`, against the DIF
did:webvh v1.0 test suite. It was written for this project because the Rust
reference crate pulls in an async runtime, which the pure core can't depend
on.

### Create

```sh
trust did webvh create --domain example.com [--path dids/alice] [--prerotate] [--key NAME]
```

- The key (`default`, or `--key NAME`) becomes the DID's update key *and*
  its signing key (`#key-1`). From now on, `trust atom --sign`, `trust sign`
  and `trust lens` use the did:webvh DID for that key.
- `--prerotate` generates the next key now and commits to its hash. That key
  is kept in the trust home (`dids/NAME.next.key.json`). Back up the whole
  trust home.
- `--portable` lets the DID move to another domain later, keeping its SCID.
- The log is written to `./did.jsonl` (`-o FILE`, or `-o -` for stdout) and
  kept in the trust home (`dids/NAME.json`).
- `--force` replaces the key's identity. Before the log is written, the old
  identity and its kept keys are copied to `dids/NAME.replaced-N.*`, and the
  old files go once the new identity is saved: its next key may be the only
  copy of the key its published log commits to. Each kept
  key is loaded before anything is written: one that will not load (another
  user owns it, or it is not a key file) stops the `create` with nothing
  written. `--prerotate` stops, and writes nothing, while
  `dids/NAME.next.created.key.json` (left by a `create` that stopped) is
  there; the error says whether the key's identity commits to it. Rename it
  to `NAME.next.key.json` if the current log commits to it, else move it
  aside: if the stopped `create` published its log, it is the only copy of
  the key that log commits to. A `create` whose `-o` file write fails
  removes the one it saved when reading the file back shows it does not hold
  its log, as no log commits to it; it keeps it when the write failed after
  the file was replaced, when the file cannot be read back (it says so), or
  with `-o -`, where stdout may hold the log.
- Without `--force`, `create` also refuses a `dids/NAME.next.key.json` left
  where the key has no identity: it is key material. Move it aside, or use
  `--force`: before the log is written, it is copied as it is to
  `dids/NAME.replaced-N.next.key.json` (stderr names the file once the log
  is written), and the stray file is removed, or replaced by the new next
  key, only after the new identity is saved. A stray file `trust` cannot copy (not a regular
  file, over 1 MiB, a symbolic link, or one the key file checks below refuse) stops the
  `create` before it writes anything. A `NAME.replaced-N`
  number is taken while any `dids/NAME.replaced-N.*` file is there, `NAME`
  in any case (on macOS and Windows, `Alice.replaced-1.json` and
  `alice.replaced-1.json` are one file). A copy is only ever written as a
  new file: one already at its name stops the `create` with an error
  naming it, and is left as it was. A `create` that stops before it saves
  the new identity (a copy, or the `-o` write, fails) removes the copies it
  made, and a copy that fails stops it before the log is written.

`trust did show` prints the DID and where to publish the log:

| DID | Publish `did.jsonl` at |
|---|---|
| `did:webvh:<SCID>:example.com` | `https://example.com/.well-known/did.jsonl` |
| `did:webvh:<SCID>:example.com:dids:alice` | `https://example.com/dids/alice/did.jsonl` |
| `did:webvh:<SCID>:example.com%3A8443` | `https://example.com:8443/.well-known/did.jsonl` |

### Rotate

```sh
trust did webvh rotate [--key NAME]
```

This appends a version that replaces the key: a new key (or, with
pre-rotation, the committed one) becomes the update and signing key
(`#key-2`, `#key-3`, …). The old key is retired to
`dids/NAME.retired-N.key.json`. Republish `did.jsonl`; until you do,
verifiers won't accept atoms signed with the new key.

If a rotation stops partway (an error, or the process is killed), every key
stays on disk, and running `trust did webvh rotate` again finishes it: it
signs with the retired key if `keys/NAME.json` already holds the new one,
and picks up the pending next key (`dids/NAME.next.pending.key.json`) if the
log already commits to it. When it stopped after the log was saved, the
log already holds version N+1, so the retry also rotates once more, to
version N+2: republish `did.jsonl` after it. A rotation never replaces a
`dids/NAME.retired-N.key.json` that holds a different key; it stops
instead.

Two runs that change one key's identity never interleave. `trust did webvh
rotate`, `trust did webvh create`, `trust did web create`, and `trust key
new` / `trust key import` with `--force`, each hold `dids/NAME.json.lock`
while they run, as the store's writers hold theirs ([the store
lock](cli.md#the-store-lock): the same wait, `TRUST_LOCK_TIMEOUT` and `the
store is locked: …` error). A second `rotate` started at once waits, then
rotates from the log the first saved.

`trust key new NAME --force` and `trust key import NAME --force` refuse to
replace a key that a did:webvh log of `NAME` lists in `updateKeys`: it may
be the only key that can update or deactivate the DID. They read the log of
`dids/NAME.json` and of each identity a `create --force` moved aside,
`dids/NAME.replaced-N.json` (a replaced DID may still be published). Rotate
the key of the current identity with `trust did webvh rotate` instead. To
replace it anyway, move the identity file the error names aside first. A log
that does not verify refuses too, and so does a key file that is there but
does not load (unreadable, say): move it aside to replace it.

**Old signatures stay valid.** A credential is checked against the version
of the DID in force at its proof's `created` time (*historical
resolution*), so atoms you signed before the rotation still verify. The
catch is that someone who stole a rotated-out key could backdate a
signature. Pre-rotation and prompt rotation keep that window small. A
signature dated after a deactivation is rejected by a log that holds the
deactivation. A log cached before it is used online until the cache
expires (at most a day) and offline whatever its age, so until then such a
signature can still verify.

### What verifying checks

For each entry: the SCID (first entry), the entry hash chain, version
numbers, strictly increasing UTC times (not more than 5 minutes in the
future), an `eddsa-jcs-2022` proof by an authorized update key, the
pre-rotation commitments, that the document's `id` keeps the SCID (and only
moves if portable, with the old DID in `alsoKnownAs`), deactivation, and
witness approvals (`did-witness.json`) when witnesses are configured. Any
failure rejects the whole log.

An entry may carry at most 16 proofs (`webvh::MAX_ENTRY_PROOFS`); one
proof by an authorized update key is all the spec asks for, and `trust`
writes one. A log with an entry that carries more is rejected before any
proof is checked, and the error names the limit: each proof is checked over
the whole entry, so the cap bounds what one large entry costs to verify.
Approvals in `did-witness.json` have no such cap, because each is checked
over the `versionId` alone.

A `witness` parameter may list at most 256 witnesses
(`webvh::MAX_WITNESSES`); a log that lists more is rejected, and the error
names the limit. Approvals from keys that are not witnesses are ignored
without checking their signatures, so the witness check costs time linear in
the size of `did.jsonl` and `did-witness.json`.

The other parameter lists are capped too, so core bounds a hostile log
whatever its caller: `updateKeys` at 4,096 keys (`webvh::MAX_UPDATE_KEYS`),
`nextKeyHashes` at 131,072 hashes (`webvh::MAX_NEXT_KEY_HASHES`) and
`watchers` at 131,072 URLs (`webvh::MAX_WATCHERS`). The spec bounds none of
them. A log with a longer list is rejected, and the error names the limit.
The `trust` CLI's 8 MiB limit per fetched log is the outer bound. Versions
share the `updateKeys`, `nextKeyHashes`, `watchers` and `witness` they
inherit rather than copying them, and signers and pre-rotation commitments
are looked up in sets, so a long list set once does not add to the cost of
every later entry.

Two vectors in the DIF test suite and in didwebvh-ts disagree with the spec
text, and `trust` (like didwebvh-rs) rejects them:

- an entry that lowers its own witness threshold;
- entry hashes chained to `{SCID}` instead of the previous `versionId`.

## did:web

```sh
trust did web create --domain example.com [--path org] [--key NAME]
# publish ./did.json at https://example.com/org/did.json
```

The document has one `Multikey` (`#key-1`) for authentication and
signing. To change the key, run `trust key new NAME --force`, then
`trust did web create … --force`, and republish. Credentials signed with
the old key then stop verifying, which is why `did:webvh` is preferred.
This is for `did:web` only: a `did:webvh` key changes with `trust did
webvh rotate`, and `--force` refuses to replace its update key
([Rotate](#rotate)).

## Verifying atoms from did:web and did:webvh issuers

`trust verify`, `trust add`, and `trust follow` / `trust pull` (for a
feed's owner, see [feeds](feeds.md)) resolve the DID when it isn't a
`did:key`:

- They fetch over HTTPS only, with a 20 s timeout and an 8 MiB limit on the
  body after any gzip `Content-Encoding` is decoded.
- They cache what they fetch in `<trust home>/cache/did/`. A `did:web` is
  kept for an hour; a `did:webvh` for its `ttl` (default an hour), but
  never longer than a day. The cache is re-verified every time it is read.
  An entry dated in the future (cached while the clock ran ahead) is stale.
  A cached `did:webvh` log dated ahead of the local clock (the clock was
  set back) is fetched again (offline, it is not used, and the error says
  the log is dated ahead of the clock), but the new log must still extend
  it, or the cached log is kept and used (see below).
  On Unix, an entry another user owns or a symbolic link, one others can write
  or with another hard link, or any entry in a `cache/did/` that another user
  owns or others can write, is skipped with a warning and the DID is fetched
  again: in a shared `--home`, they could have planted a `did:web` document
  with their own key. So is every entry when another user owns, or others can
  write, `cache/` or the trust home above it, or `cache/` is a symbolic link: they could swap
  in an older copy of `cache/did/`, and so an older `did:webvh` log. Such a
  cache gets one warning per DID per run, and nothing is written to it. A
  skipped entry also gets one warning per DID per run, however often it is
  read. But a `did:webvh` entry that is a regular file and is refused (its
  owner, its mode, another hard link) is not skipped: it may hold the log a
  new one must extend (see below), so the lookup fails with an error naming
  the file: nothing is fetched, and the entry is not replaced. So does an
  entry whose kind can't be read. The error's advice depends on why. When
  you own the entry and no one else can write it, its content is still yours
  (the refusal is another hard link, say): check the file, and restore it
  as one file you own (move it aside and copy it back): that keeps the log,
  and the rollback protection it gives. `trust did forget DID` also clears
  the error, but it drops that protection: the next lookup trusts whatever
  log the host serves. Restoring the entry is the only way to keep it: a log
  given with `trust did resolve DID --log FILE` first does not, as the
  domain's log replaces it (see below). When another user owns the entry,
  or others can write it, its content may be theirs (a fork log, signed
  with a key the DID rotated out), and putting it back would keep their log
  as the one every later log must extend. Then the error says not to put it
  back (nor to `chmod go-w` it, which would keep it too): remove it with
  `trust did forget DID`, and resolve the DID again, knowing the rollback
  protection is gone. The lookup is not tried again in
  that run. A `did:webvh` entry written by a development build from before
  the cache recorded the log its domain served is ignored, and the DID
  fetched again.
- If a signature does not verify against a cached copy (the signer may have
  just rotated keys), the DID is fetched again, once per DID per run, and
  the signature checked again. A copy fetched in the same run is not
  fetched again.
- A cached `did:webvh` log is only replaced by a log that extends it: one
  that keeps every cached version, with the same `versionId`s (but a log
  given with `--log` gives way to the domain's, see below). A shorter
  or rewritten log, from the host or from `trust did resolve --log`, could
  bring back a key that was rotated out, so the cached log is kept and
  used, and a warning on stderr says what was refused. When the refused
  log is an older copy of the cached one (the host still serves a log from
  before a rotation), the warning says so.
- If the log cached first was itself a fork (so the honest log is refused
  with that warning), `trust did forget DID` drops the cache entry
  (`<trust home>/cache/did/<CID of the DID>.json`); the next lookup fetches
  the log again, or `trust did resolve DID --log did.jsonl` loads the one
  you trust.
- Each DID is looked up at most once per run, and the outcome is
  remembered until the command exits (unless the limit below drops it),
  even when it can't be cached (an unwritable cache, or a `did:webvh`
  with `ttl: 0`). So many credentials from one issuer cost one fetch, and
  an unreachable issuer one timeout.
  The DID documents one run keeps may total at most 16 MiB as JSON
  (two documents at the 8 MiB limit); for a `did:webvh` that counts every
  version of its log, with its parameters (such as `watchers`) and
  witnesses. A parsed document takes many times its size in memory, so a
  host can't make one run hold an unbounded number of large documents: a
  lookup that would pass the limit drops the documents kept longest (and
  their indexes, below) until it fits, and a dropped DID is looked up
  again when next used (offline, read from the cache again). A document
  that alone passes the limit is kept alone. The limit never fails a
  lookup, so a large document can't make a run skip an honest issuer, or
  ignore its `replaces`; under that pressure a run reads the cache (or,
  when it can't be cached, the network) more often, and is
  slower. An
  error that repeats part of a served `did.json` (its `id`, or a duplicate
  key) repeats at most 100 characters of it.
  From the second signature checked against one of an issuer's documents
  on (each `did:webvh` version is a document of its own), that document is
  indexed once, so each signature costs one key lookup however many keys
  the document lists.
- When the DID that fails to resolve is your own (a key in this trust
  home signs for it), the error says so: it is most likely not published
  yet. `trust lens --signed-only` and `trust query --signed-only` skip
  your own ratings until it is.
- `--offline` (or `TRUST_OFFLINE=true`) never touches the network and uses the
  cache, however old. `trust follow` and `trust pull` then only read local
  feeds.
- To verify offline without ever fetching, load a log you were given:
  `trust did resolve DID --log did.jsonl [--witness did-witness.json]`
  verifies it and caches it. Such a log proves the DID's history, not that
  its domain serves it: anyone can write a valid log for a DID that names
  any domain. So online, the first lookup still fetches the log from the
  domain, and fails if the domain serves no valid log for that DID. The
  domain's log replaces the given one even when it does not extend it, with
  a warning naming the dropped log: a log the domain never served never
  outranks the domain's. But an older copy of the given log (one it
  extends) never replaces it, as for a log the domain served. The cache
  remembers the longest log the domain served (also when the domain's log
  is kept out as an older copy of a given one), and no log replaces the
  cached one unless it keeps that log's versions, so a longer log given
  with `--log` never lets the domain's fork from an earlier version back
  in. A given log is never marked as fetched, and giving the cached log
  again with `--log` changes nothing.

`trust did resolve DID` prints a DID resolution result
(`{didDocument, didDocumentMetadata}`). For `did:webvh` it adds the implicit
`#files` and `#whois` services, and `--version-id`, `--version-number` or
`--version-time` pick an older version.

### In JavaScript

The core never does I/O, so JavaScript hosts fetch the document and pass it
in:

```ts
const url = tg.didDocumentUrl(credential.issuer); // …/did.json or …/did.jsonl
const text = await (await fetch(url)).text();
const result = credential.issuer.startsWith("did:webvh:")
  ? tg.verifyWith(credential, { didLog: text })   // checked as of proof.created
  : tg.verifyWith(credential, JSON.parse(text));  // a did:web document
tg.resolveDidWebvh(did, text, { versionNumber: 1 }); // {didDocument, didDocumentMetadata}
tg.resolveDidKey(did);                                // no fetch needed
```

## Publishing a feed as a did:web or did:webvh

`trust publish --as NAME` publishes as the DID that key `NAME` signs as:
once `trust did webvh create --key NAME` has run, the feed's owner (its
index's `issuer`) is the `did:webvh`, and its index is signed with the
current `#key-N`. Followers pin that DID, so a key rotation keeps them:
after `trust did webvh rotate`, republish `did.jsonl` and the feed (atoms
signed with the old key stay valid). A `did:web` works the same way, but
rotating its key invalidates what the old key signed. Publish the DID and
the feed on the same site:

```sh
trust did webvh create --domain alice.github.io -o site/.well-known/did.jsonl
trust publish --out site --well-known    # site/.well-known/trust/{index.json,atoms.ndjson}
# followers: trust follow alice.github.io
```

In JavaScript, verify such a feed with `verifyFeedWith(index, atoms,
resolved)`, resolving the index's `issuer` as above.

## Hosting on GitHub Pages

GitHub Pages serves static files over HTTPS with `Access-Control-Allow-Origin: *`,
so browsers can fetch them too. Both DID methods work:

1. Pick the DID's domain:
   - **User or org site** (`https://alice.github.io`):
     `--domain alice.github.io` publishes at `/.well-known/did.jsonl`.
   - **Project site** (`https://alice.github.io/trust`):
     `--domain alice.github.io --path trust` publishes at `/trust/did.jsonl`.
   - **Custom domain** (recommended, so you can move hosts later): set it up
     in the repository's Pages settings, then `--domain example.com`.
2. Create the DID and copy the file into the site:

   ```sh
   trust did webvh create --domain alice.github.io -o site/.well-known/did.jsonl
   ```

3. **Add an empty `.nojekyll` file** at the root of the site. Without it,
   Jekyll skips folders whose names start with a dot, and
   `/.well-known/` returns 404. (Paths without a dot, such as
   `--path trust`, don't need it.)
4. Commit and push, then check it: `trust did resolve did:webvh:…`.
5. After `trust did webvh rotate -o site/.well-known/did.jsonl`, commit and
   push again.

GitHub serves `.jsonl` with a generic content type. That is fine: `trust`
doesn't check it.

### A parallel did:web

did:webvh's spec describes publishing a `did.json` next to the log, so that
tools that only know `did:web` can resolve the same identity (without the
history). `trust` doesn't generate it yet. You can make one from
`trust did resolve` by replacing `did:webvh:<SCID>:` with `did:web:` and
adding the did:webvh DID to `alsoKnownAs`.

## Files in the trust home

| Path | What |
|---|---|
| `keys/NAME.json` | The key `NAME` (current signing and update key) |
| `dids/NAME.json` | `NAME`'s did:webvh log or did:web document |
| `dids/NAME.next.key.json` | The committed next key (pre-rotation) |
| `dids/NAME.next.pending.key.json` | The new next key, kept only if a rotation stopped partway: the next `trust did webvh rotate` finishes it (`NAME.next.created.key.json`: the same for `create --prerotate`) |
| `dids/NAME.retired-N.key.json` | Keys retired by rotation |
| `dids/NAME.json.lock` | Held while a run changes `NAME`'s identity or its keys ([Rotate](#rotate)); one left by a crashed run is safe to delete |
| `dids/NAME.replaced-N.*` | An identity that `create --force` replaced, with its kept keys; or (`NAME.replaced-N.next.key.json` alone) a next key it found where the key had no identity |
| `cache/did/*.json` | Fetched DID documents and logs |

Key files are written `0600` on Unix, also when `--force` replaces a looser
key file, and `keys/` and `dids/` are made `0700`: a `trust` that writes a
key into an existing directory others can read or enter takes their access
away. An existing `keys/` or `dids/` that another user owns is refused on
Unix, when a key or identity is read as well as when one is written, with
an error naming it, and left as it is: in a shared `--home`, that user
could have made it to read the keys written there. So is a key
file in `keys/` or `dids/` that another user owns: they may have chosen
its secret key. So is an identity record (`dids/NAME.json`) that another
user owns: they may have chosen the DID it names. On Unix, no symbolic
link is followed there either: a `keys/` or `dids/` that is a link, or a
key file or identity record that is one, is refused, as another user's
link could pick which of your keys is used. Nor is a key file or
identity record with another hard link (another user's link to a file of
yours passes the owner check; a `.NAME.*.tmp` file beside it, left by a
write `trust` did not finish, is likely the other link: remove that), or a
file or directory there that others
can write (group- or world-writable: `chmod go-w` it). Commands that use
it stop with an error naming it, and `trust key list` skips a key file with
a warning; have it removed. A command that writes a key or identity there
(`trust key new`, `trust did webvh rotate`, …) makes a `keys/` or `dids/`
of yours that others can write private instead, and warns on stderr,
naming it and its old mode: until then someone else could have renamed or
replaced the files in it, so check the keys in it. A key file or identity record that is not a
regular file (a FIFO, a device, a directory) is refused, with an error
naming it; `trust key list`, which reads only key files, refuses such a key
file too. `trust` never waits on a FIFO there.

**macOS ACLs (interim, until #439 lands).** These checks read only a file's
owner and its mode bits, not an access control list (ACL). On macOS an ACL
is kept apart from the mode: an entry on the home, on `keys/` or `dids/`, or
on a file in them (often inherited from a directory above the home) can let
other users read or change it while the mode says `0600` or `0700`, and
every check passes. `trust` does not clear or refuse such an entry yet. To
see ACLs, run `ls -lde <home>` and `ls -le <home> <home>/keys <home>/dids`:
an entry is a numbered line under the file. To clear them, run
`chmod -N <path>`, or `chmod -R -N <home>` for the whole home.

A key file
is written whole: `trust` writes a temporary file (`.NAME.json.*.tmp`)
beside it, syncs it, and renames it over the old one,
so a crash or a full disk during `--force` leaves the old key as it was.
On Unix `trust` then syncs the directory, so the new key survives a power
loss once the command succeeds. A file system that cannot sync a directory
(some FUSE, SMB and VirtualBox shared-folder mounts) gets a warning instead
of an error: the file was written. `contacts.json`, `following.json` and
`dids/NAME.json` are written the same way. A crash between creating the
temporary file and the rename can leave a `.FILE.*.tmp` beside the file:
no `trust` command reads it, and it is safe to delete. Only a key file's
temporary file (in `keys/`, or of a `dids/*.key.json`) is `0600` and holds
a secret; the others hold none and, on Unix, are `0644` less the umask, so
never group- or world-writable. If a key
file or `dids/NAME.json` is a symbolic link, a save replaces the link with a
regular file and leaves the file it pointed to unchanged. A linked
`contacts.json` or `following.json` is read before it is saved, and on Unix
that read refuses the link, naming it: the command fails, and neither the
link nor the file it points to changes. On other systems the link is
followed to read, and the save replaces it as above.

Key names, like contact names, are 1 to 64 letters, digits, `-` and
`_`, and may not start with `-`. An older `trust` allowed a leading `-`;
such a key (`-x`, or one made only of dashes, like `-`) is refused too, and
the error says to rename `keys/-x.json` (and any `dids/-x.*` files) to a
name that does not start with `-` (`trust info` shows the `trust` home).
Remove such a contact by deleting it from `contacts.json`. Until then,
`@-x` still names it.

## Not supported yet

- Creating DIDs with witnesses or watchers (verifying them works), moving a
  portable DID, and deactivating from the CLI. The core has `append` for
  any log update.
- Generating the parallel `did:web`.
- Full IDNA2008 for international domain names: names are lowercased and
  punycoded, but not Unicode-normalized.
- Resolving `did:plc`, `did:jwk` or `did:peer`.
