// Pack check for the WebAssembly package. After a build, it runs
// `npm pack --dry-run --json` in the package directory and fails when the
// tarball lacks a file that package.json names in `types`, `main`, `module`
// or anywhere in `exports`, or that one of those type files imports,
// re-exports, `require`s or `/// <reference path>`s by relative path
// (followed to the end, so
// `trustgraph-wasm.d.ts`'s `export * from "./trustgraph.js"` requires
// `trustgraph.d.ts`), so a missing "files" entry shows before publishing, not
// after:
//
//   scripts/build-wasm-package.sh && node tests/js/pack-wasm.mjs [DIR]
//
// DIR defaults to target/npm/trustgraph-wasm (the build's output).
import assert from "node:assert/strict";
import { execSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join, posix, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const pkgDir = resolve(process.argv[2] ?? join(root, "target/npm/trustgraph-wasm"));
const manifest = JSON.parse(readFileSync(join(pkgDir, "package.json"), "utf8"));

// Every path the manifest names: the entry fields and each string leaf of
// `exports` (conditions nest; a null target names nothing).
const named = new Set();
const collect = (value) => {
  if (typeof value === "string") named.add(value);
  else if (value && typeof value === "object") Object.values(value).forEach(collect);
};
collect(manifest.exports);
for (const field of ["main", "module", "types", "typings"]) collect(manifest[field]);
assert.ok(named.size > 0, `${pkgDir}/package.json names no files`);
const wildcards = [...named].filter((p) => p.includes("*"));
assert.deepEqual(wildcards, [], "wildcard paths in package.json; this check only knows plain paths");

// npm is npm.cmd on Windows, which only runs through a shell.
const out = execSync("npm pack --dry-run --json", { cwd: pkgDir, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
const [packed] = JSON.parse(out);
const files = new Set(packed.files.map((f) => f.path));
const missing = [...named].filter((p) => !files.has(posix.normalize(p))).sort();
assert.deepEqual(missing, [], `package.json names files the tarball lacks (add them to "files")`);

// The type files a type file needs: each relative specifier in an
// `import`/`export … from "…"`, a side-effect `import "…"`, an
// `import("…")` or an `import x = require("…")`, mapped to the declaration
// file TypeScript reads for it (`x.js` -> `x.d.ts`, `x.cjs` -> `x.d.cts`,
// `x.mjs` -> `x.d.mts`), and each `/// <reference path="…" />`, a file path
// relative to the file (with or without `./`).
const specifier =
  /(?:\bfrom|\bimport|\bimport\s+(?:type\s+)?[\w$]+\s*=\s*require)\s*\(?\s*["'](\.{1,2}\/[^"']+)["']/g;
const reference = /^\s*\/\/\/\s*<reference\s+path\s*=\s*["']([^"']+)["']/gm;
const declFor = (spec) => {
  const ext = { ".js": ".d.ts", ".cjs": ".d.cts", ".mjs": ".d.mts" };
  for (const [js, dts] of Object.entries(ext)) if (spec.endsWith(js)) return spec.slice(0, -js.length) + dts;
  if (/\.d\.[cm]?ts$/.test(spec)) return spec;
  throw new Error(`type import "${spec}" has no .js, .cjs or .mjs extension; this check cannot resolve it`);
};
// The relative paths, from `dir`, of the type files `text` needs.
const needs = (text, dir) =>
  [...text.matchAll(specifier), ...text.matchAll(reference)].map(([, spec]) => posix.normalize(posix.join(dir, declFor(spec))));
// The scan can fail: each form above must be found, and only those.
assert.deepEqual(
  needs(
    [
      'export * from "./a.js";',
      'import type { B } from "../b.cjs";',
      'import "./c.mjs";',
      'type D = import("./d.js").D;',
      'import e = require("./e.js");',
      'export import f = require("./f.d.ts");',
      '/// <reference path="g.d.ts" />',
      '/// <reference types="node" />',
      'export * from "pkg";',
    ].join("\n"),
    "lib",
  ),
  ["lib/a.d.ts", "b.d.cts", "lib/c.d.mts", "lib/d.d.ts", "lib/e.d.ts", "lib/f.d.ts", "lib/g.d.ts"],
  "self-check: the type-file scan misses or invents a form",
);
const isTypes = (p) => /\.d\.[cm]?ts$/.test(p);
// Every type file the manifest names, then each file they need, read from the
// package directory: [needed path, the file that needs it].
const needed = [];
const seen = new Set();
const queue = [...named].map((p) => posix.normalize(p)).filter(isTypes);
while (queue.length > 0) {
  const file = queue.shift();
  if (seen.has(file)) continue;
  seen.add(file);
  for (const target of needs(readFileSync(join(pkgDir, file), "utf8"), posix.dirname(file))) {
    needed.push([target, file]);
    queue.push(target);
  }
}
assert.ok(needed.length > 0, "no type file imports another; expected trustgraph-wasm.d.ts to re-export ./trustgraph.js");
const unshipped = (shipped) => needed.filter(([target]) => !shipped.has(target)).map(([t, from]) => `${t} (needed by ${from})`);
assert.deepEqual(unshipped(files), [], `type files import files the tarball lacks (add them to "files")`);
const targets = new Set(needed.map(([t]) => t));
console.log(
  `pack ok: ${packed.name}@${packed.version} ships all ${named.size} paths its package.json names and the ${targets.size} type files they import (${files.size} files)`,
);
