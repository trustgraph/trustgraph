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
the shared API only. That build is CommonJS and its types are too
(`trustgraph.d.cts`), so both `require` and `import` type-check under
`module` `node16`, `node18`, `node20` and `nodenext`.

Build with `scripts/build-wasm-package.sh` (output in `target/npm/trustgraph-wasm`).
The package is not on npm yet: build it, then install it from that folder
(`npm install path/to/target/npm/trustgraph-wasm`) or copy its `web/` folder
next to your page.

## Browser quickstart

The browser build must load its `.wasm` before the first call: `await init()`
once, then use the functions. A call before `init()` resolves fails with
`TypeError: Cannot read properties of undefined`.

With a bundler (the package installed from the folder above):

```js
import init, * as tg from "@trustgraph/trustgraph-wasm";

await init(); // fetches trustgraph_wasm_bg.wasm from next to the module

const me = tg.generateKeypair();
const credential = tg.signAtom(
  { source: me.did, target: "https://sushi.example", content: "sushi", value: 0.9 },
  me.secretKeyMultibase,
  new Date().toISOString(),
);
console.log(tg.verify(credential).valid); // true
```

`init()` finds the `.wasm` with `new URL("trustgraph_wasm_bg.wasm", import.meta.url)`.
If your bundler does not copy that file, serve it yourself and pass its URL:
`await init({ module_or_path: "/assets/trustgraph_wasm_bg.wasm" })`. The
package exports the file as `@trustgraph/trustgraph-wasm/trustgraph_wasm_bg.wasm`.

Plain ES modules, no bundler: copy `target/npm/trustgraph-wasm/web/` next to
your page as `trustgraph-wasm/`, and serve the folder over http (`file://`
pages cannot fetch the `.wasm`):

```html
<script type="module">
  import init, * as tg from "./trustgraph-wasm/trustgraph_wasm.js";

  await init(); // or init({ module_or_path: "./trustgraph-wasm/trustgraph_wasm_bg.wasm" })

  const me = tg.generateKeypair();
  const credential = tg.signAtom(
    { source: me.did, target: "https://sushi.example", content: "sushi", value: 0.9 },
    me.secretKeyMultibase,
    new Date().toISOString(),
  );
  document.body.textContent = JSON.stringify(tg.verify(credential), null, 2);
</script>
```

## Other runtimes

- **Node:** `import * as tg from "@trustgraph/trustgraph-wasm"` resolves to the
  CommonJS build, which loads the `.wasm` itself. No `init()`.
- **Bundling for Node** (`esbuild --platform=node`, for example): the bundle
  gets that same build, but TypeScript with `"moduleResolution": "bundler"`
  reads the browser types, so calls to `init` and `initSync` still typecheck.
  Set `"customConditions": ["node"]` under `compilerOptions` in your tsconfig.
  A bundle that inlines the package builds without error but fails when it
  loads: CommonJS output throws `ENOENT` for `trustgraph_wasm_bg.wasm` next
  to the bundle, and ESM output throws `__dirname is not defined`. Either
  keep the package out of the bundle (`esbuild --packages=external`, or
  `--external:@trustgraph/trustgraph-wasm`), or, for CommonJS output, copy
  `node/trustgraph_wasm_bg.wasm` from the package next to the bundle.
- **No `fetch`** (Convex queries and mutations): call
  `tg.initSync({ module: wasmBytes })` with the bytes of
  `trustgraph_wasm_bg.wasm` instead of `await init()`.
- **The native package** `@trustgraph/trustgraph` needs no initialization.

## Errors and limits

Every error has a stable `code` (`ErrorCode` in the
[types](https://github.com/trustgraph/trustgraph/blob/main/bindings/trustgraph.d.ts)),
the same as the native package throws for the same input, with the same
message:

```js
try {
  tg.signAtom(atom, me.secretKeyMultibase, new Date().toISOString());
} catch (e) {
  if (e.code === "InvalidAtom") showFieldError(e.message);
  else throw e;
}
```

The codes: `StringExpected` (a `TypeError`), `InvalidArg`, `InvalidInput`,
`InputTooLarge`, `Json`, `InvalidValue`, `InvalidAtom`, `InvalidId`,
`InvalidKey`, `InvalidCredential`, `InvalidDid`, `InvalidFeed`,
`InvalidReputon`, `Verification` and `Random`.

A string over 16 MiB (16,777,216 UTF-8 bytes), as an argument or anywhere in
a JSON argument (an atom's `content`), throws `InputTooLarge`, as does an
array over 10,000,000 items. The string is already copied into wasm memory
when it is checked, so the cap bounds the work, not that copy; and wasm
memory, once grown, stays grown for the page's life. Check sizes before the
call if your input is untrusted.

Every call is synchronous and blocks the thread it runs on. Run large `lens`
jobs in a Web Worker: `lens` over 20,000 items took about 1.8 s on a
browser's main thread.
