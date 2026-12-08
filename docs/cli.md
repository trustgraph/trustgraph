# `trust` flags and environment

Every flag of every `trust` command, taken from its `--help`. For what each
command does, see [Commands](../README.md#commands); `trust <command> --help`
is the full reference.

## Global flags

These work with every command, before or after its name
(`trust --pretty key list` and `trust key list --pretty` are the same).

| flag | env var | what it does |
| :--- | :--- | :--- |
| `--home <DIR>` | `TRUST_HOME` | Directory for keys, contacts and the local store. Default: the platform data directory (`trust info` shows it). A directory `trust` makes in it, or the home itself, is made only after the links on its path pass the `-o` link check (see [Identity](#identity-trust-did), the `-o` files) |
| `--pretty` | | Pretty-print JSON output |
| `--offline` | `TRUST_OFFLINE` | Never use the network: resolve `did:web` and `did:webvh` DIDs from the cache only, and follow or pull local feeds only |
| `-h`, `--help` | | Print help (`--help` is longer than `-h` where a command has long help) |
| `-V`, `--version` | | Print the version (on `trust` itself only) |

## Environment

A flag always wins over its environment variable: `--home` over
`TRUST_HOME`, `--key` over `TRUST_KEY`.

| variable | what it does |
| :--- | :--- |
| `TRUST_HOME` | Same as `--home` |
| `TRUST_KEY` | The default for `--key`, on every command that takes it (see below). Unset, the key is `default` |
| `TRUST_OFFLINE` | `true` is the same as `--offline`; `false` is the default. Any other value (`1`, `yes`) is an error |
| `TRUST_HTTP_TIMEOUT` | How long a fetch may stall, in whole seconds, at least 1 (default 30). Applies to feed and DID fetches ([feeds](feeds.md)) |
| `TRUST_LOCK_TIMEOUT` | How long a run waits for another run's store, `following.json` or identity (`dids/NAME.json`) lock, in whole seconds, at least 1 (default 10). See [the store lock](#the-store-lock) |
| `HTTPS_PROXY`, `NO_PROXY` | The usual proxy settings, for feed and DID fetches |
| `TRUST_DID_TEST_ORIGIN` | For tests only: fetch `did:web` and `did:webvh` documents from this loopback origin instead of the DID's domain: `http://` and a host of `127.0.0.1`, `localhost` or `[::1]`, with an optional port and no user name or path (anything else is an error) |

## Command flags

Each command also takes the global flags. A command not listed here takes
no other flags: `verify`, `add`, `did show`, `contact rm`, `unfollow`,
`pull`, `info`, `completions`, and `key list`, `key show`, `key export`.

`--key <KEY>` names the key to use (default `default`, or `TRUST_KEY`).

### Keys and contacts

| command | flags |
| :--- | :--- |
| `key new [NAME]` | `--force`: replace an existing key with the same name, but not an update key of a `did:webvh` identity of the name, current or replaced ([identity](identity.md#rotate)). Without it, of two runs creating the same name at once, one fails and the other's key is kept |
| `key import [NAME]` | `--force`: replace an existing key with the same name, but not an update key of a `did:webvh` identity of the name, current or replaced ([identity](identity.md#rotate)). Without it, of two runs importing to the same name at once, one fails and the other's key is kept |
| `contact add NAME DID` | `--force`: replace an existing contact with the same name |
| `contact list` | `--format json\|table` (default `json`) |

### Making and signing atoms

**`trust rate`**

| flag | what it does |
| :--- | :--- |
| `-t`, `--target <TARGET>` | Who or what you are rating: a DID, URL, `@contact`, or other identifier |
| `-v`, `--value <VALUE>` | Trust value from -1 through 0 to 1, or `RATING/BEST` (e.g. `4/5`) |
| `-c`, `--content <CONTENT>` | What the trust is about: a topic or comma-separated tags |
| `-y`, `--yes` | Don't ask for confirmation |
| `--no-add` | Print the signed credential instead of adding it to the store |
| `--key <KEY>` | The key to sign with |

**`trust atom`**

| flag | what it does |
| :--- | :--- |
| `-t`, `--target <TARGET>` | Who or what is being rated (required) |
| `-v`, `--value <VALUE>` | Trust value from -1 through 0 to 1, or `RATING/BEST` |
| `-c`, `--content <CONTENT>` | What the trust is about: a topic or comma-separated tags |
| `-s`, `--source <SOURCE>` | Who is rating, as an absolute URI (default: the DID of `--key`) |
| `--replaces <CREDENTIAL_ID>` | The credential this atom supersedes (from `trust id --credential`), named as `trust publish` ships it |
| `-e`, `--extra <KEY=VALUE>` | Extra fields (repeatable) |
| `--timestamp <TIMESTAMP>` | Timestamp, RFC 3339 (default: now) |
| `--no-timestamp` | Leave out the timestamp (signed atoms always have one) |
| `--sign` | Sign the atom, producing a Verifiable Credential |
| `--key <KEY>` | The key to sign with, and the default source |

**`trust sign [FILE]`**

| flag | what it does |
| :--- | :--- |
| `--key <KEY>` | The key to sign with |
| `--created <CREATED>` | Proof creation time, RFC 3339 (default: now) |

**`trust id [FILE]`**

| flag | what it does |
| :--- | :--- |
| `--credential` | Print the credential ID (of the exact signed credential) instead of the atom ID |

**`trust convert [FILE]`**

| flag | what it does |
| :--- | :--- |
| `--to <TO>` | Output format: `atom`, `credential`, `canonical`, `reputon`, `vc-jwt`, `caip-261`, `ijv-csv`, `atproto-label`, `nostr-label`, `schema-org` |
| `--from <FROM>` | Input format: `atom` (default), `reputon`, `vc-jwt`, `caip-261` |
| `--topic <TOPIC>` | For `ijv-csv`: only atoms about this topic |
| `--negative <NEGATIVE>` | For `ijv-csv`: `drop` (default) or `keep` zero and negative values |
| `--key <KEY>` | The key that signs `--to vc-jwt` |

### The store lock

`trust add`, `trust rate`, `trust pull` and `trust follow` hold
`atoms.ndjson.lock` next to the store while each appends, so several runs can
add at once. The file holds the process id of the run that holds it. A run
that finds it waits up to 10 seconds, then fails with `the store is locked: …
held by process <pid>`. Set `TRUST_LOCK_TIMEOUT` to a whole number of seconds,
at least 1, to wait longer or shorter; any other value fails every command
that takes one of these locks: each that opens the store, `trust unfollow`,
which takes only the `following.json` lock below, each that caches a
`did:webvh` log, and each that takes an identity lock (below).

`trust follow`, `trust unfollow` and `trust pull` hold `following.json.lock`
the same way (the same wait, `TRUST_LOCK_TIMEOUT` and `the store is locked: …`
error, naming `following.json.lock`) while each updates `following.json`, only
for the moment of the update, not while a feed downloads. A pull writes back
only the feeds it pulled, and only those still listed as it found them, so a
feed unfollowed or followed while a slow pull runs stays that way.

`trust did webvh create`, `trust did webvh rotate`, `trust did web create`,
and `trust key new` / `trust key import` with `--force`, hold
`dids/NAME.json.lock` the same way while each changes the identity of key
`NAME` or its keys, so two never interleave
([identity](identity.md#rotate)).

A run that fetches a `did:webvh` log, or is given one with
`did resolve --log`, holds a lock beside its cache entry
(`cache/did/<entry>.json.lock`) the same way while it checks that the log
extends the cached one and caches it, so two runs never leave the cache on a
log that does not extend the other's.

`trust` never deletes a lock it did not make: it cannot tell for sure on
every platform whether that process is still running, and a reused process
id would make a live lock look stale. If process `<pid>` is not running
(`ps -p <pid>` on Linux and macOS, `tasklist /FI "PID eq <pid>"` on Windows),
a crashed run left the file behind: delete it.

### Signed and unsigned copies

A signed credential and an unsigned copy of its atom have the same atom ID.
The store keeps one record per ID, and a signed one wins: when only an
unsigned copy is stored, `trust add`, `pull` and `follow` append the signed
credential and report it as added, and `trust query --signed-only` and the
lens use it from then on. An unsigned copy added after a signed one is not
added and changes nothing. The store is never rewritten: both lines stay in
`atoms.ndjson`.

When one atom was signed twice (two different credentials, one atom ID),
the second is stored too and reported as added, but the atom keeps one
record, the first. A signed `replaces` withdraws only the credential it
names ([protocol](protocol.md) §6), so the lens keeps the atom until every
one of its stored credentials is replaced. With `--signed-only`, a credential
other than the record's counts only when it verifies; one that does not is
ignored with a warning. `trust publish` ships one credential per atom, one
that is not replaced when there is one, so a follower's lens matches yours.
The store keeps at most 16 credentials per atom besides the record's own: a
later one is reported as not added (and a line past it in `atoms.ndjson` is
skipped when the store is read), with one warning per atom per command, so
many signings of one atom cannot slow every later command.

A credential counts as its issuer's signature (the `proofValue` of its
`eddsa-jcs-2022` proof), not as its bytes. Anyone can add other members to a
credential's proof set: the copy still verifies, under another credential
ID, but it is the same signature. The store keeps the first credential with
a signature, and `trust add` reports a later copy as not added. Lines an
older `trust` already wrote are read the same way: the first with a
signature counts, the rest are skipped. A `replaces` withdraws the
credential it names and a copy of its signature that the store kept
instead: one that is the named credential once its other proof-set members
are dropped. So a copy does not bring a withdrawn rating back into the lens
or a published feed. `trust publish` ships a credential as its issuer
signed it: when the store kept a copy with other proof-set members, they
are dropped and the issuer's proof is shipped alone. A withdrawn credential
whose issuer's proof alone no `replaces` names (its issuer signed it with a
larger proof set, and that set was replaced) is not shipped at all.

`trust atom --replaces` names a credential as `trust publish` ships it:
given the ID of a stored copy with other proof-set members, or of a copy the
store skipped or did not add, it names the credential the store holds with
that signature, with its issuer's proof alone, and says so on stderr. A
follower holds that form, so they see the credential withdrawn too. A
`replaces` that names a copy the store skipped or did not add (another tool
may write one) still withdraws the credential the store holds with the
copy's signature, in any later command. A copy that was not added is not
written to `atoms.ndjson`: its ID, its atom's ID and its issuer's signature
go on one line of `atoms.ndjson.copies` next to it, which every command
that opens the store reads. A skipped line in `atoms.ndjson` is read the
same way. At most 16 copies are noted for one signature of an atom, so a
feed of copies cannot grow that file without end: a later copy is not
noted (a `replaces` naming it withdraws nothing through it), with one
warning per command. A file that holds more (from an older `trust`) is
read up to 16 per signature, and the next write keeps those first 16. A
line of `atoms.ndjson.copies` that is not valid UTF-8 or not a copy note
is skipped with a warning, as a bad line of `atoms.ndjson` is, and the
next write keeps it as it is.

### Reading the store

**`trust query`**

| flag | what it does |
| :--- | :--- |
| `--source <SOURCE>` | Only atoms from this source |
| `--target <TARGET>` | Only atoms about this target |
| `--topic <TOPIC>` | Only atoms about this topic (matches whole content or any tag) |
| `--content-prefix <CONTENT_PREFIX>` | Only atoms whose content starts with this |
| `--signed-only` | Only signed atoms |
| `--full` | Print full records (ID, atom and credential) instead of atoms |
| `--format <FORMAT>` | `json` (default) or `table` |

**`trust lens [AGENT]`**

| flag | what it does |
| :--- | :--- |
| `--depth <DEPTH>` | Maximum hops from the agent to a rating (default 3; 1 = direct ratings only) |
| `--decay <DECAY>` | How much each hop after the first counts, 0 to 1 (default 0.5) |
| `--topic <TOPIC>` | Only follow and score trust about this topic |
| `--signed-only` | Only use signed atoms |
| `--limit <LIMIT>` | Show at most this many results |
| `--min-value <VALUE>` | Only show results scoring at least this much (-1 to 1, or `RATING/BEST`) |
| `--max-value <VALUE>` | Only show results scoring at most this much |
| `--explain` | Show how each score came about |
| `--format <FORMAT>` | `json` (default), `table`, `dot` or `mermaid` |
| `--rollup` | Print rollup atoms instead of scores (pipe them to `trust sign`) |
| `--key <KEY>` | Whose lens, when no `AGENT` is given |

### Identity (`trust did`)

**`trust did resolve DID`**

| flag | what it does |
| :--- | :--- |
| `--log <FILE>` | Verify this `did:webvh` log (`did.jsonl`) instead of fetching it; it is cached for later offline use |
| `--witness <FILE>` | The `did-witness.json` that goes with `--log` |
| `--version-id <VERSION_ID>` | `did:webvh`: resolve the version with this `versionId` |
| `--version-number <VERSION_NUMBER>` | `did:webvh`: resolve this version number |
| `--version-time <VERSION_TIME>` | `did:webvh`: resolve the version in force at this time (RFC 3339) |

**`trust did forget DID`** takes no flags: it drops the DID's entry from the
DID cache (`cache/did/` in the trust home) and prints
`{"did": …, "forgotten": true|false}`. Use it when a forked `did:webvh` log
was cached first and the honest one is refused as not extending it
([identity](identity.md)).

**`trust did web create`** and **`trust did webvh create`**

| flag | `web` | `webvh` | what it does |
| :--- | :---: | :---: | :--- |
| `--domain <HOST[:PORT]>` | yes | yes | The domain that will host the DID (required) |
| `--path <PATH>` | yes | yes | A path on the domain, e.g. `dids/alice` (default `/.well-known/`) |
| `--key <KEY>` | yes | yes | The key that becomes the DID |
| `-o`, `--output <OUTPUT>` | yes | yes | Where to write `did.json` / `did.jsonl` (`-` for stdout) |
| `--force` | yes | yes | Replace the key's existing `did:web` or `did:webvh` identity (`webvh`: or move aside a `dids/NAME.next.key.json` with no identity, to `dids/NAME.replaced-N.next.key.json`) |
| `--prerotate` | | yes | Commit now to the next key, so a stolen current key can't take the DID over |
| `--portable` | | yes | Allow moving the DID to another domain later |
| `--version-time <VERSION_TIME>` | | yes | Time of this version, RFC 3339 (default: now) |

**`trust did webvh rotate`**

| flag | what it does |
| :--- | :--- |
| `--key <KEY>` | The key whose DID to rotate |
| `--version-time <VERSION_TIME>` | Time of this version, RFC 3339 (default: now) |
| `-o`, `--output <OUTPUT>` | Where to write `did.jsonl` (`-` for stdout; default `did.jsonl`) |

Each `-o` file is replaced whole: a reader sees the old file or the new one,
never part of either. When the file is a symbolic link, the file it points to
is replaced and the link stays; an existing file keeps its permissions. The
same holds for the files `trust publish -o DIR` writes: `index.json` and
`atoms.ndjson` (in `DIR/.well-known/trust/` with `--well-known`), and with
`--well-known` an empty `DIR/.nojekyll`, made only when missing (an existing
one is left as it is). On Unix, a link
another user owns in a sticky world-writable directory such as `/tmp` is
refused, with an error naming it, as Linux's `fs.protected_symlinks` would
refuse it (unless that user also owns the directory). This holds for every
link on the way to the file, not only the file's own: one standing for a
directory in the path (`/tmp/x` in `-o /tmp/x/did.jsonl`, or `DIR` itself
for `trust publish -o DIR`), or met inside another link's target. It is
checked before any missing directory is made, also past one
(`-o /tmp/new/../x/did.jsonl` checks `/tmp/x` before making `/tmp/new`).

See [identity](identity.md) for how these fit together.

### Feeds

| command | flags |
| :--- | :--- |
| `publish` | `-o`, `--out <DIR>`: where to write the feed (default `feed`). `--well-known`: write to `DIR/.well-known/trust/`. `--key <KEY>` (alias `--as`): whose atoms to publish |
| `follow FEED` | `--no-pull`: only add the feed to the list; don't pull it now |
| `following` | `--format json\|table` (default `json`) |

See [feeds](feeds.md).
