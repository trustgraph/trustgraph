#!/usr/bin/env bash
# worktree-size.sh — one WARN line (on stderr) when a worktree root passes its size limit. It never deletes.
#
#   usage: worktree-size.sh        (`just status` runs it)
#
# `.aos-pr-skills.env`: AOS_WORKTREES_WARN_DIR (default ~/.t3/worktrees) and AOS_WORKTREES_WARN_GIB (default 50;
# 0 = off). `du` of a big root takes about 30 s, so the size comes from a cache file ("<epoch> <bytes>",
# default `<fleet workspace>/worktrees-size`, env AOS_WORKTREES_SIZE_CACHE). A cache older than
# AOS_WORKTREES_SIZE_MAX_AGE_S (3600) is read again in the background, one `du` at a time (a lock). So a first run
# prints nothing, and a WARN line can be up to an hour old. AOS_WORKTREES_SIZE_SYNC=1 reads it in the foreground
# first (the tests use it).
#
# Exit 0 always: a failed read prints nothing.
set -uo pipefail
here=$(dirname "${BASH_SOURCE[0]}")
. "$(dirname "${BASH_SOURCE[0]}")/lib/aos-env.sh"
. "$(aos_env_file "$here")" || exit 0

dir=${AOS_WORKTREES_WARN_DIR:-~/.t3/worktrees}
dir=${dir/#\~/$HOME}
limit=${AOS_WORKTREES_WARN_GIB:-50}
[[ $limit =~ ^[0-9]+$ ]] && [ "$limit" -gt 0 ] && [ -d "$dir" ] || exit 0
cache=${AOS_WORKTREES_SIZE_CACHE:-$("$here/aos-workspace.sh" fleet 2>/dev/null)/worktrees-size}
max_age=${AOS_WORKTREES_SIZE_MAX_AGE_S:-3600}

at=0 bytes=''
[ -r "$cache" ] && read -r at bytes <"$cache"
[[ $at =~ ^[0-9]+$ ]] || at=0
[[ $bytes =~ ^[0-9]+$ ]] || bytes=''
refresh='
  exec 9>"$1.lock"; flock -n 9 || exit 0
  k=$(du -sk "$2" 2>/dev/null | cut -f1)
  [ -n "$k" ] && printf "%s %s\n" "$(date +%s)" "$((k * 1024))" >"$1.tmp" && mv "$1.tmp" "$1"
'
if (($(date +%s) - at > max_age)); then
  if [ "${AOS_WORKTREES_SIZE_SYNC:-}" = 1 ]; then
    bash -c "$refresh" _ "$cache" "$dir" </dev/null >/dev/null 2>&1
  else
    setsid bash -c "$refresh" _ "$cache" "$dir" </dev/null >/dev/null 2>&1 &
  fi
fi
if [ -n "$bytes" ] && ((bytes > limit * 1024 ** 3)); then
  echo "WARN|worktrees|$dir holds $((bytes / 1024 ** 3)) GiB, over the $limit GiB limit (AOS_WORKTREES_WARN_GIB): run \`just prune-worktrees --dry-run --root $dir\`" >&2
fi
exit 0
