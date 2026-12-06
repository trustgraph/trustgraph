// Compile-only check of the @trustgraph/trustgraph-wasm package's types (its
// web build): the shared API plus wasm-bindgen's initializers. Needs the
// package built first (scripts/build-wasm-package.sh); tsconfig.wasm.json maps
// the package name to target/npm/trustgraph-wasm.
import init, {
  generateKeypair, initSync, type InitInput, type InitOutput, type KeyInfo, type SyncInitInput,
} from "@trustgraph/trustgraph-wasm";

declare const bytes: Uint8Array<ArrayBuffer>;
const module: SyncInitInput = bytes;
const output: InitOutput = initSync({ module });
const url: InitInput = new URL("https://example.com/trustgraph_wasm_bg.wasm");
const loaded: Promise<unknown> = init({ module_or_path: url });
const fetched: Promise<unknown> = init();
const me: KeyInfo = generateKeypair();

// @ts-expect-error init is async: it returns a Promise
const notAwaited: InitOutput = init();
// @ts-expect-error the shared API keeps its types (generateKeypair takes no arguments)
generateKeypair(1);

export { output, loaded, fetched, me, notAwaited };
