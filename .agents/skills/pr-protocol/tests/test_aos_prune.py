from __future__ import annotations

import os
import subprocess
import sys
import time
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "aos-prune.py"
DAY = 86400

FAKE_GH = f"#!{sys.executable}\n" + r"""import os, sys
args = sys.argv[1:]
kind = args[0]
if os.environ.get("FAKE_GH_FAIL") == kind:
    sys.exit(1)
nums = os.environ.get("FAKE_GH_PRS" if kind == "pr" else "FAKE_GH_ISSUES", "")
for n in nums.split():
    print(n)
"""


@pytest.fixture
def repo(tmp_path):
    root = tmp_path / "repo"
    root.mkdir()
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=root, check=True)
    (root / ".aos-pr-skills.env").write_text('AOS_BASE_BRANCH="main"\n')
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    gh = bin_dir / "gh"
    gh.write_text(FAKE_GH)
    gh.chmod(0o755)
    return root, bin_dir


def _file(root: Path, rel: str, age_days: float, size: int = 10) -> Path:
    p = root / ".aos" / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(b"x" * size)
    t = time.time() - age_days * DAY
    os.utime(p, (t, t))
    return p


def _run(repo, *args, prs="", issues="", fail="", config=None):
    root, bin_dir = repo
    env = {
        **os.environ,
        "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}",
        "FAKE_GH_PRS": prs,
        "FAKE_GH_ISSUES": issues,
        "FAKE_GH_FAIL": fail,
        "AOS_PR_SKILLS_ENV": str(config or root / ".aos-pr-skills.env"),
    }
    env.pop("AOS_PRUNE_DAYS", None)
    return subprocess.run([sys.executable, str(SCRIPT), *args], cwd=root, env=env, capture_output=True, text=True)


def _lines(proc, kind):
    return sorted(line for line in proc.stdout.splitlines() if line.startswith(f"PRUNE|{kind}|"))


def test_a_closed_pr_dir_past_the_age_goes_and_an_open_one_stays(repo):
    root, _ = repo
    _file(root, "pr-10/handoff-pr-implementer.md", 9)
    _file(root, "pr-11/handoff-pr-implementer.md", 9)
    _file(root, "pr-12/brief.md", 2)
    r = _run(repo, prs="11")
    assert r.returncode == 0, r.stderr
    assert _lines(r, "delete") == ["PRUNE|delete|pr-10|closed,age=9d"]
    assert not (root / ".aos/pr-10").exists()
    assert (root / ".aos/pr-11").exists() and (root / ".aos/pr-12").exists()


def test_the_newest_file_sets_a_dirs_age(repo):
    root, _ = repo
    _file(root, "pr-10/old.diff", 30)
    _file(root, "pr-10/handoff-review-owner.md", 1)
    r = _run(repo)
    assert r.returncode == 0, r.stderr
    assert _lines(r, "delete") == []
    assert (root / ".aos/pr-10").exists()


def test_a_pr_dir_named_for_an_open_issue_stays(repo):
    root, _ = repo
    _file(root, "pr-40/handoff-designer.md", 20)
    r = _run(repo, issues="40")
    assert r.returncode == 0, r.stderr
    assert _lines(r, "delete") == []


def test_issue_dirs_go_by_age_alone(repo):
    root, _ = repo
    _file(root, "issue-5/brief.md", 8)
    _file(root, "issue-6/brief.md", 3)
    r = _run(repo, issues="5 6")
    assert _lines(r, "delete") == ["PRUNE|delete|issue-5|age=8d"]


def test_fleet_files_have_their_own_rules(repo):
    root, _ = repo
    _file(root, "fleet/merge-batch-2026-01-01.md", 15)
    _file(root, "fleet/merge-batch-2026-01-10.md", 10)
    _file(root, "fleet/handoff-coordinator-issue-7.md", 9)
    _file(root, "fleet/handoff-coordinator-issue-8.md", 9)
    _file(root, "fleet/handoff-coordinator-ux.md", 90)
    _file(root, "fleet/handoff-coordinator.md", 90)
    _file(root, "fleet/sweep-lane-ux.state", 90)
    r = _run(repo, issues="8")
    assert _lines(r, "delete") == [
        "PRUNE|delete|fleet/handoff-coordinator-issue-7.md|closed,age=9d",
        "PRUNE|delete|fleet/merge-batch-2026-01-01.md|age=15d",
    ]


