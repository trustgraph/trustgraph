#!/usr/bin/env bash
# Prints the version of the wasm-bindgen crate in Cargo.lock: the version the
# wasm-bindgen CLI must match. CI (ci.yml, npm.yml) installs that version, and
# scripts/build-wasm-package.sh names it in its install hint.
#
# Exits 1, with an error on stderr and nothing on stdout, when Cargo.lock has
# no wasm-bindgen entry or more than one.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"$/\1/p') || version=""

case "$version" in
  "")
    echo "error: Cargo.lock has no wasm-bindgen entry" >&2
    exit 1
    ;;
  *[[:space:]]*)
    echo "error: Cargo.lock has more than one wasm-bindgen version: ${version//$'\n'/ }" >&2
    exit 1
    ;;
esac
echo "$version"
