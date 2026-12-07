// Compile-only check of @trustgraph/trustgraph-wasm as a Node ES module (import)
// consumer sees it: the package's "exports" map, "node" condition, gives the
// shared API and no web initializers. Run by `pnpm run typecheck:wasm`, which
// links the built package into tests/js/node_modules first.
import {
  generateKeypair,
  type KeyInfo,
  // @ts-expect-error the Node build loads the .wasm itself: no initSync
  initSync,
} from "@trustgraph/trustgraph-wasm";

const me: KeyInfo = generateKeypair();

export { me };
