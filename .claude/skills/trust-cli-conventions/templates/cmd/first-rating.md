# A new user's first rating

Text outside code blocks is ignored by trycmd, so transcripts double as docs.
`first-rating.out/` (only a `.keep`) turns on the sandbox: commands run in a
temp copy of `first-rating.in/`, and `TRUST_HOME=home` (set by the harness)
lands inside it.

A fresh home has no keys, and `key list` prints nothing:

```console
$ trust key list

$ trust key new
{"name":"default","did":"did:key:z6Mk[..]"}

```

Pin the timestamp so the output is deterministic. The DID is random, so it is elided:

```console
$ trust atom --target https://sushi.example --content sushi --value 4/5 --timestamp 2026-01-01T00:00:00Z
{"source":"did:key:z6Mk[..]","target":"https://sushi.example","content":"sushi","value":"0.8","timestamp":"2026-01-01T00:00:00Z"}

```

Out-of-range values are usage errors: exit 2, message on stderr (merged here):

```console
$ trust atom --target https://sushi.example --value 1.5
? 2
error: invalid value '1.5' for '--value <VALUE>': [..]

For more information, try '--help'.

```

trycmd runs no shell, so `trust atom ... --sign | trust add` becomes a fixture
file. `friend.json` was signed by a fixed DID, so its outputs are exact:

```console
$ trust id friend.json
QmfMej9TASXBi8GMs1Hr4VqrH1uTXpZBgcfMJB7fJSnjhb

$ trust add friend.json
{"id":"QmfMej9TASXBi8GMs1Hr4VqrH1uTXpZBgcfMJB7fJSnjhb","added":true,"signed":true}

$ trust add friend.json
{"id":"QmfMej9TASXBi8GMs1Hr4VqrH1uTXpZBgcfMJB7fJSnjhb","added":false,"signed":true}

$ trust lens did:key:z6MkiFx3YexsZgpWm4AZDVjNS5Zzh938m3qEdPApjE4VjMx1 --topic sushi
{"target":"https://sushi.example","score":0.9,"confidence":1.0,"hops":1,"raters":1}

```

Runtime errors exit 1 and name the file:

```console
$ trust verify missing.json
? 1
error: opening missing.json: [..]

```

`...` on its own line skips any number of lines:

```console
$ trust lens --help
See the world through an agent's lens: [..]
...

```
