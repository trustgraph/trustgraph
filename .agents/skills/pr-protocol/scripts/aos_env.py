"""aos_env.py — find and read the fleet config, `.aos-pr-skills.env`, and the fleet dir it names.

The config file is the first of:
  1. the file `AOS_PR_SKILLS_ENV` names;
  2. `.aos-pr-skills.env` at the root of the checkout the caller sits in;
  3. `.aos-pr-skills.env` at the primary checkout's root, so a gitignored config reaches every worktree.
With none present, the path of (2), which reads as empty.

`lib/aos-env.sh` is the bash twin. Change both.
"""

from __future__ import annotations

import os
import re
from pathlib import Path

ENV_NAME = ".aos-pr-skills.env"
LINE = re.compile(r'^(AOS_[A-Z_]+)="([^"]*)"$', re.M)


def checkout_root(here: Path) -> Path | None:
    """The checkout `here` sits in, without a git spawn."""
    here = Path(here).resolve()
    return next((p for p in (here, *here.parents) if (p / ".git").exists()), None)


def primary_root(here: Path) -> Path | None:
    """The primary checkout of the checkout `here` sits in. A linked worktree's `.git` is a file naming its git dir,
    whose `commondir` names the shared one."""
    root = checkout_root(here)
    if root is None:
        return None
    dot = root / ".git"
    if dot.is_dir():
        return root
    m = re.match(r"gitdir: (.+)", dot.read_text(encoding="utf-8").strip())
    if not m:
        return root
    gitdir = (root / m.group(1)).resolve()
    common = gitdir / "commondir"
    if not common.is_file():
        return root
    return (gitdir / common.read_text(encoding="utf-8").strip()).resolve().parent


def env_file(here: Path) -> Path:
    if named := os.environ.get("AOS_PR_SKILLS_ENV"):
        return Path(named)
    root = checkout_root(here)
    if root is None:
        return Path(ENV_NAME)
    own = root / ENV_NAME
    if not own.is_file() and (primary := primary_root(here)) is not None and (primary / ENV_NAME).is_file():
        return primary / ENV_NAME
    return own


def read_env(path: Path) -> dict[str, str]:
    try:
        return dict(LINE.findall(Path(path).read_text(encoding="utf-8")))
    except OSError:
        return {}


def config(here: Path) -> dict[str, str]:
    return read_env(env_file(here))


def aos_dir(here: Path, cfg: dict[str, str] | None = None) -> Path:
    """The fleet's machine-local dir: `AOS_DIR` (environment, then config), relative to the primary checkout or
    absolute; default `.aos`."""
    cfg = config(here) if cfg is None else cfg
    raw = os.environ.get("AOS_DIR") or cfg.get("AOS_DIR") or ".aos"
    p = Path(raw).expanduser()
    if p.is_absolute():
        return p
    base = primary_root(here) or Path.cwd()
    return base / p
