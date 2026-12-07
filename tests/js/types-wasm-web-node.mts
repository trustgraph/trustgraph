// Compile-only check that the package's web type entry (trustgraph-wasm.d.ts)
// loads under "moduleResolution": "node16" (and so "nodenext": both reject an
// extensionless relative import in an ES module, TS2834/TS2835), for a
// consumer whose conditions reach it (no "node" condition). The `node` export
// condition never reaches this file, so it is read by relative path into the
// linked package; `pnpm run typecheck:wasm` links it into tests/js/node_modules.
// Only tsconfig.wasm-node16.json includes this file: the web types need the DOM
// lib, and tsconfig.wasm-node.json stays without it, so a DOM type leaking into
// the Node build's types still fails there.
/// <reference lib="dom" />
import init, {
  generateKeypair, initSync, type InitOutput, type KeyInfo, type SyncInitInput,
} from "./node_modules/@trustgraph/trustgraph-wasm/trustgraph-wasm.js";

declare const bytes: Uint8Array<ArrayBuffer>;
const module: SyncInitInput = bytes;
const output: InitOutput = initSync({ module });
const fetched: Promise<unknown> = init();
const me: KeyInfo = generateKeypair();

// @ts-expect-error the shared API keeps its types (generateKeypair takes no arguments)
generateKeypair(1);

export { output, fetched, me };
