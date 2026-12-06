"""The fleet tests' shared fixtures: git that ignores the machine's config, the fixture config, and `land`."""
from __future__ import annotations

import os
import sys
from pathlib import Path

import pytest

# The tests import `merge_land_harness` by name, and a repo's pytest config
# need not put this directory on `sys.path`.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from merge_land_harness import land  # noqa: E402, F401 — the fixture registers here


def pytest_configure(config):
    # The upstream repo has no consumer docs, so its CI deselects these with `-m "not consumer"`.
    config.addinivalue_line("markers", "consumer: checks the consumer repo's own docs and config")


@pytest.fixture(autouse=True, scope="session")
def _no_git_hooks_in_fixture_repos():
    # A copy of `.agents/tests/conftest.py`'s, which says the why in full.
    # Change both.
    # A fixture repo is a throwaway. A machine's global hooks path or signing
    # key is not what any test here is about. Set through git's environment,
    # so it reaches every git a fixture or a script under test spawns.
    # `gc.auto` and `maintenance.auto` stop a detached `git maintenance` from
    # writing under `.git` while a fixture's teardown removes it.
    os.environ["GIT_CONFIG_GLOBAL"] = os.devnull
    os.environ["GIT_CONFIG_NOSYSTEM"] = "1"
    pins = {"core.hooksPath": "/dev/null", "gc.auto": "0", "maintenance.auto": "false"}
    n = int(os.environ.get("GIT_CONFIG_COUNT", "0") or 0)
    for key, value in pins.items():
        os.environ[f"GIT_CONFIG_KEY_{n}"] = key
        os.environ[f"GIT_CONFIG_VALUE_{n}"] = value
        n += 1
    os.environ["GIT_CONFIG_COUNT"] = str(n)
    yield


@pytest.fixture(autouse=True)
def _the_fixture_env(monkeypatch):
    # The fixtures name these checks and labels, and a repo's own
    # .aos-pr-skills.env names its own.
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(Path(__file__).with_name("fixture.aos-pr-skills.env")))
    # A test run inside a T3 thread would read and mark that thread.
    monkeypatch.delenv("T3CODE_THREAD_ID", raising=False)
    # A shell that exports a reap would run a real `--pr` reap in a merge test that lands (#3640).
    for reap in ("AOS_MERGE_REAP", "PR_MERGE_REAP", "PR_MERGE_REAP_TIMEOUT"):
        monkeypatch.delenv(reap, raising=False)
