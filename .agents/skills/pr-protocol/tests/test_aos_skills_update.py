from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

TOOL = Path(__file__).resolve().parents[1] / "scripts" / "aos-skills-update.py"
SK = ".agents/skills"


def git(cwd: Path, *args: str) -> str:
    out = subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args],
                         cwd=cwd, check=True, capture_output=True, text=True)  # fmt: skip
    return out.stdout.strip()


def write(root: Path, rel: str, text: str) -> None:
    p = root / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)


V1 = {
    f"{SK}/pr-a/SKILL.md": "one\ntwo\nthree\nfour\nfive\n",
    f"{SK}/pr-a/gone.md": "upstream drops this\n",
    f"{SK}/pr-b/SKILL.md": "b\n",
}
V2 = {
    f"{SK}/pr-a/SKILL.md": "one\ntwo\nthree\nfour\nFIVE\n",
    f"{SK}/pr-b/SKILL.md": "b\n",
    f"{SK}/pr-c/SKILL.md": "new skill\n",
}


@pytest.fixture
def env(tmp_path, monkeypatch):
    for k in ("AOS_PR_SKILLS_ENV", "AOS_DIR", "AOS_SKILLS_LOCK", "AOS_SKILLS_UPSTREAM", "AOS_SKILLS_LOCAL_EDITS"):
        monkeypatch.delenv(k, raising=False)
    up = tmp_path / "upstream"
    up.mkdir()
    git(up, "init", "-q", "-b", "main")
    write(up, "README.md", "not shipped\n")
    for tag, files in (("v0.1.0", V1), ("v0.2.0", V2)):
        for rel in list(git(up, "ls-files").splitlines()):
            if rel.startswith(SK):
                (up / rel).unlink()
        for rel, text in files.items():
            write(up, rel, text)
        git(up, "add", "-A")
        git(up, "commit", "-q", "-m", tag)
        git(up, "tag", tag)
    repo = tmp_path / "repo"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    (repo / ".aos-pr-skills.env").write_text(f'AOS_SKILLS_UPSTREAM="{up}"\n')
    return up, repo


def run(repo: Path, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, str(TOOL), *args], cwd=repo, capture_output=True, text=True, timeout=60)


def lines(proc, prefix: str) -> list[str]:
    return [ln for ln in proc.stdout.splitlines() if ln.startswith(prefix)]


def lock(repo: Path) -> str:
    return (repo / ".aos-pr-skills.lock").read_text()


def test_a_fresh_install_copies_the_tag_and_writes_the_lock(env):
    up, repo = env
    p = run(repo, "--tag", "v0.1.0")
    assert p.returncode == 0, p.stdout + p.stderr
    for rel, text in V1.items():
        assert (repo / rel).read_text() == text
    assert not (repo / "README.md").exists()
    text = lock(repo)
    assert f"upstream {up}\n" in text and "tag v0.1.0\n" in text
    assert f"commit {git(up, 'rev-parse', 'v0.1.0^{commit}')}\n" in text
    assert text.count("\nfile ") == len(V1)
    assert len(lines(p, "UPDATED|")) == len(V1)


def test_update_with_no_local_edits_matches_the_new_tag(env):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    p = run(repo)
    assert p.returncode == 0, p.stdout + p.stderr
    for rel, text in V2.items():
        assert (repo / rel).read_text() == text
    assert not (repo / f"{SK}/pr-a/gone.md").exists()
    assert lines(p, "REMOVED|") == [f"REMOVED|path={SK}/pr-a/gone.md"]
    assert "tag v0.2.0\n" in lock(repo)


def test_a_local_edit_upstream_did_not_touch_survives(env):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    write(repo, f"{SK}/pr-b/SKILL.md", "b, ours\n")
    p = run(repo)
    assert p.returncode == 0, p.stdout + p.stderr
    assert (repo / f"{SK}/pr-b/SKILL.md").read_text() == "b, ours\n"
    assert f"LOCAL|path={SK}/pr-b/SKILL.md" in lines(p, "LOCAL|")


