"""aos-reports.py: the session report skeleton, its check, and the digest an improver reads."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "aos-reports.py"


@pytest.fixture
def env(tmp_path: Path):
    repo = tmp_path / "repo"
    repo.mkdir()
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    cfg = tmp_path / "aos-pr-skills.env"
    cfg.write_text('AOS_REPORTS_DIR=".aos/reports"\nAOS_SESSION_REPORTS="pr-director pr-coordinator"\n')
    projects = tmp_path / "projects"
    e = {k: v for k, v in os.environ.items() if not k.startswith(("AOS_", "CLAUDE_CODE_SESSION", "T3CODE_THREAD"))}
    e |= {"AOS_PR_SKILLS_ENV": str(cfg), "CLAUDE_PROJECTS_DIR": str(projects)}

    def run(*args: str, **extra: str) -> subprocess.CompletedProcess:
        return subprocess.run([sys.executable, str(SCRIPT), *args], cwd=repo, env={**e, **extra},
                              capture_output=True, text=True, timeout=60)  # fmt: skip

    run.repo, run.projects = repo, projects
    return run


def _transcript(projects: Path, sid: str) -> None:
    d = projects / "-x-repo"
    d.mkdir(parents=True, exist_ok=True)
    usage = {"input_tokens": 1, "cache_creation_input_tokens": 10, "cache_read_input_tokens": 89, "output_tokens": 7}
    lines = []
    for i, ts in enumerate(("2026-11-18T01:00:00Z", "2026-11-18T01:01:00Z")):
        block = {"type": "text", "text": "hi"}
        # One message id written twice (two content blocks): its usage counts once.
        for _ in range(2):
            lines.append({"type": "assistant", "timestamp": ts, "message": {"id": f"m{i}", "usage": usage,
                          "content": [block]}})  # fmt: skip
    (d / f"{sid}.jsonl").write_text("\n".join(json.dumps(x) for x in lines) + "\n")


def test_required_names_only_the_configured_roles(env):
    assert env("required", "--role", "pr-coordinator").returncode == 0
    assert env("required", "--role", "pr-implementer").returncode == 1
    assert env("required", AOS_SKILL="pr-director").returncode == 0


def test_new_fills_ids_and_transcript_numbers_once_per_message(env):
    _transcript(env.projects, "sess-abcdef12")
    r = env("new", "--role", "pr-coordinator", "--lane", "Dev Tools", "--title", "t",
            CLAUDE_CODE_SESSION_ID="sess-abcdef12", T3CODE_THREAD_ID="thr-1", AOS_AGENT="c1[pr-coordinator]")  # fmt: skip
    path = Path(r.stdout.strip())
    text = path.read_text()
    assert path.is_relative_to(env.repo / ".aos" / "reports" / "sessions") and "-dev-tools-sess-abc" in path.name
    for line in ("session: sess-abcdef12", "thread: thr-1", "turns: 2", "tokens_output: 14", "cache_hit: 0.890"):
        assert f"\n{line}\n" in text, line
    assert (env.repo / ".aos" / ".gitignore").read_text() == "*\n"


def test_check_wants_a_summary_and_tagged_bullets(env):
    path = Path(env("new", "--role", "pr-director").stdout.strip())
    r = env("check", str(path))
    assert r.returncode == 1 and "Summary is empty" in r.stdout
    path.write_text(path.read_text().replace("## Summary\n", "## Summary\nRan two lanes.\n")
                    .replace("## Biting\n", "## Biting\n- no tag here\n"))  # fmt: skip
    r = env("check", str(path))
    assert r.returncode == 1 and "without a [target]" in r.stdout
    path.write_text(path.read_text().replace("- no tag here", "- [pr-director] the watch died twice"))
    assert env("check", str(path)).stdout.strip().endswith("CHECK|ok")


def test_has_and_digest_group_bullets_by_target(env):
    for role, sid, item in (("pr-coordinator", "s1", "[pr-merger] a STOP"), ("pr-director", "s2", "[pr-merger] again")):
        path = Path(env("new", "--role", role, CLAUDE_CODE_SESSION_ID=sid, T3CODE_THREAD_ID=f"t-{sid}").stdout.strip())
        path.write_text(path.read_text().replace("## Summary\n", "## Summary\nok\n")
                        .replace("## Biting\n", f"## Biting\n- {item}\n"))  # fmt: skip
    assert env("has", "--thread", "t-s2").returncode == 0
    assert env("has", "--session", "nope").returncode == 1
    out = env("digest", "--since", "1d").stdout
    assert "## [pr-merger] (2)" in out and "a STOP (pr-coordinator@" in out
    assert env("list", "--role", "pr-director").stdout.count("REPORT|") == 1


def test_has_never_counts_the_untouched_skeleton(env):
    path = Path(env("new", "--role", "pr-coordinator", CLAUDE_CODE_SESSION_ID="s9").stdout.strip())
    r = env("has", "--session", "s9")
    assert r.returncode == 1 and r.stdout.startswith(f"UNFINISHED|{path}|") and not r.stderr, r
    path.write_text(path.read_text().replace("## Summary\n", "## Summary\nok\n").replace("## Biting\n", "## Biting\n- [x] y\n"))
    assert env("has", "--session", "s9").returncode == 0


def test_a_bad_since_is_usage_not_no(env):
    r = env("list", "--since", "yesterday")
    assert r.returncode == 2 and "--since" in r.stderr
