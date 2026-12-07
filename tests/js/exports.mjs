// Export parity: every build exports exactly the functions that
// bindings/trustgraph.d.ts declares, and tests/js/types.ts calls each one.
//
//   node tests/js/exports.mjs crates/trustgraph-node/index.js                        # napi-rs
//   node tests/js/exports.mjs target/npm/trustgraph-wasm/node/trustgraph_wasm.cjs  # wasm, Node
//   node tests/js/exports.mjs target/npm/trustgraph-wasm/web/trustgraph_wasm.js    # wasm, web/Workers
//
// Several builds may be given at once. Exports a build adds on its own are
// allowed only by name (EXTRA, below).
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const read = (path) => readFileSync(resolve(root, path), "utf8");

const declared = [...read("bindings/trustgraph.d.ts").matchAll(/^export function (\w+)/gm)].map((m) => m[1]).sort();
assert.ok(declared.length > 0, "no `export function` in bindings/trustgraph.d.ts");

// Exports that one build adds to the shared API, and why.
const EXTRA = {
  // The web build's initializers (`await init()`, `initSync({ module })`),
  // typed in bindings/trustgraph-wasm.d.ts.
  web: ["default", "initSync"],
  // napi-rs's generated loader stamps which binary it loaded (a string).
  napi: ["__napiBindingTarget"],
};

// The compile-only check must call every declared function: a `tg.<name>(`
// call in code, not in a comment (a `//` after `:` is a URL, kept).
const types = read("tests/js/types.ts").replace(/\/\*[\s\S]*?\*\//g, "").replace(/(?<!:)\/\/.*$/gm, "");
const uncalled = declared.filter((name) => !new RegExp(`(?<![\\w.])tg\\.${name}\\(`).test(types));
assert.deepEqual(uncalled, [], "tests/js/types.ts does not call these functions of bindings/trustgraph.d.ts");

const builds = process.argv.slice(2);
assert.ok(builds.length > 0, "usage: node tests/js/exports.mjs <build> [<build> ...]");
for (const arg of builds) {
  const path = resolve(arg);
  let module;
  let extra;
  if (/[\\/]web[\\/][^\\/]+\.js$/.test(path)) {
    module = await import(pathToFileURL(path).href);
    extra = EXTRA.web;
  } else {
    module = createRequire(import.meta.url)(path);
    extra = path.includes("trustgraph_wasm") ? [] : EXTRA.napi;
  }
  const keys = Object.keys(module);
  const missing = declared.filter((name) => typeof module[name] !== "function");
  const undeclared = keys.filter((name) => !declared.includes(name) && !extra.includes(name)).sort();
  assert.deepEqual(missing, [], `${arg}: declared in bindings/trustgraph.d.ts but not exported as functions`);
  assert.deepEqual(undeclared, [], `${arg}: exported but not declared in bindings/trustgraph.d.ts`);
  if (extra === EXTRA.web) {
    assert.deepEqual(extra.filter((name) => typeof module[name] !== "function"), [], `${arg}: initializers missing`);
  }
  console.log(`exports ok: ${arg} (${declared.length} functions)`);
}
