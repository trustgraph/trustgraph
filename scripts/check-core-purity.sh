#!/usr/bin/env bash
# The core does no I/O: no files, network, processes, environment, clock or
# OS randomness. That is what lets it run unchanged in WebAssembly (browsers,
# Workers, Convex queries) and stay deterministic. This check fails CI if
# that ever changes.
set -euo pipefail
cd "$(dirname "$0")/.."

status=0

# 1. No I/O in the core's source. The one exception is src/random.rs, the
#    opt-in `random` feature (off by default), which must stay feature-gated.
forbidden='std::fs|std::net|std::process|std::env|std::io::std(in|out|err)|std::thread|SystemTime|Instant::now|Timestamp::now|getrandom|thread_rng|OsRng|tokio|async fn'
# (Comment lines are ignored: docs may mention where randomness comes from.)
if grep -rnE "$forbidden" crates/trustgraph-core/src --exclude=random.rs | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//'; then
  echo "error: trustgraph-core must not do I/O (matched: $forbidden)" >&2
  status=1
fi

if ! grep -q '^#\[cfg(feature = "random")\]$' crates/trustgraph-core/src/lib.rs; then
  echo "error: the random module must stay behind #[cfg(feature = \"random\")]" >&2
  status=1
fi

# 2. No I/O-capable crates among its dependencies (default features).
#    Resolve for explicit targets, never the host, so the answer does not
#    depend on the machine. wasm32 is the target purity protects; x86_64
#    Linux is the CI host. x86_64 macOS and Windows catch dependencies gated
#    on cfg(target_os = "macos") or cfg(windows). The aarch64 and musl
#    targets are the native package's release targets (.github/workflows/
#    npm.yml): they catch dependencies gated on cfg(target_arch = "aarch64")
#    or cfg(target_env = "musl"). `cargo tree --target` needs none of these
#    targets installed.
targets='wasm32-unknown-unknown x86_64-unknown-linux-gnu x86_64-apple-darwin x86_64-pc-windows-msvc
  aarch64-unknown-linux-gnu aarch64-apple-darwin aarch64-pc-windows-msvc
  x86_64-unknown-linux-musl aarch64-unknown-linux-musl'
for target in $targets; do
  deps=$(cargo tree --quiet --package trustgraph-core --edges normal --prefix none --target "$target" | awk '{print $1}' | sort -u)
  for crate in getrandom rand rand_core tokio async-std mio reqwest hyper ureq libc; do
    grep -qx "$crate" <<<"$deps" || continue
    # The one allowance: on aarch64, sha2 -> cpufeatures -> libc reads CPU
    # features (getauxval, sysctlbyname), which is not I/O (#105). It allows
    # that exact edge: libc reached from any other crate still fails.
    if [ "$crate" = libc ]; then
      parents=$(cargo tree --quiet --package trustgraph-core --edges normal --prefix none --target "$target" \
        --invert libc --depth 1 | tail -n +2 | awk '{print $1}' | sort -u)
      [ "$parents" = cpufeatures ] && continue
    fi
    echo "error: trustgraph-core depends on \`$crate\` (target $target)" >&2
    status=1
  done
done

[ "$status" -eq 0 ] && echo "trustgraph-core is pure: no I/O in source or dependencies"
exit "$status"