def test_edits_on_both_sides_merge_when_they_do_not_overlap(env):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    write(repo, f"{SK}/pr-a/SKILL.md", "ONE\ntwo\nthree\nfour\nfive\n")
    p = run(repo)
    assert p.returncode == 0, p.stdout + p.stderr
    assert (repo / f"{SK}/pr-a/SKILL.md").read_text() == "ONE\ntwo\nthree\nfour\nFIVE\n"


def test_overlapping_edits_leave_markers_and_exit_1(env):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    write(repo, f"{SK}/pr-a/SKILL.md", "one\ntwo\nthree\nfour\nfive, ours\n")
    p = run(repo)
    assert p.returncode == 1, p.stdout + p.stderr
    assert lines(p, "CONFLICT|") == [f"CONFLICT|path={SK}/pr-a/SKILL.md"]
    text = (repo / f"{SK}/pr-a/SKILL.md").read_text()
    assert "<<<<<<< local" in text and ">>>>>>> upstream" in text
    assert "tag v0.2.0\n" in lock(repo)


def test_a_file_the_consumer_added_is_never_touched(env):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    write(repo, f"{SK}/pr-a/mine.md", "ours alone\n")
    p = run(repo)
    assert p.returncode == 0
    assert (repo / f"{SK}/pr-a/mine.md").read_text() == "ours alone\n"
    assert "mine.md" not in p.stdout and "mine.md" not in lock(repo)


def test_a_locally_edited_file_upstream_deleted_is_kept_as_a_conflict(env):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    write(repo, f"{SK}/pr-a/gone.md", "we still want this\n")
    p = run(repo)
    assert p.returncode == 1
    assert lines(p, "CONFLICT|") == [f"CONFLICT|path={SK}/pr-a/gone.md reason=upstream-deleted"]
    assert (repo / f"{SK}/pr-a/gone.md").exists()


def test_check_is_clean_after_install(env):
    up, repo = env
    run(repo, "--tag", "v0.2.0")
    p = run(repo, "--check")
    assert p.returncode == 0, p.stdout + p.stderr
    assert lines(p, "LOCAL|") == [] and lines(p, "BEHIND|") == []


def test_check_names_each_edit_and_deletion(env):
    up, repo = env
    run(repo, "--tag", "v0.2.0")
    write(repo, f"{SK}/pr-b/SKILL.md", "edited\n")
    (repo / f"{SK}/pr-c/SKILL.md").unlink()
    p = run(repo, "--check")
    assert p.returncode == 0
    assert lines(p, "LOCAL|") == [f"LOCAL|path={SK}/pr-b/SKILL.md", f"LOCAL|path={SK}/pr-c/SKILL.md state=deleted"]


def test_check_says_behind_when_a_newer_tag_exists(env):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    p = run(repo, "--check")
    assert lines(p, "BEHIND|") == ["BEHIND|tag=v0.1.0 newest=v0.2.0"]


def test_strict_check_fails_on_an_edit_and_passes_on_a_patch_line(env):
    up, repo = env
    (repo / ".aos-pr-skills.env").write_text((repo / ".aos-pr-skills.env").read_text() + 'AOS_SKILLS_LOCAL_EDITS="no"\n')
    run(repo, "--tag", "v0.2.0")
    write(repo, f"{SK}/pr-b/SKILL.md", "urgent fix\n")
    assert run(repo, "--check").returncode == 1
    with (repo / ".aos-pr-skills.lock").open("a") as f:
        f.write(f"patch {SK}/pr-b/SKILL.md https://example.invalid/pull/1\n")
    p = run(repo, "--check")
    assert p.returncode == 0, p.stdout
    assert lines(p, "PATCH|") == [f"PATCH|path={SK}/pr-b/SKILL.md url=https://example.invalid/pull/1"]


def test_update_expires_patch_lines(env):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    with (repo / ".aos-pr-skills.lock").open("a") as f:
        f.write(f"patch {SK}/pr-b/SKILL.md https://example.invalid/pull/1\n")
    p = run(repo)
    assert lines(p, "PATCH|") == [f"PATCH|path={SK}/pr-b/SKILL.md url=https://example.invalid/pull/1 state=expired"]
    assert "\npatch " not in lock(repo)


