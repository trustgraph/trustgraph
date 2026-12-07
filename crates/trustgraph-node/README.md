# @trustgraph/trustgraph

[Trust Graph](https://trustgraph.net) as a native Node.js module (napi-rs).
Use it for heavy work in Node, including Convex Node actions via
`externalPackages`. Same API as `@trustgraph/trustgraph-wasm`; see the
[types](https://github.com/trustgraph/trustgraph/blob/main/bindings/trustgraph.d.ts) and the [architecture](https://github.com/trustgraph/trustgraph/blob/main/docs/architecture.md).

```sh
pnpm install && pnpm run build:node && pnpm run test:node   # from the repo root
```

## Install a local build

To try a local build in another project, pack it with the binary for this
machine and install the tarball:

```sh
pnpm install && pnpm run build:node        # from the repo root
cd crates/trustgraph-node && npm pack       # → trustgraph-trustgraph-<version>.tgz
cd /path/to/your/project && npm install /path/to/trustgraph-trustgraph-<version>.tgz
```

The tarball holds the entry point (`index.js`), napi-rs's loader
(`binding.js`), the `.node` that `pnpm run build:node` made for this machine,
the types and LICENSE. It runs only on this OS and CPU; a release instead
publishes one package per platform, installed through `optionalDependencies`
(see [releasing](../../docs/releasing.md)). After a rebuild, an installed copy
can load the new binary without a repack:
`NAPI_RS_NATIVE_LIBRARY_PATH=/absolute/path/to/trustgraph.<platform>.node node app.js`.

`node tests/js/pack.mjs` (from the repo root, after a build) runs this recipe
in a scratch directory and checks the result; CI runs it on macOS and Windows
(`.github/workflows/npm.yml`).
