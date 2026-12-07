// Pack-install smoke test for the native addon. After a build, it packs
// crates/trustgraph-node with `npm pack`, installs the tarball into a scratch
// project, and uses it there, as a contributor's local install would:
//
//   pnpm run build:node && node tests/js/pack.mjs
//
// It checks that the tarball holds the entry point, the loader, this
// platform's .node, the types and LICENSE; that the installed package exports
// exactly the functions bindings/trustgraph.d.ts declares, from `require` and
// from `import`; and runs tests/js/smoke.mjs against the installed copy.
// Set KEEP_PACK_DIR=1 to keep the scratch directory.
import assert from "node:assert/strict";
import { execFileSync, execSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const pkgDir = join(root, "crates/trustgraph-node");
const name = JSON.parse(readFileSync(join(pkgDir, "package.json"), "utf8")).name;
const declared = [...readFileSync(join(root, "bindings/trustgraph.d.ts"), "utf8").matchAll(/^export function (\w+)/gm)]
  .map((m) => m[1])
  .sort();
assert.ok(declared.length > 0, "no `export function` in bindings/trustgraph.d.ts");

// The installed package must load its own .node, not one this variable names.
const env = { ...process.env };
delete env.NAPI_RS_NATIVE_LIBRARY_PATH;
// npm is npm.cmd on Windows, which only runs through a shell; every path is quoted.
const npm = (args, cwd) => execSync(`npm ${args}`, { cwd, env, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });

const scratch = realpathSync(mkdtempSync(join(tmpdir(), "trustgraph-pack-")));
try {
  // 1. Pack, as `npm publish` would (prepack copies LICENSE and the d.ts in).
  const [packed] = JSON.parse(npm(`pack --json --pack-destination "${scratch}"`, pkgDir));
  const files = packed.files.map((f) => f.path).sort();
  const nodes = files.filter((f) => f.endsWith(".node"));
  assert.equal(nodes.length, 1, `expected one .node in the tarball (run \`pnpm run build:node\` first), got ${nodes}`);
  const expected = ["LICENSE", "README.md", "binding.js", "index.js", "package.json", "trustgraph.d.ts", nodes[0]].sort();
  assert.deepEqual(files, expected, "tarball contents");

  // 2. Install the tarball into an empty project.
  const app = join(scratch, "app");
  mkdirSync(app);
  writeFileSync(join(app, "package.json"), JSON.stringify({ name: "pack-smoke", version: "0.0.0", private: true }));
  npm(`install --no-audit --no-fund --no-package-lock "${join(scratch, packed.filename)}"`, app);
  const entry = createRequire(join(app, "package.json")).resolve(name);
  assert.ok(entry.startsWith(join(app, "node_modules")), `${name} resolved outside the scratch project: ${entry}`);

  // 3. Its exports, from a script inside the project: CommonJS keys and the
  //    ESM namespace (less `default`, and the `module.exports` name Node adds).
  const probe = `
    import { createRequire } from "node:module";
    const cjs = Object.keys(createRequire(import.meta.url)(${JSON.stringify(name)}));
    const esm = Object.keys(await import(${JSON.stringify(name)})).filter((k) => k !== "default" && k !== "module.exports");
    console.log(JSON.stringify({ cjs, esm }));`;
  writeFileSync(join(app, "probe.mjs"), probe);
  const { cjs, esm } = JSON.parse(execFileSync(process.execPath, ["probe.mjs"], { cwd: app, env, encoding: "utf8" }));
  assert.deepEqual(cjs.sort(), declared, "require(): exports differ from bindings/trustgraph.d.ts");
  assert.deepEqual(esm.sort(), declared, "import: exports differ from bindings/trustgraph.d.ts");

  // 4. The shared smoke test, against the installed copy.
  execFileSync(process.execPath, [join(root, "tests/js/smoke.mjs"), entry], { env, stdio: "inherit" });
  console.log(`pack ok: ${packed.filename} (${files.length} files, ${declared.length} functions)`);
} finally {
  if (process.env.KEEP_PACK_DIR) console.log(`kept ${scratch}`);
  else rmSync(scratch, { recursive: true, force: true });
}