def test_strict_mode_refuses_a_gitignored_lock(env):
    up, repo = env
    (repo / ".aos-pr-skills.env").write_text((repo / ".aos-pr-skills.env").read_text() + 'AOS_SKILLS_LOCAL_EDITS="no"\n')
    (repo / ".gitignore").write_text(".aos-pr-skills.lock\n")
    p = run(repo, "--tag", "v0.1.0")
    assert p.returncode == 2
    assert "ERROR|strict-ignored" in p.stdout + p.stderr


def test_a_changed_upstream_is_refused(env, tmp_path):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    other = tmp_path / "fork"
    git(tmp_path, "clone", "-q", str(up), str(other))
    (repo / ".aos-pr-skills.env").write_text(f'AOS_SKILLS_UPSTREAM="{other}"\n')
    p = run(repo)
    assert p.returncode == 2 and "ERROR|upstream-changed" in p.stdout + p.stderr


def test_a_moved_tag_is_refused(env):
    up, repo = env
    run(repo, "--tag", "v0.1.0")
    text = lock(repo)
    commit = git(up, "rev-parse", "v0.1.0^{commit}")
    (repo / ".aos-pr-skills.lock").write_text(text.replace(commit, "0" * 40))
    p = run(repo)
    assert p.returncode == 2 and "ERROR|tag-moved" in p.stdout + p.stderr


def test_a_copy_with_no_lock_needs_base(env):
    up, repo = env
    for rel, text in V1.items():
        write(repo, rel, text)
    write(repo, f"{SK}/pr-b/SKILL.md", "b, ours\n")
    p = run(repo)
    assert p.returncode == 2 and "ERROR|no-lock" in p.stdout + p.stderr
    p = run(repo, "--base", "v0.1.0")
    assert p.returncode == 0, p.stdout + p.stderr
    assert (repo / f"{SK}/pr-b/SKILL.md").read_text() == "b, ours\n"
    assert (repo / f"{SK}/pr-c/SKILL.md").read_text() == "new skill\n"
    assert "tag v0.2.0\n" in lock(repo)


def test_the_lock_and_upstream_paths_come_from_the_env_file(env):
    up, repo = env
    (repo / ".aos-pr-skills.env").write_text(f'AOS_SKILLS_UPSTREAM="{up}"\nAOS_SKILLS_LOCK="var/skills.lock"\n')
    p = run(repo, "--tag", "v0.1.0")
    assert p.returncode == 0, p.stdout + p.stderr
    assert (repo / "var/skills.lock").is_file() and not (repo / ".aos-pr-skills.lock").exists()


def test_an_executable_upstream_file_stays_executable(env):
    up, repo = env
    write(up, f"{SK}/pr-b/run.sh", "#!/bin/sh\n")
    (up / f"{SK}/pr-b/run.sh").chmod(0o755)
    git(up, "add", "-A")
    git(up, "commit", "-q", "-m", "x")
    git(up, "tag", "v0.3.0")
    run(repo, "--tag", "v0.3.0")
    assert (repo / f"{SK}/pr-b/run.sh").stat().st_mode & 0o111


def strict(repo: Path) -> None:
    env = repo / ".aos-pr-skills.env"
    env.write_text(env.read_text() + 'AOS_SKILLS_LOCAL_EDITS="no"\n')


def test_strict_check_fails_on_a_file_added_in_an_upstream_skill(env):
    up, repo = env
    strict(repo)
    run(repo, "--tag", "v0.2.0")
    write(repo, f"{SK}/pr-b/extra.md", "added here\n")
    p = run(repo, "--check")
    assert p.returncode == 1, p.stdout
    assert lines(p, "LOCAL|") == [f"LOCAL|path={SK}/pr-b/extra.md state=added"]


