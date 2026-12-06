# @trustgraph/trustgraph-wasm

[Trust Graph](https://trustgraph.net) compiled to WebAssembly. Runs in
browsers, Cloudflare Workers, Deno, Node, and inside Convex queries and
mutations. Same API as the native `@trustgraph/trustgraph` package; see the
[types](https://github.com/trustgraph/trustgraph/blob/main/bindings/trustgraph.d.ts) and the [architecture](https://github.com/trustgraph/trustgraph/blob/main/docs/architecture.md).

Outside Node, initialize the module once before any other call, from the
`.wasm` bytes or, where `fetch` can load it (browsers, Workers), by URL. Both
initializers are typed:

```ts
import init, { initSync, generateKeypair } from "@trustgraph/trustgraph-wasm";

initSync({ module: wasmBytes }); // or: await init();
const me = generateKeypair();
```

Under the `node` condition the package loads the `.wasm` itself and exports
the shared API only.

Build with `scripts/build-wasm-package.sh` (output in `target/npm/trustgraph-wasm`).
