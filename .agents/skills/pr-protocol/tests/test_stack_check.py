from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "stack-check.sh"

FAKE_GH = f"#!{sys.executable}\n" + r'''import json, os, sys
args = sys.argv[1:]
prs = json.load(open(os.environ["FAKE_PRS"]))
if args[:2] == ["pr", "view"]:
    pr = prs.get(args[2])
    if pr is None:
        sys.stderr.write("no pull request found\n"); sys.exit(1)
    if "--jq" in args:
        # The script's one form: `[.a, .b, ...] | join(" ")` over the --json fields.
        q = args[args.index("--jq") + 1]
        keys = [k.strip().lstrip(".") for k in q.split("|")[0].strip("[] ").split(",")]
        sys.stdout.write(" ".join(str(pr[k]) for k in keys) + "\n"); sys.exit(0)
    sys.stdout.write(json.dumps(pr)); sys.exit(0)
sys.stderr.write("fake gh: unexpected " + " ".join(args) + "\n"); sys.exit(2)
'''


def git(cwd: Path, *args: str) -> str:
    return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=cwd, check=True,
                          capture_output=True, text=True).stdout.strip()  # fmt: skip


def commit(repo: Path, name: str) -> str:
    (repo / name).write_text(name + "\n")
    git(repo, "add", name)
    git(repo, "commit", "-q", "-m", name)
    return git(repo, "rev-parse", "HEAD")


@pytest.fixture
def stack(tmp_path):
    """main <- b1 (#1) <- b2 (#2) <- b3 (#3), each layer one commit on the one below."""
    origin = tmp_path / "origin.git"
    git(tmp_path, "init", "-q", "--bare", str(origin))
    work = tmp_path / "work"
    git(tmp_path, "clone", "-q", str(origin), str(work))
    git(work, "checkout", "-q", "-b", "main")
    commit(work, "base")
    heads = {}
    for n, br in ((1, "b1"), (2, "b2"), (3, "b3")):
        git(work, "checkout", "-q", "-b", br)
        heads[n] = commit(work, br)
    git(work, "push", "-q", "origin", "main", "b1", "b2", "b3")
    repo = tmp_path / "repo"
    git(tmp_path, "clone", "-q", str(origin), str(repo))
    bindir = tmp_path / "bin"
    bindir.mkdir()
    (bindir / "gh").write_text(FAKE_GH)
    (bindir / "gh").chmod(0o755)
    state = tmp_path / "prs.json"

    def publish(prs: dict[int, dict]) -> None:
        for n, pr in prs.items():
            git(work, "update-ref", f"refs/pull/{n}/head", pr["headRefOid"])
            git(work, "push", "-q", "-f", "origin", f"refs/pull/{n}/head")
        state.write_text(json.dumps({str(n): pr for n, pr in prs.items()}))

    def pr(n: int, base: str, head: str, oid: str, st: str = "OPEN") -> dict:
        return {"number": n, "baseRefName": base, "headRefName": head, "headRefOid": oid, "state": st}

    prs = {1: pr(1, "main", "b1", heads[1]), 2: pr(2, "b1", "b2", heads[2]), 3: pr(3, "b2", "b3", heads[3])}
    publish(prs)

    def run(*args: str) -> subprocess.CompletedProcess:
        env = dict(os.environ, PATH=f"{bindir}{os.pathsep}{os.environ['PATH']}", FAKE_PRS=str(state))
        return subprocess.run([str(SCRIPT), *args], cwd=repo, env=env, capture_output=True, text=True, timeout=60)

    return work, prs, publish, pr, run


def lines(p, prefix):
    return [ln for ln in p.stdout.splitlines() if ln.startswith(prefix)]


def test_a_current_stack_says_next_none(stack):
    work, prs, publish, pr, run = stack
    p = run("1", "2", "3")
    assert p.returncode == 0, p.stdout + p.stderr
    assert lines(p, "STACK|") == [
        "STACK|1|base=main|contains_lower=-",
        "STACK|2|base=b1|contains_lower=yes",
        "STACK|3|base=b2|contains_lower=yes",
    ]
    assert lines(p, "NEXT|") == ["NEXT|none"]


def test_a_moved_lower_layer_names_the_lowest_stale_layer(stack):
    work, prs, publish, pr, run = stack
    git(work, "checkout", "-q", "b1")
    moved = commit(work, "fix1")
    git(work, "push", "-q", "origin", "b1")
    prs[1] = pr(1, "main", "b1", moved)
    publish(prs)
    p = run("1", "2", "3")
    assert p.returncode == 1, p.stdout + p.stderr
    assert "STACK|2|base=b1|contains_lower=no" in lines(p, "STACK|")
    assert "STACK|3|base=b2|contains_lower=yes" in lines(p, "STACK|")
    assert lines(p, "NEXT|") == ["NEXT|2|merge=b1"]


def test_a_layer_whose_base_is_not_the_lower_branch_is_an_error(stack):
    work, prs, publish, pr, run = stack
    prs[3] = pr(3, "main", "b3", prs[3]["headRefOid"])
    publish(prs)
    p = run("1", "2", "3")
    assert p.returncode == 2
    assert "ERROR|base-mismatch|pr=3 base=main lower_head=b2" in p.stdout + p.stderr
    assert lines(p, "NEXT|") == []


def test_a_pr_that_is_not_open_is_an_error(stack):
    work, prs, publish, pr, run = stack
    prs[1] = pr(1, "main", "b1", prs[1]["headRefOid"], st="MERGED")
    publish(prs)
    p = run("1", "2", "3")
    assert p.returncode == 2 and "ERROR|not-open|pr=1 state=MERGED" in p.stdout + p.stderr


def test_fewer_than_two_prs_is_a_usage_error(stack):
    *_, run = stack
    p = run("1")
    assert p.returncode == 2 and "usage" in (p.stdout + p.stderr).lower()


def test_with_two_stale_prs_the_lowest_is_next(stack):
    work, prs, publish, pr, run = stack
    for n, br in ((1, "b1"), (2, "b2")):
        git(work, "checkout", "-q", br)
        prs[n] = pr(n, prs[n]["baseRefName"], br, commit(work, f"fix-{br}"))
        git(work, "push", "-q", "origin", br)
    publish(prs)
    p = run("1", "2", "3")
    assert p.returncode == 1, p.stdout + p.stderr
    assert "STACK|2|base=b1|contains_lower=no" in p.stdout and "STACK|3|base=b2|contains_lower=no" in p.stdout
    assert lines(p, "NEXT|") == ["NEXT|2|merge=b1"]


def test_a_head_that_moved_after_the_read_is_refused(stack):
    work, prs, publish, pr, run = stack
    stale = prs[2]["headRefOid"]
    git(work, "checkout", "-q", "b2")
    newer = commit(work, "late-push")
    git(work, "update-ref", "refs/pull/2/head", newer)
    git(work, "push", "-q", "-f", "origin", "refs/pull/2/head")
    p = run("1", "2", "3")
    assert p.returncode == 2, p.stdout
    assert f"ERROR|moved|pr=2 gh={stale} fetched={newer}" in p.stdout
    assert lines(p, "NEXT|") == []


def test_a_pr_argument_that_is_not_a_number_is_a_usage_error(stack):
    *_, run = stack
    p = run("1", "two")
    assert p.returncode == 2 and "ERROR|usage" in p.stdout
