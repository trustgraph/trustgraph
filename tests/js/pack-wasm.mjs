// Pack check for the WebAssembly package. After a build, it runs
// `npm pack --dry-run --json` in the package directory and fails when the
// tarball lacks a file that package.json names in `types`, `main`, `module`
// or anywhere in `exports`, so a missing "files" entry shows before
// publishing, not after:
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
console.log(`pack ok: ${packed.name}@${packed.version} ships all ${named.size} paths its package.json names (${files.size} files)`);
