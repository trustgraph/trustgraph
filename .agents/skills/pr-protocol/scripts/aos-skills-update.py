#!/usr/bin/env -S uv run --script
"""aos-skills-update.py — install or update the pr-* skills from their upstream repo, and check local edits.

    aos-skills-update.py [--tag vX.Y.Z]      update to the tag (default: the newest v* tag)
    aos-skills-update.py --base vX.Y.Z ...   first run on a copy with no lock: the tag the copy came from
    aos-skills-update.py --check             write nothing; report local edits, patches and a newer tag

Run it from the consumer repo. It reads `.aos-pr-skills.env` (aos_env.py says which one):
  AOS_SKILLS_UPSTREAM     `owner/repo` on GitHub, or a git URL or path; default airstack/pr-skills
  AOS_SKILLS_LOCK         the lock file, relative to the repo root; default .aos-pr-skills.lock
  AOS_SKILLS_LOCAL_EDITS  `yes` (default) or `no`; `no` makes --check fail on an edit, or a file added in an
                          upstream skill dir, with no patch line
The upstream cache is a bare clone in the fleet dir (AOS_DIR).

The lock holds `upstream`, `tag`, `commit`, one `file <blob> <path>` line per upstream file, and the
`patch <path> <url>` lines people add. An update merges each file three ways (base: the locked tag, local:
the working file, upstream: the new tag), keeps files the lock does not list, and drops every patch line.

Output, one fact per line: UPDATED|, REMOVED|, LOCAL|, CONFLICT|, PATCH|, BEHIND|, DONE|, WARN|, ERROR|.
Exit: 0 done; 1 a conflict, or under strict mode an edit or added file with no patch line; 2 an error.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import aos_env  # noqa: E402

PREFIX = ".agents/skills/"
DEFAULT_UPSTREAM = "airstack/pr-skills"
DEFAULT_LOCK = ".aos-pr-skills.lock"
HEADER = "# Written by aos-skills-update.py. Edit only patch lines: patch <path> <upstream PR or issue url>.\n"
TAG = re.compile(r"^v\d+(\.\d+)*$")
LS_REMOTE_TIMEOUT = 30


class Fail(Exception):
    pass


def out(line: str) -> None:
    print(line, flush=True)


def git(*args: str, cwd: Path | None = None, check: bool = True) -> subprocess.CompletedProcess:
    p = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)
    if check and p.returncode != 0:
        raise Fail(f"git|cmd=git {' '.join(args)} err={p.stderr.strip().splitlines()[-1:] or ''}")
    return p


@dataclass
class Lock:
    upstream: str = ""
    tag: str = ""
    commit: str = ""
    files: dict[str, str] = field(default_factory=dict)
    patches: dict[str, str] = field(default_factory=dict)

    @classmethod
    def read(cls, path: Path) -> Lock | None:
        if not path.is_file():
            return None
        lk = cls()
        for n, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            ln = raw.strip()
            if not ln or ln.startswith("#"):
                continue
            key, _, rest = ln.partition(" ")
            if key in ("upstream", "tag", "commit"):
                setattr(lk, key, rest.strip())
            elif key == "file" and len(parts := rest.split(" ", 1)) == 2:
                lk.files[parts[1]] = parts[0]
            elif key == "patch" and len(parts := rest.rsplit(" ", 1)) == 2:
                lk.patches[parts[0]] = parts[1].strip()
            else:
                raise Fail(f"bad-lock|path={path} line={n}")
        if not (lk.upstream and lk.tag and lk.commit):
            raise Fail(f"bad-lock|path={path} missing=upstream,tag,commit")
        return lk

    def write(self, path: Path) -> None:
        body = [HEADER, f"upstream {self.upstream}\n", f"tag {self.tag}\n", f"commit {self.commit}\n"]
        body += [f"file {blob} {p}\n" for p, blob in sorted(self.files.items())]
        body += [f"patch {p} {u}\n" for p, u in sorted(self.patches.items())]
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_name(path.name + ".tmp")
        tmp.write_text("".join(body), encoding="utf-8")
        tmp.replace(path)


def blob_id(data: bytes) -> str:
    return hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()


def local_blob(path: Path) -> str | None:
    if path.is_symlink():
        return blob_id(os.readlink(path).encode())
    return blob_id(path.read_bytes()) if path.is_file() else None


def url_of(upstream: str) -> str:
    if re.fullmatch(r"[\w.-]+/[\w.-]+", upstream) and not Path(upstream).exists():
        return f"https://github.com/{upstream}.git"
    return upstream


def is_ignored(root: Path, path: Path) -> bool:
    try:
        rel = path.resolve().relative_to(root.resolve())
    except ValueError:
        return False
    return git("check-ignore", "-q", "--no-index", str(rel), cwd=root, check=False).returncode == 0


class Upstream:
    def __init__(self, root: Path, cfg: dict[str, str], upstream: str):
        self.upstream = upstream
        self.url = url_of(upstream)
        base = aos_env.aos_dir(root, cfg)
        key = hashlib.sha1(self.url.encode()).hexdigest()[:12]
        self.cache = base / "skills-upstream" / f"{key}.git"
        self.fetched = False

    def fetch(self) -> None:
        if self.fetched:
            return
        if not (self.cache / "HEAD").exists():
            self.cache.parent.mkdir(parents=True, exist_ok=True)
            gi = self.cache.parent.parent / ".gitignore"
            if not gi.exists():
                gi.write_text("*\n")
            git("init", "-q", "--bare", str(self.cache))
        git("--git-dir", str(self.cache), "fetch", "-q", "--prune", "--force", self.url,
            "+refs/tags/*:refs/tags/*")  # fmt: skip
        self.fetched = True

    def g(self, *args: str, check: bool = True) -> subprocess.CompletedProcess:
        return git("--git-dir", str(self.cache), *args, check=check)

    def newest(self) -> str:
        tags = [t for t in self.g("tag", "-l", "v*", "--sort=-v:refname").stdout.split() if TAG.match(t)]
        if not tags:
            raise Fail(f"no-tags|upstream={self.upstream}")
        return tags[0]

    def remote_newest(self) -> str | None:
        try:
            p = subprocess.run(["git", "ls-remote", "--tags", "--refs", self.url], capture_output=True, text=True,
                               timeout=LS_REMOTE_TIMEOUT)  # fmt: skip
        except (subprocess.TimeoutExpired, OSError):
            return None
        if p.returncode != 0:
            return None
        tags = [ln.rsplit("refs/tags/", 1)[-1] for ln in p.stdout.splitlines()]
        tags = [t for t in tags if TAG.match(t)]
        return max(tags, key=lambda t: tuple(int(x) for x in t[1:].split(".")), default=None)

    def commit(self, tag: str) -> str:
        p = self.g("rev-parse", "-q", "--verify", f"refs/tags/{tag}^{{commit}}", check=False)
        if p.returncode != 0:
            raise Fail(f"no-tag|tag={tag} upstream={self.upstream}")
        return p.stdout.strip()

    def tree(self, commit: str) -> dict[str, tuple[str, str]]:
        """{path: (mode, blob)} for every file under PREFIX at the commit."""
        files = {}
        for ln in self.g("ls-tree", "-r", commit, "--", PREFIX).stdout.splitlines():
            meta, path = ln.split("\t", 1)
            mode, kind, blob = meta.split()
            if kind == "blob":
                files[path] = (mode, blob)
        return files

    def content(self, blob: str) -> bytes:
        p = subprocess.run(["git", "--git-dir", str(self.cache), "cat-file", "blob", blob], capture_output=True)
        if p.returncode != 0:
            raise Fail(f"no-blob|blob={blob}")
        return p.stdout


def merge3(local: bytes, base: bytes, theirs: bytes) -> tuple[bytes, int]:
    with tempfile.TemporaryDirectory() as d:
        paths = []
        for name, data in (("local", local), ("base", base), ("upstream", theirs)):
            p = Path(d) / name
            p.write_bytes(data)
            paths.append(str(p))
        r = subprocess.run(["git", "merge-file", "-p", "-L", "local", "-L", "base", "-L", "upstream", *paths],
                           capture_output=True)  # fmt: skip
    if r.returncode < 0 or r.returncode > 127:
        raise Fail(f"merge-file|rc={r.returncode}")
    return r.stdout, r.returncode


def put(path: Path, data: bytes, mode: str) -> None:
    if path.is_symlink() or path.exists():
        path.unlink()
    path.parent.mkdir(parents=True, exist_ok=True)
    if mode == "120000":
        path.symlink_to(data.decode())
        return
    path.write_bytes(data)
    path.chmod(0o755 if mode == "100755" else 0o644)


def settings(root: Path) -> tuple[dict[str, str], str, Path, bool]:
    cfg = aos_env.config(root)
    upstream = os.environ.get("AOS_SKILLS_UPSTREAM") or cfg.get("AOS_SKILLS_UPSTREAM") or DEFAULT_UPSTREAM
    lock = Path(os.environ.get("AOS_SKILLS_LOCK") or cfg.get("AOS_SKILLS_LOCK") or DEFAULT_LOCK).expanduser()
    lock = lock if lock.is_absolute() else root / lock
    strict = (os.environ.get("AOS_SKILLS_LOCAL_EDITS") or cfg.get("AOS_SKILLS_LOCAL_EDITS") or "yes") == "no"
    if strict:
        for p in (aos_env.env_file(root), lock):
            if is_ignored(root, p):
                raise Fail(f"strict-ignored|path={p} fix=commit it, or set AOS_SKILLS_LOCAL_EDITS=\"yes\"")
    return cfg, upstream, lock, strict


def added_files(root: Path, lk: Lock) -> list[str]:
    """Files git tracks, or would track, inside a skill dir the lock lists files in, that the lock does not list."""
    skills = sorted({"/".join(p.split("/")[:3]) for p in lk.files if p.count("/") >= 3})
    real_root = root.resolve()
    found: set[str] = set()
    for skill in skills:
        # git does not follow a pathspec through a symlink: ask for the real dir, then map back.
        try:
            real = (root / skill).resolve().relative_to(real_root).as_posix()
        except ValueError:
            out(f"WARN|skill-dir-outside-repo path={skill}")
            continue
        p = git("--literal-pathspecs", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", real,
                cwd=root)  # fmt: skip
        for f in filter(None, p.stdout.split("\0")):
            path = skill + f[len(real) :]
            if path not in lk.files and (root / path).exists():
                found.add(path)
    return sorted(found)


def check(root: Path, upstream: str, lock_path: Path, strict: bool, up: Upstream) -> int:
    lk = Lock.read(lock_path)
    if lk is None:
        raise Fail(f"no-lock|path={lock_path} fix=run aos-skills-update.py")
    bad = 0
    for path, blob in sorted(lk.files.items()):
        have = local_blob(root / path)
        if have == blob:
            continue
        if path in lk.patches:
            out(f"PATCH|path={path} url={lk.patches[path]}")
            continue
        out(f"LOCAL|path={path}" + (" state=deleted" if have is None else ""))
        bad += 1
    if strict:
        for path in added_files(root, lk):
            if path in lk.patches:
                out(f"PATCH|path={path} url={lk.patches[path]}")
                continue
            out(f"LOCAL|path={path} state=added")
            bad += 1
    newest = up.remote_newest()
    if newest is None:
        out(f"WARN|upstream-unreachable url={up.url}")
    elif newest != lk.tag and tuple(map(int, newest[1:].split("."))) > tuple(map(int, lk.tag[1:].split("."))):
        out(f"BEHIND|tag={lk.tag} newest={newest}")
    out(f"DONE|check tag={lk.tag} local={bad} patches={len(lk.patches)} strict={'yes' if strict else 'no'}")
    return 1 if strict and bad else 0


def update(root: Path, upstream: str, lock_path: Path, up: Upstream, tag: str | None, base_tag: str | None) -> int:
    lk = Lock.read(lock_path)
    if lk is not None and lk.upstream != upstream and not base_tag:
        raise Fail(f"upstream-changed|lock={lk.upstream} env={upstream} fix=pass --base <tag> from {upstream}")
    up.fetch()
    new_tag = tag or up.newest()
    new_commit = up.commit(new_tag)
    new = up.tree(new_commit)

    if base_tag:
        base = {p: b for p, (_, b) in up.tree(up.commit(base_tag)).items()}
        differ = sum(1 for p, b in base.items() if (h := local_blob(root / p)) is not None and h != b)
        if differ:
            # Each differing file merges as a local edit: right for real edits, wrong for a copy of another commit.
            out(f"WARN|base-mismatch|files={differ}")
    elif lk is not None:
        if up.commit(lk.tag) != lk.commit:
            raise Fail(f"tag-moved|tag={lk.tag} lock={lk.commit} upstream={up.commit(lk.tag)}")
        base = dict(lk.files)
    else:
        present = sorted(p for p in new if (root / p).exists())
        if present:
            raise Fail(f"no-lock|path={lock_path} present={len(present)} fix=pass --base <the tag the copy came from>")
        base = {}

    writes: list[tuple[Path, bytes, str]] = []
    removes: list[Path] = []
    report: list[str] = []
    conflicts = 0
    for path in sorted(set(base) | set(new)):
        dest = root / path
        have = local_blob(dest)
        b = base.get(path)
        if path in new:
            mode, n = new[path]
            if have == n:
                continue
            if have is None:
                if b is None or b != n:
                    writes.append((dest, up.content(n), mode))
                    report.append(f"UPDATED|path={path}")
                else:
                    report.append(f"LOCAL|path={path} state=deleted")
                continue
            if have == b:
                writes.append((dest, up.content(n), mode))
                report.append(f"UPDATED|path={path}")
                continue
            if b == n:
                report.append(f"LOCAL|path={path}")
                continue
            merged, rc = merge3(dest.read_bytes(), up.content(b) if b else b"", up.content(n))
            writes.append((dest, merged, mode))
            if rc:
                conflicts += 1
                report.append(f"CONFLICT|path={path}")
            else:
                report.append(f"LOCAL|path={path} state=merged")
        else:
            if have is None:
                continue
            if have == b:
                removes.append(dest)
                report.append(f"REMOVED|path={path}")
            else:
                conflicts += 1
                report.append(f"CONFLICT|path={path} reason=upstream-deleted")

    for dest, data, mode in writes:
        put(dest, data, mode)
    for dest in removes:
        dest.unlink()
        d = dest.parent
        while d != root and d.is_dir() and not any(d.iterdir()):
            d.rmdir()
            d = d.parent
    for line in report:
        out(line)
    if lk is not None:
        for p, u in sorted(lk.patches.items()):
            out(f"PATCH|path={p} url={u} state=expired")
    Lock(upstream, new_tag, new_commit, {p: b for p, (_, b) in new.items()}).write(lock_path)
    out(f"DONE|update tag={new_tag} commit={new_commit} conflicts={conflicts} lock={lock_path}")
    return 1 if conflicts else 0


def main() -> int:
    ap = argparse.ArgumentParser(prog="aos-skills-update.py", description=__doc__.splitlines()[0])
    ap.add_argument("--tag", help="the tag to update to (default: the newest v* tag)")
    ap.add_argument("--base", help="the tag the current copy came from, when there is no lock")
    ap.add_argument("--check", action="store_true", help="write nothing; report local edits and a newer tag")
    a = ap.parse_args()
    try:
        top = git("rev-parse", "--show-toplevel", check=False)
        if top.returncode != 0:
            raise Fail("not-a-git-checkout|fix=run it from the consumer repo")
        root = Path(top.stdout.strip())
        cfg, upstream, lock_path, strict = settings(root)
        up = Upstream(root, cfg, upstream)
        if a.check:
            if a.tag or a.base:
                raise Fail("bad-args|--check takes no --tag or --base")
            return check(root, upstream, lock_path, strict, up)
        return update(root, upstream, lock_path, up, a.tag, a.base)
    except Fail as e:
        out(f"ERROR|{e}")
        return 2


if __name__ == "__main__":
    sys.exit(main())