def test_tmp_and_scratch_lose_old_files_and_empty_dirs_but_keep_themselves(repo):
    root, _ = repo
    _file(root, "tmp/a/old.txt", 9)
    _file(root, "tmp/new.txt", 1)
    _file(root, "scratch/old.log", 9)
    r = _run(repo)
    assert _lines(r, "delete") == [
        "PRUNE|delete|scratch/old.log|age=9d",
        "PRUNE|delete|tmp/a/old.txt|age=9d",
    ]
    assert (root / ".aos/tmp/new.txt").exists() and not (root / ".aos/tmp/a").exists()
    assert (root / ".aos/scratch").is_dir()


def test_it_never_touches_reports_or_unknown_names(repo):
    root, _ = repo
    _file(root, "reports/sessions/old.md", 400)
    _file(root, "security-review/2026-01-01/opus.md", 400)
    _file(root, "pr-ui-3/notes.md", 400)
    _file(root, "status.json", 400)
    r = _run(repo)
    assert r.returncode == 0, r.stderr
    assert _lines(r, "delete") == []


def test_dry_run_deletes_nothing_and_says_so(repo):
    root, _ = repo
    _file(root, "pr-10/a.diff", 9, size=2_000_000)
    r = _run(repo, "--dry-run")
    assert r.returncode == 0, r.stderr
    assert _lines(r, "would-delete") == ["PRUNE|would-delete|pr-10|closed,age=9d"]
    assert (root / ".aos/pr-10/a.diff").exists()
    assert r.stdout.splitlines()[-1] == "PRUNE|summary|dry_run=yes|deleted=1|kept_open=0|freed_mb=2.0|days=7"


def test_days_come_from_the_flag_then_the_config(repo, tmp_path):
    root, _ = repo
    _file(root, "issue-5/brief.md", 4)
    cfg = tmp_path / "cfg.env"
    cfg.write_text('AOS_PRUNE_DAYS="3"\n')
    assert _lines(_run(repo, "--dry-run", config=cfg), "would-delete") == ["PRUNE|would-delete|issue-5|age=4d"]
    assert _lines(_run(repo, "--dry-run", "--days", "5", config=cfg), "would-delete") == []


@pytest.mark.parametrize("fail", ["pr", "issue"])
def test_a_failed_read_deletes_nothing(repo, fail):
    root, _ = repo
    _file(root, "pr-10/a.diff", 9)
    r = _run(repo, fail=fail)
    assert r.returncode == 2 and r.stdout == ""
    assert r.stderr.startswith("PRUNE-ERROR|gh-read-failed")
    assert (root / ".aos/pr-10").exists()


def test_empty_open_lists_with_a_pr_dir_written_today_refuse(repo):
    root, _ = repo
    _file(root, "pr-10/a.diff", 9)
    _file(root, "pr-11/handoff-pr-implementer.md", 0.1)
    r = _run(repo)
    assert r.returncode == 2 and r.stdout == ""
    assert r.stderr.startswith("PRUNE-ERROR|open-lists-empty")
    assert (root / ".aos/pr-10").exists()


def test_bad_days_refuse(repo):
    r = _run(repo, "--days", "0")
    assert r.returncode == 2 and r.stderr.startswith("PRUNE-ERROR|bad-days")


def test_no_aos_dir_is_nothing_to_do(repo):
    r = _run(repo)
    assert r.returncode == 0, r.stderr
    assert r.stdout.splitlines() == ["PRUNE|summary|dry_run=no|deleted=0|kept_open=0|freed_mb=0.0|days=7"]