def test_strict_check_ignores_ignored_files_and_the_consumers_own_skills(env):
    up, repo = env
    strict(repo)
    run(repo, "--tag", "v0.2.0")
    (repo / ".gitignore").write_text("__pycache__/\n")
    write(repo, f"{SK}/pr-b/__pycache__/x.pyc", "bytes\n")
    write(repo, f"{SK}/my-skill/SKILL.md", "ours\n")
    p = run(repo, "--check")
    assert p.returncode == 0, p.stdout
    assert lines(p, "LOCAL|") == []


def test_strict_check_allows_an_added_file_with_a_patch_line(env):
    up, repo = env
    strict(repo)
    run(repo, "--tag", "v0.2.0")
    write(repo, f"{SK}/pr-b/extra.md", "urgent\n")
    with (repo / ".aos-pr-skills.lock").open("a") as f:
        f.write(f"patch {SK}/pr-b/extra.md https://example.invalid/pull/2\n")
    p = run(repo, "--check")
    assert p.returncode == 0, p.stdout
    assert lines(p, "PATCH|") == [f"PATCH|path={SK}/pr-b/extra.md url=https://example.invalid/pull/2"]


def test_the_default_mode_does_not_report_an_added_file(env):
    up, repo = env
    run(repo, "--tag", "v0.2.0")
    write(repo, f"{SK}/pr-b/extra.md", "ours\n")
    p = run(repo, "--check")
    assert p.returncode == 0 and lines(p, "LOCAL|") == []


def test_a_slow_ls_remote_warns_instead_of_crashing(env, tmp_path, monkeypatch):
    import importlib.util

    up, repo = env
    spec = importlib.util.spec_from_file_location("aos_skills_update", TOOL)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["aos_skills_update"] = mod
    spec.loader.exec_module(mod)
    stub = tmp_path / "bin"
    stub.mkdir()
    (stub / "git").write_text("#!/bin/sh\nsleep 5\n")
    (stub / "git").chmod(0o755)
    monkeypatch.setenv("PATH", f"{stub}:{os.environ['PATH']}")
    monkeypatch.setattr(mod, "LS_REMOTE_TIMEOUT", 0.2)
    u = mod.Upstream.__new__(mod.Upstream)
    u.url = str(up)
    assert u.remote_newest() is None


def test_strict_check_sees_an_added_file_through_a_symlinked_skills_dir(env):
    up, repo = env
    strict(repo)
    run(repo, "--tag", "v0.2.0")
    (repo / "real").mkdir()
    (repo / SK).rename(repo / "real" / "skills")
    (repo / SK).symlink_to(Path("..") / "real" / "skills")
    write(repo, "real/skills/pr-b/extra.md", "added\n")
    git(repo, "add", "-A")
    p = run(repo, "--check")
    assert p.returncode == 1, p.stdout
    assert lines(p, "LOCAL|") == [f"LOCAL|path={SK}/pr-b/extra.md state=added"]


def test_a_patch_line_may_name_a_path_with_a_space(env):
    up, repo = env
    strict(repo)
    run(repo, "--tag", "v0.2.0")
    write(repo, f"{SK}/pr-b/new file.md", "urgent\n")
    with (repo / ".aos-pr-skills.lock").open("a") as f:
        f.write(f"patch {SK}/pr-b/new file.md https://example.invalid/pull/3\n")
    p = run(repo, "--check")
    assert p.returncode == 0, p.stdout



def test_base_warns_when_the_copy_is_not_the_base_tag(env):
    up, repo = env
    for rel, text in V1.items():
        write(repo, rel, text)
    write(repo, f"{SK}/pr-b/SKILL.md", "b, from another commit\n")
    p = run(repo, "--base", "v0.1.0")
    assert p.returncode == 0, p.stdout + p.stderr
    assert lines(p, "WARN|base-mismatch") == ["WARN|base-mismatch|files=1"]
    assert p.stdout.index("WARN|base-mismatch") < p.stdout.index("DONE|")


def test_base_on_an_exact_copy_does_not_warn(env):
    up, repo = env
    for rel, text in V1.items():
        write(repo, rel, text)
    p = run(repo, "--base", "v0.1.0")
    assert p.returncode == 0 and lines(p, "WARN|base-mismatch") == []
