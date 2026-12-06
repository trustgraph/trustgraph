from __future__ import annotations

import subprocess
import sys
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))
import aos_env  # noqa: E402


def git(*args: str, cwd: Path) -> None:
    subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True)


@pytest.fixture
def repo(tmp_path, monkeypatch):
    monkeypatch.delenv("AOS_PR_SKILLS_ENV", raising=False)
    monkeypatch.delenv("AOS_DIR", raising=False)
    main = tmp_path / "main"
    main.mkdir()
    git("init", "-q", "-b", "main", cwd=main)
    git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "c", cwd=main)
    git("worktree", "add", "-q", str(tmp_path / "wt"), cwd=main)
    (main / "sub").mkdir()
    return main, tmp_path / "wt"


def sh_env_file(here: Path) -> str:
    lib = SCRIPTS / "lib" / "aos-env.sh"
    out = subprocess.run(["bash", "-c", f'. "{lib}"; aos_env_file "$1"', "_", str(here)],
                         capture_output=True, text=True, check=True)  # fmt: skip
    return out.stdout.strip()


def sh_aos_dir(here: Path, aos: str) -> str:
    lib = SCRIPTS / "lib" / "aos-env.sh"
    out = subprocess.run(["bash", "-c", f'. "{lib}"; AOS_DIR="$2"; aos_dir "$1"', "_", str(here), aos],
                         capture_output=True, text=True, check=True)  # fmt: skip
    return out.stdout.strip()


def test_a_worktree_reads_the_primary_checkouts_env_when_it_has_none(repo):
    main, wt = repo
    (main / ".aos-pr-skills.env").write_text('AOS_X="primary"\n')
    assert aos_env.env_file(wt) == (main / ".aos-pr-skills.env").resolve()
    assert aos_env.config(wt) == {"AOS_X": "primary"}
    assert Path(sh_env_file(wt)).resolve() == (main / ".aos-pr-skills.env").resolve()


def test_a_worktrees_own_env_wins_over_the_primary(repo):
    main, wt = repo
    (main / ".aos-pr-skills.env").write_text('AOS_X="primary"\n')
    (wt / ".aos-pr-skills.env").write_text('AOS_X="own"\n')
    assert aos_env.config(wt) == {"AOS_X": "own"}
    assert Path(sh_env_file(wt)).resolve() == (wt / ".aos-pr-skills.env").resolve()


def test_the_named_file_wins_over_both(repo, monkeypatch, tmp_path):
    main, wt = repo
    (wt / ".aos-pr-skills.env").write_text('AOS_X="own"\n')
    named = tmp_path / "named.env"
    named.write_text('AOS_X="named"\n')
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(named))
    assert aos_env.config(wt) == {"AOS_X": "named"}
    assert sh_env_file(wt) == str(named)


def test_with_no_env_anywhere_the_path_is_the_checkouts_own_and_reads_empty(repo):
    main, wt = repo
    assert aos_env.env_file(wt / ".") == (wt / ".aos-pr-skills.env").resolve()
    assert aos_env.config(wt) == {}
    assert Path(sh_env_file(main / "sub")).resolve() == (main / ".aos-pr-skills.env").resolve()


def test_the_fleet_dir_sits_under_the_primary_checkout_from_a_worktree(repo, tmp_path):
    main, wt = repo
    assert aos_env.aos_dir(wt, {}) == main.resolve() / ".aos"
    assert aos_env.aos_dir(wt, {"AOS_DIR": "var/fleet"}) == main.resolve() / "var" / "fleet"
    assert aos_env.aos_dir(wt, {"AOS_DIR": str(tmp_path / "abs")}) == tmp_path / "abs"
    assert Path(sh_aos_dir(wt, ".aos")).resolve() == main.resolve() / ".aos"
    assert sh_aos_dir(wt, str(tmp_path / "abs")) == str(tmp_path / "abs")


def test_the_bash_fleet_dir_reads_aos_dir_from_the_config_file(repo):
    main, wt = repo
    (main / ".aos-pr-skills.env").write_text('AOS_DIR="var/fleet"\n')
    lib = SCRIPTS / "lib" / "aos-env.sh"
    out = subprocess.run(["bash", "-c", f'unset AOS_DIR; . "{lib}"; aos_dir "$1"', "_", str(wt)],
                         capture_output=True, text=True, check=True)  # fmt: skip
    assert Path(out.stdout.strip()).resolve() == main.resolve() / "var" / "fleet"
