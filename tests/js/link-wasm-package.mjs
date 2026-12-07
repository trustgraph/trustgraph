// Links the built @trustgraph/trustgraph-wasm package (target/npm/trustgraph-wasm,
// from scripts/build-wasm-package.sh) into tests/js/node_modules, so the
// typecheck:wasm configs resolve it as a consumer does: through node_modules
// and the package.json "exports" map, not a tsconfig "paths" alias.
import { existsSync, mkdirSync, rmSync, symlinkSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const pkg = resolve(here, "../../target/npm/trustgraph-wasm");
const link = resolve(here, "node_modules/@trustgraph/trustgraph-wasm");

if (!existsSync(resolve(pkg, "package.json"))) {
  console.error(`${pkg} is not built: run scripts/build-wasm-package.sh first`);
  process.exit(1);
}
mkdirSync(dirname(link), { recursive: true });
rmSync(link, { force: true, recursive: true });
// "junction" lets Windows link a directory without admin rights; POSIX ignores it.
symlinkSync(pkg, link, "junction");
