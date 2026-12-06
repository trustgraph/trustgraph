# shellcheck shell=bash
# aos-env.sh — sourced. aos_env_file <dir> prints the fleet config path: the file AOS_PR_SKILLS_ENV names;
# else .aos-pr-skills.env at the root of <dir>'s checkout; else the one at the primary checkout's root, so a
# gitignored config reaches every worktree. aos_dir <dir> prints the fleet dir: AOS_DIR (environment, then the
# config file), relative to the primary checkout or absolute; default .aos. aos_env.py is the Python twin. Change both.
aos_env_file() {
  if [ -n "${AOS_PR_SKILLS_ENV:-}" ]; then
    printf '%s\n' "$AOS_PR_SKILLS_ENV"
    return 0
  fi
  local top common
  top=$(git -C "$1" rev-parse --show-toplevel 2>/dev/null) || top=.
  if [ ! -f "$top/.aos-pr-skills.env" ] \
    && common=$(git -C "$1" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) \
    && [ -f "${common%/*}/.aos-pr-skills.env" ]; then
    printf '%s\n' "${common%/*}/.aos-pr-skills.env"
    return 0
  fi
  printf '%s\n' "$top/.aos-pr-skills.env"
}

aos_dir() {
  local d="${AOS_DIR:-}" common
  [ -n "$d" ] || d=$(sed -n 's/^AOS_DIR="\(.*\)"$/\1/p' "$(aos_env_file "$1")" 2>/dev/null)
  d="${d:-.aos}"
  d="${d/#\~/$HOME}"
  case "$d" in
    /*) printf '%s\n' "$d" ;;
    *)
      common=$(git -C "$1" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || common="$PWD/.git"
      printf '%s\n' "${common%/*}/$d"
      ;;
  esac
}
