// TypeScript types for `@trustgraph/trustgraph-wasm` (its web build): the
// shared API in `trustgraph.d.ts`, plus the initializers wasm-bindgen
// generates in `web/trustgraph_wasm.d.ts`. Initialize once before any other
// call: `initSync({ module })` with the .wasm bytes, or `await init()` where
// `fetch` can load the .wasm (browsers, Workers). The Node build (the `node`
// condition) loads the .wasm itself and has the shared types only.
//
// scripts/build-wasm-package.sh copies this file next to `trustgraph.d.ts` and
// `web/` in the package; the paths below resolve there. They carry a `.js`
// extension, which TypeScript maps to the `.d.ts` beside it: "nodenext" and
// "node16" need it, and "bundler" accepts it.
export * from "./trustgraph.js";
export { default, initSync } from "./web/trustgraph_wasm.js";
export type { InitInput, InitOutput, SyncInitInput } from "./web/trustgraph_wasm.js";
